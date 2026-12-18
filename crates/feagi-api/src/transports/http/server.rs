// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

// HTTP server implementation (Axum)
//
// This module sets up the HTTP API server with Axum, including routing,
// middleware, and state management.

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{Method, Request, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Json, Redirect, Response},
    routing::{get, put},
    Router,
};
use http_body_util::BodyExt;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use utoipa::OpenApi;

use crate::amalgamation;
#[cfg(feature = "http")]
use crate::openapi::ApiDoc;
#[cfg(feature = "feagi-agent")]
use feagi_config::load_config;
#[cfg(feature = "feagi-agent")]
use feagi_io::protocol_implementations::websocket::websocket_std::{
    FeagiWebSocketServerPublisherProperties, FeagiWebSocketServerPullerProperties,
};
#[cfg(feature = "feagi-agent")]
use feagi_io::protocol_implementations::zmq::{
    FeagiZmqServerPublisherProperties, FeagiZmqServerPullerProperties,
};
#[cfg(feature = "services")]
use feagi_services::traits::{AgentService, SystemService};
#[cfg(feature = "services")]
use feagi_services::{
    AnalyticsService, ConnectomeService, GenomeService, NeuronService, RuntimeService,
};

/// Application state shared across all HTTP handlers
#[derive(Clone)]
pub struct ApiState {
    /// Optional provider for GET /v1/network/connection_info (None in tests/WASM)
    pub network_connection_info_provider:
        Option<Arc<dyn crate::endpoints::network::NetworkConnectionInfoProvider>>,
    pub agent_service: Option<Arc<dyn AgentService + Send + Sync>>,
    pub analytics_service: Arc<dyn AnalyticsService + Send + Sync>,
    pub connectome_service: Arc<dyn ConnectomeService + Send + Sync>,
    pub genome_service: Arc<dyn GenomeService + Send + Sync>,
    pub neuron_service: Arc<dyn NeuronService + Send + Sync>,
    pub runtime_service: Arc<dyn RuntimeService + Send + Sync>,
    pub system_service: Arc<dyn SystemService + Send + Sync>,
    /// FEAGI session timestamp in milliseconds (Unix timestamp when FEAGI started)
    /// This is a unique identifier for each FEAGI instance/session
    pub feagi_session_timestamp: i64,
    /// Base directory for default API filesystem writes when the client omits a path
    /// (e.g. `POST /v1/genome/save` without `file_path`). Default genome files go under
    /// `{filesystem_data_root}/cache/.genome/` (aligned with feagi-python-sdk `~/.feagi/cache`).
    /// Set from `[system].data_dir` / `FEAGI_DATA_DIR` at startup; when unset, resolves to
    /// `{user_home}/.feagi` (native) so writes do not use cwd or OS temp (see
    /// [`ApiState::filesystem_data_root_from_config`]).
    pub filesystem_data_root: PathBuf,
    /// Memory area stats cache (updated by plasticity service, read by health check)
    pub memory_stats_cache: Option<feagi_npu_plasticity::MemoryStatsCache>,
    /// In-memory amalgamation state (pending request + history), surfaced via health_check.
    pub amalgamation_state: amalgamation::SharedAmalgamationState,
    /// Exclusive lock for genome transition operations (load/upload/reload).
    pub genome_transition_lock: Arc<tokio::sync::RwLock<()>>,
    /// Indicates whether a prioritized genome transition is currently in progress.
    pub genome_transition_in_progress: Arc<AtomicBool>,
    /// The genome transition holding the lock now (kind, source, start time), for 409 text and
    /// health_check. Set and cleared only by `run_genome_transition`.
    pub genome_transition_holder: crate::common::genome_transition::GenomeTransitionHolderSlot,
    /// Most recent failed mutating HTTP request (POST/PUT/PATCH/DELETE with status >= 400).
    ///
    /// Surfaced by `GET /v1/system/last_failed_mutation` so agents can diagnose
    /// upload/body-limit failures without scraping process logs.
    pub last_failed_mutation: Arc<Mutex<Option<crate::endpoints::system::LastFailedMutation>>>,
    /// Genome change ledger (who changed what, when). `None` disables the
    /// `/v1/genome/changes*` endpoints.
    #[cfg(feature = "services")]
    pub change_ledger: Option<Arc<feagi_services::change_ledger::ChangeLedger>>,
    /// Agent handler for device registrations and transport management
    #[cfg(feature = "feagi-agent")]
    pub agent_handler: Option<Arc<std::sync::Mutex<feagi_agent::server::FeagiAgentHandler>>>,
}

impl ApiState {
    /// Initialize the agent handler (deprecated - use external initialization).
    #[cfg(feature = "feagi-agent")]
    pub fn init_agent_registration_handler(
    ) -> Arc<std::sync::Mutex<feagi_agent::server::FeagiAgentHandler>> {
        let config = load_config(None, None).expect("Failed to load FEAGI configuration");
        let liveness_config = feagi_agent::server::AgentLivenessConfig {
            heartbeat_timeout: Duration::from_millis(config.zmq.client_heartbeat_timeout),
            stale_check_interval: Duration::from_millis(config.zmq.polling_timeout),
        };
        let mut handler = feagi_agent::server::FeagiAgentHandler::new_with_liveness_config(
            Box::new(feagi_agent::server::auth::DummyAuth {}),
            liveness_config,
        );
        let available_transports: Vec<String> = config
            .transports
            .available
            .iter()
            .map(|transport| transport.to_lowercase())
            .collect();

        if available_transports
            .iter()
            .any(|transport| transport == "zmq")
        {
            let sensory_address =
                format_tcp_endpoint(&config.zmq.bind_host, config.ports.zmq_sensory_port);
            let sensory_adv_address =
                format_tcp_endpoint(&config.zmq.advertised_host, config.ports.zmq_sensory_port);
            let motor_address =
                format_tcp_endpoint(&config.zmq.bind_host, config.ports.zmq_motor_port);
            let motor_adv_address =
                format_tcp_endpoint(&config.zmq.advertised_host, config.ports.zmq_motor_port);
            let visualization_address =
                format_tcp_endpoint(&config.zmq.bind_host, config.ports.zmq_visualization_port);
            let visualization_adv_address = format_tcp_endpoint(
                &config.zmq.advertised_host,
                config.ports.zmq_visualization_port,
            );

            let sensory =
                FeagiZmqServerPullerProperties::new(&sensory_address, &sensory_adv_address)
                    .expect("Failed to create ZMQ sensory puller properties");
            handler.add_puller_server(Box::new(sensory));

            let motor = FeagiZmqServerPublisherProperties::new(&motor_address, &motor_adv_address)
                .expect("Failed to create ZMQ motor publisher properties");
            let visualization = FeagiZmqServerPublisherProperties::new(
                &visualization_address,
                &visualization_adv_address,
            )
            .expect("Failed to create ZMQ visualization publisher properties");
            handler.add_publisher_server(Box::new(motor));
            handler.add_publisher_server(Box::new(visualization));
        }

        if available_transports
            .iter()
            .any(|transport| transport == "websocket" || transport == "ws")
        {
            let sensory_address =
                format_ws_address(&config.websocket.bind_host, config.websocket.sensory_port);
            let sensory_adv_address = format_ws_address(
                &config.websocket.advertised_host,
                config.websocket.sensory_port,
            );
            let motor_address =
                format_ws_address(&config.websocket.bind_host, config.websocket.motor_port);
            let motor_adv_address = format_ws_address(
                &config.websocket.advertised_host,
                config.websocket.motor_port,
            );
            let visualization_address = format_ws_address(
                &config.websocket.bind_host,
                config.websocket.visualization_port,
            );
            let visualization_adv_address = format_ws_address(
                &config.websocket.advertised_host,
                config.websocket.visualization_port,
            );

            let sensory = FeagiWebSocketServerPullerProperties::new_with_remote(
                &sensory_address,
                &sensory_adv_address,
            )
            .expect("Failed to create WebSocket sensory puller properties");
            handler.add_puller_server(Box::new(sensory));

            let motor =
                FeagiWebSocketServerPublisherProperties::new(&motor_address, &motor_adv_address)
                    .expect("Failed to create WebSocket motor publisher properties");
            let visualization = FeagiWebSocketServerPublisherProperties::new(
                &visualization_address,
                &visualization_adv_address,
            )
            .expect("Failed to create WebSocket visualization publisher properties");
            handler.add_publisher_server(Box::new(motor));
            handler.add_publisher_server(Box::new(visualization));
        }

        Arc::new(std::sync::Mutex::new(handler))
    }

    /// Initialize amalgamation_state field (empty state).
    pub fn init_amalgamation_state() -> amalgamation::SharedAmalgamationState {
        amalgamation::new_shared_state()
    }

    /// Initialize synchronization primitives for strict genome transitions.
    pub fn init_genome_transition_controls() -> (Arc<tokio::sync::RwLock<()>>, Arc<AtomicBool>) {
        (
            Arc::new(tokio::sync::RwLock::new(())),
            Arc::new(AtomicBool::new(false)),
        )
    }

    /// Empty slot for the last failed mutating API request.
    pub fn init_last_failed_mutation(
    ) -> Arc<Mutex<Option<crate::endpoints::system::LastFailedMutation>>> {
        Arc::new(Mutex::new(None))
    }

    /// Resolve the base directory for default on-disk API writes (e.g. genome save without `file_path`).
    ///
    /// - If `[system].data_dir` is set (including via **`FEAGI_DATA_DIR`**), returns that path as-is.
    /// - Otherwise returns **`{user_home}/.feagi`**, matching feagi-python-sdk `FeagiPaths` and
    ///   feagi-desktop runtime layout. If the home directory cannot be resolved, falls back to
    ///   `std::env::temp_dir().join("feagi")`.
    /// - **wasm32:** `/tmp/feagi` (no portable home in browser WASM).
    ///
    /// Callers append subpaths such as `cache/.genome` for default genome JSON files.
    pub fn filesystem_data_root_from_config(data_dir: &std::path::Path) -> PathBuf {
        if !data_dir.as_os_str().is_empty() {
            data_dir.to_path_buf()
        } else {
            #[cfg(target_arch = "wasm32")]
            {
                PathBuf::from("/tmp/feagi")
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                dirs::home_dir()
                    .map(|h| h.join(".feagi"))
                    .unwrap_or_else(|| std::env::temp_dir().join("feagi"))
            }
        }
    }
}

#[cfg(feature = "feagi-agent")]
fn format_tcp_endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("tcp://[{host}]:{port}")
    } else {
        format!("tcp://{host}:{port}")
    }
}

#[cfg(feature = "feagi-agent")]
fn format_ws_address(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Create the main HTTP server application
pub fn create_http_server(state: ApiState) -> Router {
    let middleware_state = state.clone();
    Router::new()
        // Root redirect to custom Swagger UI
        .route("/", get(root_redirect))

        // Custom Swagger UI with FEAGI branding at /swagger-ui/
        .route("/swagger-ui/", get(custom_swagger_ui))

        // OpenAPI spec endpoint
        .route("/api-docs/openapi.json", get(|| async {
            Json(ApiDoc::openapi())
        }))

        // Python-compatible paths: /v1/* (ONLY this, matching Python exactly)
        .nest("/v1", create_v1_router())

        // Catch-all route for debugging unmatched requests
        .fallback(|| async {
            tracing::warn!(target: "feagi-api", "Unmatched request - 404 Not Found");
            (StatusCode::NOT_FOUND, "404 Not Found")
        })

        // Add state
        .with_state(state)

        // Add middleware
        .layer(middleware::from_fn_with_state(
            middleware_state.clone(),
            attribute_genome_changes,
        ))
        .layer(middleware::from_fn_with_state(
            middleware_state.clone(),
            reject_during_genome_transition,
        ))
        .layer(middleware::from_fn_with_state(
            middleware_state,
            record_failed_mutations,
        ))
        .layer(middleware::from_fn(log_request_response_bodies))
        .layer(create_cors_layer())
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &axum::http::Request<_>| {
                    tracing::span!(
                        target: "feagi-api",
                        tracing::Level::TRACE,
                        "request",
                        method = %request.method(),
                        uri = %request.uri(),
                        version = ?request.version(),
                    )
                })
                .on_request(|request: &axum::http::Request<_>, _span: &tracing::Span| {
                    tracing::trace!(target: "feagi-api", "Incoming request: {} {}", request.method(), request.uri());
                })
                .on_response(|response: &axum::http::Response<_>, latency: std::time::Duration, span: &tracing::Span| {
                    tracing::trace!(
                        target: "feagi-api",
                        "Response: status={}, latency={:?}",
                        response.status(),
                        latency
                    );
                    span.record("status", response.status().as_u16());
                    span.record("latency_ms", latency.as_millis());
                })
                .on_body_chunk(|chunk: &axum::body::Bytes, latency: std::time::Duration, _span: &tracing::Span| {
                    tracing::trace!(target: "feagi-api", "Response chunk: {} bytes, latency={:?}", chunk.len(), latency);
                })
                .on_eos(|_trailers: Option<&axum::http::HeaderMap>, stream_duration: std::time::Duration, _span: &tracing::Span| {
                    tracing::trace!(target: "feagi-api", "Stream ended, duration={:?}", stream_duration);
                })
                .on_failure(|error: tower_http::classify::ServerErrorsFailureClass, latency: std::time::Duration, _span: &tracing::Span| {
                    tracing::error!(
                        target: "feagi-api", 
                        "Request failed: error_class={:?}, latency={:?}", 
                        error, latency
                    );
                })
        )
}

/// Hold read requests until an active genome transition has completed.
///
/// A read may invoke legacy auto-healing paths, so allowing it to observe a
/// partially reconstructed connectome can mutate transition state. Holding the
/// shared transition lock keeps reads observational until the new brain is ready.
async fn reject_during_genome_transition(
    State(state): State<ApiState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let method = request.method();

    if *method == Method::GET && !is_transition_allowed_route(path, method) {
        let _read_guard = state.genome_transition_lock.read().await;
        return next.run(request).await;
    }

    let transition_in_progress = state.genome_transition_in_progress.load(Ordering::SeqCst);

    if transition_in_progress && !is_transition_allowed_route(path, method) {
        let payload = crate::common::ApiError::conflict(
            "Genome transition in progress: request rejected to preserve deterministic load semantics",
        );
        return (StatusCode::CONFLICT, Json(payload)).into_response();
    }

    next.run(request).await
}

fn is_transition_allowed_route(path: &str, method: &Method) -> bool {
    if path.starts_with("/v1/genome/upload")
        || path.starts_with("/v1/genome/load")
        || path.starts_with("/v1/genome/amalgamation")
    {
        return true;
    }

    matches!(
        (method, path),
        (&Method::GET, "/v1/system/health_check") | (&Method::GET, "/v1/system/readiness_check")
    )
}

/// Create V1 API router - Match Python structure EXACTLY
/// Format: /v1/{module}/{snake_case_endpoint}
fn create_v1_router() -> Router<ApiState> {
    use crate::endpoints::agent;
    use crate::endpoints::burst_engine;
    use crate::endpoints::connectome;
    use crate::endpoints::cortical_area;
    use crate::endpoints::cortical_mapping;
    use crate::endpoints::evolution;
    use crate::endpoints::genome;
    use crate::endpoints::genome_changes;
    use crate::endpoints::input;
    use crate::endpoints::insight;
    use crate::endpoints::modulator;
    use crate::endpoints::monitoring;
    use crate::endpoints::morphology;
    use crate::endpoints::network;
    use crate::endpoints::neuroplasticity;
    use crate::endpoints::outputs;
    use crate::endpoints::physiology;
    use crate::endpoints::region;
    use crate::endpoints::simulation;
    use crate::endpoints::system;
    use crate::endpoints::training;
    use crate::endpoints::visualization; //use crate::endpoints::{agent, system};

    Router::new()
        // ===== AGENT MODULE =====
        .route(
            "/agent/register",
            axum::routing::post(agent::register_agent),
        )
        .route("/agent/heartbeat", axum::routing::post(agent::heartbeat))
        .route("/agent/list", get(agent::list_agents))
        .route("/agent/properties", get(agent::get_agent_properties))
        .route("/agent/shared_mem", get(agent::get_shared_memory))
        .route(
            "/agent/deregister",
            axum::routing::delete(agent::deregister_agent),
        )
        .route(
            "/agent/manual_stimulation",
            axum::routing::post(agent::manual_stimulation),
        )
        .route(
            "/agent/fq_sampler_status",
            get(agent::get_fq_sampler_status),
        )
        .route("/agent/capabilities", get(agent::get_capabilities))
        .route(
            "/agent/capabilities/all",
            get(agent::get_all_agent_capabilities),
        )
        .route(
            "/agent/device_registration_store",
            get(agent::get_device_registration_store),
        )
        .route(
            "/agent/registration_diff",
            get(agent::get_registration_diff),
        )
        .route("/agent/info/:agent_id", get(agent::get_agent_info))
        .route(
            "/agent/properties/:agent_id",
            get(agent::get_agent_properties_path),
        )
        .route(
            "/agent/configure",
            axum::routing::post(agent::post_configure),
        )
        .route(
            "/agent/:agent_id/device_registrations",
            get(agent::export_device_registrations).post(agent::import_device_registrations),
        )
        // ===== SYSTEM MODULE (21 endpoints) =====
        .route("/system/health_check", get(system::get_health_check))
        .route(
            "/system/cortical_area_visualization_skip_rate",
            get(system::get_cortical_area_visualization_skip_rate)
                .put(system::set_cortical_area_visualization_skip_rate),
        )
        .route(
            "/system/cortical_area_visualization_suppression_threshold",
            get(system::get_cortical_area_visualization_suppression_threshold)
                .put(system::set_cortical_area_visualization_suppression_threshold),
        )
        .route("/system/version", get(system::get_version))
        .route("/system/versions", get(system::get_versions))
        .route("/system/configuration", get(system::get_configuration))
        .route(
            "/system/user_preferences",
            get(system::get_user_preferences).put(system::put_user_preferences),
        )
        .route(
            "/system/cortical_area_types",
            get(system::get_cortical_area_types_list),
        )
        .route(
            "/system/enable_visualization_fq_sampler",
            axum::routing::post(system::post_enable_visualization_fq_sampler),
        )
        .route(
            "/system/disable_visualization_fq_sampler",
            axum::routing::post(system::post_disable_visualization_fq_sampler),
        )
        .route("/system/fcl_status", get(system::get_fcl_status_system))
        .route(
            "/system/fcl_reset",
            axum::routing::post(system::post_fcl_reset_system),
        )
        .route("/system/processes", get(system::get_processes))
        .route("/system/unique_logs", get(system::get_unique_logs))
        .route("/system/log_tail", get(system::get_log_tail))
        .route(
            "/system/last_failed_mutation",
            get(system::get_last_failed_mutation),
        )
        .route("/system/logs", axum::routing::post(system::post_logs))
        .route(
            "/system/beacon/subscribers",
            get(system::get_beacon_subscribers),
        )
        .route(
            "/system/beacon/subscribe",
            axum::routing::post(system::post_beacon_subscribe),
        )
        .route(
            "/system/beacon/unsubscribe",
            axum::routing::delete(system::delete_beacon_unsubscribe),
        )
        .route(
            "/system/global_activity_visualization",
            get(system::get_global_activity_visualization)
                .put(system::put_global_activity_visualization),
        )
        .route(
            "/system/circuit_library_path",
            axum::routing::post(system::post_circuit_library_path),
        )
        .route("/system/db/influxdb/test", get(system::get_influxdb_test))
        .route(
            "/system/register",
            axum::routing::post(system::post_register_system),
        )
        // ===== CORTICAL_AREA MODULE (25 endpoints) =====
        .route("/cortical_area/ipu", get(cortical_area::get_ipu))
        .route(
            "/cortical_area/ipu/types",
            get(cortical_area::get_ipu_types),
        )
        .route("/cortical_area/opu", get(cortical_area::get_opu))
        .route(
            "/cortical_area/opu/types",
            get(cortical_area::get_opu_types),
        )
        .route(
            "/cortical_area/cortical_area_id_list",
            get(cortical_area::get_cortical_area_id_list),
        )
        .route(
            "/cortical_area/cortical_area_name_list",
            get(cortical_area::get_cortical_area_name_list),
        )
        .route(
            "/cortical_area/cortical_id_name_mapping",
            get(cortical_area::get_cortical_id_name_mapping),
        )
        .route(
            "/cortical_area/cortical_types",
            get(cortical_area::get_cortical_types),
        )
        .route(
            "/cortical_area/cortical_map_detailed",
            get(cortical_area::get_cortical_map_detailed),
        )
        .route(
            "/cortical_area/cortical_locations_2d",
            get(cortical_area::get_cortical_locations_2d),
        )
        .route(
            "/cortical_area/cortical_area/geometry",
            get(cortical_area::get_cortical_area_geometry),
        )
        .route(
            "/cortical_area/cortical_visibility",
            get(cortical_area::get_cortical_visibility),
        )
        .route(
            "/cortical_area/cortical_name_location",
            axum::routing::post(cortical_area::post_cortical_name_location),
        )
        .route(
            "/cortical_area/parameter_schema",
            get(cortical_area::get_cortical_area_parameter_schema),
        )
        .route(
            "/cortical_area/cortical_area_properties",
            axum::routing::post(cortical_area::post_cortical_area_properties),
        )
        .route(
            "/cortical_area/multi/cortical_area_properties",
            axum::routing::post(cortical_area::post_multi_cortical_area_properties),
        )
        .route(
            "/cortical_area/cortical_area",
            axum::routing::post(cortical_area::post_cortical_area)
                .put(cortical_area::put_cortical_area)
                .delete(cortical_area::delete_cortical_area),
        )
        .route(
            "/cortical_area/custom_cortical_area",
            axum::routing::post(cortical_area::post_custom_cortical_area),
        )
        .route(
            "/cortical_area/classifier",
            axum::routing::post(cortical_area::post_classifier),
        )
        .route(
            "/cortical_area/classifiers",
            axum::routing::get(cortical_area::list_classifiers),
        )
        .route(
            "/cortical_area/classifier/:classifier_id/field",
            axum::routing::post(cortical_area::post_classifier_field)
                .delete(cortical_area::delete_classifier_field),
        )
        .route(
            "/cortical_area/classifier/:classifier_id/answer_modulators",
            axum::routing::post(cortical_area::post_classifier_answer_modulators),
        )
        .route(
            "/cortical_area/classifier/:classifier_id",
            axum::routing::get(cortical_area::get_classifier)
                .put(cortical_area::update_classifier)
                .delete(cortical_area::delete_classifier),
        )
        .route(
            "/cortical_area/clone",
            axum::routing::post(cortical_area::post_clone),
        )
        .route(
            "/cortical_area/move_groups",
            axum::routing::post(cortical_area::post_move_groups),
        )
        .route(
            "/cortical_area/multi/cortical_area",
            put(cortical_area::put_multi_cortical_area)
                .delete(cortical_area::delete_multi_cortical_area),
        )
        .route("/cortical_area/coord_2d", put(cortical_area::put_coord_2d))
        .route(
            "/cortical_area/suppress_cortical_visibility",
            put(cortical_area::put_suppress_cortical_visibility),
        )
        .route("/cortical_area/reset", put(cortical_area::put_reset))
        .route(
            "/cortical_area/reset_weights",
            put(cortical_area::put_reset_weights),
        )
        .route(
            "/cortical_area/visualization",
            get(cortical_area::get_visualization),
        )
        .route(
            "/cortical_area/batch_operations",
            axum::routing::post(cortical_area::post_batch_operations),
        )
        .route("/cortical_area/ipu/list", get(cortical_area::get_ipu_list))
        .route("/cortical_area/opu/list", get(cortical_area::get_opu_list))
        .route(
            "/cortical_area/coordinates_3d",
            put(cortical_area::put_coordinates_3d),
        )
        .route(
            "/cortical_area/bulk_delete",
            axum::routing::delete(cortical_area::delete_bulk),
        )
        .route(
            "/cortical_area/resize",
            axum::routing::post(cortical_area::post_resize),
        )
        .route(
            "/cortical_area/reposition",
            axum::routing::post(cortical_area::post_reposition),
        )
        .route(
            "/cortical_area/voxel_neurons",
            get(cortical_area::get_voxel_neurons).post(cortical_area::post_voxel_neurons),
        )
        .route(
            "/cortical_area/memory",
            get(cortical_area::get_memory_cortical_area),
        )
        .route(
            "/cortical_area/learning_frozen",
            put(cortical_area::put_learning_frozen),
        )
        .route(
            "/cortical_area/cortical_area_index_list",
            get(cortical_area::get_cortical_area_index_list),
        )
        .route(
            "/cortical_area/cortical_idx_mapping",
            get(cortical_area::get_cortical_idx_mapping),
        )
        .route(
            "/cortical_area/mapping_restrictions",
            get(cortical_area::get_mapping_restrictions_query)
                .post(cortical_area::post_mapping_restrictions),
        )
        .route(
            "/cortical_area/:cortical_id/memory_usage",
            get(cortical_area::get_memory_usage),
        )
        .route(
            "/cortical_area/:cortical_id/neuron_count",
            get(cortical_area::get_area_neuron_count),
        )
        .route(
            "/cortical_area/cortical_type_options",
            axum::routing::post(cortical_area::post_cortical_type_options),
        )
        .route(
            "/cortical_area/mapping_restrictions_between_areas",
            axum::routing::post(cortical_area::post_mapping_restrictions_between_areas),
        )
        .route("/cortical_area/coord_3d", put(cortical_area::put_coord_3d))
        .route("/modulator/types", get(modulator::get_modulator_types))
        .route("/modulator/modulators", get(modulator::get_modulators))
        .route(
            "/modulator/modulator/:modulator_id",
            get(modulator::get_modulator),
        )
        .route(
            "/modulator/modulator",
            axum::routing::post(modulator::post_modulator)
                .put(modulator::put_modulator)
                .delete(modulator::delete_modulator),
        )
        .route(
            "/modulator/rename",
            axum::routing::put(modulator::put_rename_modulator),
        )
        .route(
            "/modulator/usage/:modulator_id",
            get(modulator::get_modulator_usage),
        )
        // ===== MORPHOLOGY MODULE (14 endpoints) =====
        .route(
            "/morphology/morphology_list",
            get(morphology::get_morphology_list),
        )
        .route(
            "/morphology/morphology_types",
            get(morphology::get_morphology_types),
        )
        .route("/morphology/list/types", get(morphology::get_list_types))
        .route(
            "/morphology/morphologies",
            get(morphology::get_morphologies),
        )
        .route(
            "/morphology/morphology",
            axum::routing::post(morphology::post_morphology)
                .put(morphology::put_morphology)
                .delete(morphology::delete_morphology_by_name),
        )
        .route(
            "/morphology/rename",
            axum::routing::put(morphology::put_rename_morphology),
        )
        .route(
            "/morphology/morphology_properties",
            axum::routing::post(morphology::post_morphology_properties),
        )
        .route(
            "/morphology/morphology_usage",
            axum::routing::post(morphology::post_morphology_usage),
        )
        .route("/morphology/list", get(morphology::get_list))
        .route("/morphology/info/:morphology_id", get(morphology::get_info))
        .route(
            "/morphology/create",
            axum::routing::post(morphology::post_create),
        )
        .route(
            "/morphology/update",
            axum::routing::put(morphology::put_update),
        )
        .route(
            "/morphology/delete/:morphology_id",
            axum::routing::delete(morphology::delete_morphology),
        )
        // ===== REGION MODULE (12 endpoints) =====
        .route("/region/regions_members", get(region::get_regions_members))
        .route(
            "/region/region",
            axum::routing::post(region::post_region)
                .put(region::put_region)
                .delete(region::delete_region),
        )
        .route("/region/clone", axum::routing::post(region::post_clone))
        .route(
            "/region/relocate_members",
            put(region::put_relocate_members),
        )
        .route(
            "/region/region_and_members",
            axum::routing::delete(region::delete_region_and_members),
        )
        .route("/region/regions", get(region::get_regions))
        .route("/region/region_titles", get(region::get_region_titles))
        .route("/region/region/:region_id", get(region::get_region_detail))
        .route(
            "/region/change_region_parent",
            put(region::put_change_region_parent),
        )
        .route(
            "/region/change_cortical_area_region",
            put(region::put_change_cortical_area_region),
        )
        // ===== CORTICAL_MAPPING MODULE (8 endpoints) =====
        .route(
            "/cortical_mapping/afferents",
            axum::routing::post(cortical_mapping::post_afferents),
        )
        .route(
            "/cortical_mapping/efferents",
            axum::routing::post(cortical_mapping::post_efferents),
        )
        .route(
            "/cortical_mapping/mapping_properties",
            axum::routing::post(cortical_mapping::post_mapping_properties)
                .put(cortical_mapping::put_mapping_properties),
        )
        .route(
            "/cortical_mapping/mapping",
            get(cortical_mapping::get_mapping).delete(cortical_mapping::delete_mapping),
        )
        .route(
            "/cortical_mapping/mapping_list",
            get(cortical_mapping::get_mapping_list),
        )
        .route(
            "/cortical_mapping/rule_schema",
            get(cortical_mapping::get_rule_schema),
        )
        .route(
            "/cortical_mapping/twin_diagnostic",
            get(cortical_mapping::get_twin_diagnostic),
        )
        .route(
            "/cortical_mapping/batch_update",
            axum::routing::post(cortical_mapping::post_batch_update),
        )
        .route(
            "/cortical_mapping/plasticity_frozen",
            get(cortical_mapping::get_plasticity_frozen)
                .put(cortical_mapping::put_plasticity_frozen),
        )
        .route(
            "/cortical_mapping/mapping",
            axum::routing::post(cortical_mapping::post_mapping).put(cortical_mapping::put_mapping),
        )
        .route(
            "/cortical_mapping/reset_weights",
            put(cortical_mapping::put_reset_weights),
        )
        // ===== CONNECTOME MODULE (21 endpoints) =====
        .route(
            "/connectome/cortical_areas/list/detailed",
            get(connectome::get_cortical_areas_list_detailed),
        )
        .route(
            "/connectome/properties/dimensions",
            get(connectome::get_properties_dimensions),
        )
        .route(
            "/connectome/properties/mappings",
            get(connectome::get_properties_mappings),
        )
        .route("/connectome/snapshot", get(connectome::get_snapshot))
        .route(
            "/connectome/learning_frozen",
            get(connectome::get_learning_frozen),
        )
        .route("/connectome/stats", get(connectome::get_stats))
        .route("/connectome/io_plates", get(connectome::get_io_plates))
        .route(
            "/connectome/io_plate_scope",
            get(connectome::get_io_plate_scope).put(connectome::put_io_plate_scope),
        )
        .route(
            "/connectome/io_plates/unlock",
            axum::routing::post(connectome::post_io_plates_unlock),
        )
        .route(
            "/connectome/io_plates/move",
            axum::routing::put(connectome::put_io_plates_move),
        )
        .route(
            "/connectome/batch_neuron_operations",
            axum::routing::post(connectome::post_batch_neuron_operations),
        )
        .route(
            "/connectome/batch_synapse_operations",
            axum::routing::post(connectome::post_batch_synapse_operations),
        )
        .route(
            "/connectome/neuron_count",
            get(connectome::get_neuron_count),
        )
        .route(
            "/connectome/synapse_count",
            get(connectome::get_synapse_count),
        )
        .route("/connectome/paths", get(connectome::get_paths))
        .route(
            "/connectome/cumulative_stats",
            get(connectome::get_cumulative_stats),
        )
        .route(
            "/connectome/area_details",
            get(connectome::get_area_details),
        )
        .route(
            "/connectome/rebuild",
            axum::routing::post(connectome::post_rebuild),
        )
        .route("/connectome/structure", get(connectome::get_structure))
        .route(
            "/connectome/clear",
            axum::routing::post(connectome::post_clear),
        )
        .route("/connectome/validation", get(connectome::get_validation))
        .route("/connectome/topology", get(connectome::get_topology))
        .route(
            "/connectome/optimize",
            axum::routing::post(connectome::post_optimize),
        )
        .route(
            "/connectome/connectivity_matrix",
            get(connectome::get_connectivity_matrix),
        )
        .route(
            "/connectome/neurons/batch",
            axum::routing::post(connectome::post_neurons_batch),
        )
        .route(
            "/connectome/synapses/batch",
            axum::routing::post(connectome::post_synapses_batch),
        )
        .route(
            "/connectome/cortical_areas/list/summary",
            get(connectome::get_cortical_areas_list_summary),
        )
        .route(
            "/connectome/cortical_areas/list/transforming",
            get(connectome::get_cortical_areas_list_transforming),
        )
        .route(
            "/connectome/cortical_area/list/types",
            get(connectome::get_cortical_area_list_types),
        )
        .route(
            "/connectome/cortical_area/:cortical_id/neurons",
            get(connectome::get_cortical_area_neurons),
        )
        .route(
            "/connectome/cortical_area/:cortical_id/neuron_state",
            get(connectome::get_cortical_area_neuron_state),
        )
        .route(
            "/connectome/:cortical_area_id/synapses/incoming",
            get(connectome::get_area_synapses_incoming),
        )
        .route(
            "/connectome/:cortical_area_id/synapses",
            get(connectome::get_area_synapses),
        )
        .route(
            "/connectome/cortical_info/:cortical_area",
            get(connectome::get_cortical_info),
        )
        .route(
            "/connectome/stats/cortical/cumulative/:cortical_area",
            get(connectome::get_stats_cortical_cumulative),
        )
        .route(
            "/connectome/neuron/:neuron_id/properties",
            get(connectome::get_neuron_properties_by_id),
        )
        .route(
            "/connectome/neuron_properties",
            get(connectome::get_neuron_properties_query),
        )
        .route(
            "/connectome/neuron_properties_at",
            get(connectome::get_neuron_properties_at_query),
        )
        .route(
            "/connectome/memory_neuron",
            get(connectome::get_memory_neuron).delete(connectome::delete_memory_neurons),
        )
        .route(
            "/connectome/area_neurons",
            get(connectome::get_area_neurons_query),
        )
        .route(
            "/connectome/fire_queue/:cortical_area",
            get(connectome::get_fire_queue_area),
        )
        .route(
            "/connectome/plasticity",
            get(connectome::get_plasticity_info),
        )
        .route("/connectome/path", get(connectome::get_path_query))
        .route(
            "/connectome/download",
            get(connectome::get_download_connectome),
        )
        .route(
            "/connectome/download-bytes",
            get(connectome::get_download_connectome_bytes),
        )
        .route(
            "/connectome/download-cortical-area/:cortical_area",
            get(connectome::get_download_cortical_area),
        )
        .route(
            "/connectome/directory",
            get(connectome::get_connectome_directory),
        )
        // Connectome artifacts routinely exceed Axum's default 2 MiB body
        // limit. Leave size policy to connectome validation, not HTTP framing.
        .route(
            "/connectome/upload",
            axum::routing::post(connectome::post_upload_connectome)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/connectome/validate",
            axum::routing::post(connectome::post_validate_connectome)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/connectome/migrate",
            axum::routing::post(connectome::post_migrate_connectome)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/connectome/upload-saved",
            axum::routing::post(connectome::post_upload_connectome_saved),
        )
        .route(
            "/connectome/upload-cortical-area",
            axum::routing::post(connectome::post_upload_cortical_area),
        )
        // ===== BURST_ENGINE MODULE (14 endpoints) =====
        .route(
            "/burst_engine/simulation_timestep",
            get(burst_engine::get_simulation_timestep).post(burst_engine::post_simulation_timestep),
        )
        .route("/burst_engine/fcl", get(burst_engine::get_fcl))
        .route(
            "/burst_engine/fcl/neuron",
            get(burst_engine::get_fcl_neuron),
        )
        .route(
            "/burst_engine/fire_queue",
            get(burst_engine::get_fire_queue),
        )
        .route(
            "/burst_engine/fire_queue/detailed",
            get(burst_engine::get_fire_queue_detailed),
        )
        .route(
            "/burst_engine/fire_queue/counts",
            get(burst_engine::get_fire_queue_counts),
        )
        .route(
            "/burst_engine/fire_queue/neuron",
            get(burst_engine::get_fire_queue_neuron),
        )
        .route(
            "/burst_engine/fcl_reset",
            axum::routing::post(burst_engine::post_fcl_reset),
        )
        .route(
            "/burst_engine/fcl_status",
            get(burst_engine::get_fcl_status),
        )
        .route(
            "/burst_engine/fcl_sampler/config",
            get(burst_engine::get_fcl_sampler_config).post(burst_engine::post_fcl_sampler_config),
        )
        .route(
            "/burst_engine/fcl_sampler/area/:area_id/sample_rate",
            get(burst_engine::get_area_fcl_sample_rate)
                .post(burst_engine::post_area_fcl_sample_rate),
        )
        .route(
            "/burst_engine/fire_ledger/default_window_size",
            get(burst_engine::get_fire_ledger_default_window_size)
                .put(burst_engine::put_fire_ledger_default_window_size),
        )
        .route(
            "/burst_engine/fire_history",
            get(burst_engine::get_fire_history).delete(burst_engine::delete_fire_history),
        )
        .route(
            "/burst_engine/fire_ledger/areas_window_config",
            get(burst_engine::get_fire_ledger_areas_window_config),
        )
        .route("/burst_engine/stats", get(burst_engine::get_stats))
        .route("/burst_engine/status", get(burst_engine::get_status))
        .route(
            "/burst_engine/control",
            axum::routing::post(burst_engine::post_control),
        )
        .route(
            "/burst_engine/burst_counter",
            get(burst_engine::get_burst_counter),
        )
        .route(
            "/burst_engine/start",
            axum::routing::post(burst_engine::post_start),
        )
        .route(
            "/burst_engine/stop",
            axum::routing::post(burst_engine::post_stop),
        )
        .route(
            "/burst_engine/hold",
            axum::routing::post(burst_engine::post_hold),
        )
        .route(
            "/burst_engine/step",
            axum::routing::post(burst_engine::post_step),
        )
        .route(
            "/burst_engine/resume",
            axum::routing::post(burst_engine::post_resume),
        )
        .route(
            "/burst_engine/config",
            get(burst_engine::get_config).put(burst_engine::put_config),
        )
        .route(
            "/burst_engine/fire_ledger/area/:area_id/window_size",
            get(burst_engine::get_fire_ledger_area_window_size)
                .put(burst_engine::put_fire_ledger_area_window_size),
        )
        .route(
            "/burst_engine/fire_ledger/area/:area_id/history",
            get(burst_engine::get_fire_ledger_history),
        )
        .route(
            "/burst_engine/membrane_potentials",
            get(burst_engine::get_membrane_potentials).put(burst_engine::put_membrane_potentials),
        )
        .route(
            "/burst_engine/frequency_status",
            get(burst_engine::get_frequency_status),
        )
        .route(
            "/burst_engine/measure_frequency",
            axum::routing::post(burst_engine::post_measure_frequency),
        )
        .route(
            "/burst_engine/frequency_history",
            get(burst_engine::get_frequency_history),
        )
        .route(
            "/burst_engine/force_connectome_integration",
            axum::routing::post(burst_engine::post_force_connectome_integration),
        )
        // ===== GENOME MODULE (22 endpoints) =====
        .route("/genome/file_name", get(genome::get_file_name))
        .route("/genome/circuits", get(genome::get_circuits))
        .route(
            "/genome/amalgamation_destination",
            axum::routing::post(genome::post_amalgamation_destination),
        )
        .route(
            "/genome/amalgamation_cancellation",
            axum::routing::delete(genome::delete_amalgamation_cancellation),
        )
        .route(
            "/feagi/genome/append",
            axum::routing::post(genome::post_genome_append),
        )
        .route(
            "/genome/upload/barebones",
            axum::routing::post(genome::post_upload_barebones_genome),
        )
        .route(
            "/genome/upload/essential",
            axum::routing::post(genome::post_upload_essential_genome),
        )
        .route("/genome/name", get(genome::get_name))
        .route("/genome/timestamp", get(genome::get_timestamp))
        .route("/genome/save", axum::routing::post(genome::post_save))
        .route("/genome/load", axum::routing::post(genome::post_load))
        .route(
            "/genome/upload",
            axum::routing::post(genome::post_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/genome/download", get(genome::get_download))
        .route("/genome/properties", get(genome::get_properties))
        .route(
            "/genome/validate",
            axum::routing::post(genome::post_validate),
        )
        .route(
            "/genome/transform",
            axum::routing::post(genome::post_transform),
        )
        .route("/genome/clone", axum::routing::post(genome::post_clone))
        .route("/genome/reset", axum::routing::post(genome::post_reset))
        .route("/genome/metadata", get(genome::get_metadata))
        .route("/genome/merge", axum::routing::post(genome::post_merge))
        .route("/genome/diff", get(genome::get_diff))
        .route(
            "/genome/export_format",
            axum::routing::post(genome::post_export_format),
        )
        .route("/genome/amalgamation", get(genome::get_amalgamation))
        .route("/genome/changes", get(genome_changes::get_changes))
        .route(
            "/genome/changes/apply",
            axum::routing::post(genome_changes::post_apply_change),
        )
        .route(
            "/genome/amalgamation_history",
            get(genome::get_amalgamation_history_exact),
        )
        .route(
            "/genome/cortical_template",
            get(genome::get_cortical_template),
        )
        .route("/genome/defaults/files", get(genome::get_defaults_files))
        .route("/genome/download_region", get(genome::get_download_region))
        .route("/genome/genome_number", get(genome::get_genome_number))
        .route(
            "/genome/amalgamation_by_filename",
            axum::routing::post(genome::post_amalgamation_by_filename),
        )
        .route(
            "/genome/amalgamation_by_payload",
            axum::routing::post(genome::post_amalgamation_by_payload)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/genome/block_wiring",
            axum::routing::post(crate::endpoints::block_wiring::post_block_wiring),
        )
        .route(
            "/genome/block_wiring_removal",
            axum::routing::post(crate::endpoints::block_wiring::post_block_wiring_removal),
        )
        .route(
            "/genome/amalgamation_by_payload_with_fit",
            axum::routing::post(genome::post_amalgamation_by_payload_with_fit)
                .layer(DefaultBodyLimit::disable()),
        )
        // Genome multipart / large JSON uploads exceed Axum's default 2 MiB body
        // limit. Size policy stays with genome validation, not HTTP framing.
        .route(
            "/genome/amalgamation_by_upload",
            axum::routing::post(genome::post_amalgamation_by_upload)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/genome/append-file",
            axum::routing::post(genome::post_append_file).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/genome/upload/file",
            axum::routing::post(genome::post_upload_file).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/genome/upload/file/edit",
            axum::routing::post(genome::post_upload_file_edit).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/genome/upload/string",
            axum::routing::post(genome::post_upload_string),
        )
        // ===== NEUROPLASTICITY MODULE (7 endpoints) =====
        .route(
            "/neuroplasticity/plasticity_queue_depth",
            get(neuroplasticity::get_plasticity_queue_depth)
                .put(neuroplasticity::put_plasticity_queue_depth),
        )
        .route("/neuroplasticity/status", get(neuroplasticity::get_status))
        .route(
            "/neuroplasticity/transforming",
            get(neuroplasticity::get_transforming),
        )
        .route(
            "/neuroplasticity/configure",
            axum::routing::post(neuroplasticity::post_configure),
        )
        .route(
            "/neuroplasticity/enable/:area_id",
            axum::routing::post(neuroplasticity::post_enable_area),
        )
        .route(
            "/neuroplasticity/disable/:area_id",
            axum::routing::post(neuroplasticity::post_disable_area),
        )
        // ===== INSIGHT MODULE (6 endpoints) =====
        .route(
            "/insight/neurons/membrane_potential_status",
            axum::routing::post(insight::post_neurons_membrane_potential_status),
        )
        .route(
            "/insight/neuron/synaptic_potential_status",
            axum::routing::post(insight::post_neuron_synaptic_potential_status),
        )
        .route(
            "/insight/neurons/membrane_potential_set",
            axum::routing::post(insight::post_neurons_membrane_potential_set),
        )
        .route(
            "/insight/neuron/synaptic_potential_set",
            axum::routing::post(insight::post_neuron_synaptic_potential_set),
        )
        .route("/insight/analytics", get(insight::get_analytics))
        .route("/insight/data", get(insight::get_data))
        // ===== INPUT MODULE (4 endpoints) =====
        .route(
            "/input/vision",
            get(input::get_vision).post(input::post_vision),
        )
        .route("/input/sources", get(input::get_sources))
        .route(
            "/input/configure",
            axum::routing::post(input::post_configure),
        )
        .route(
            "/input/sensor_snapshot/last",
            get(input::get_sensor_snapshot_last),
        )
        // ===== OUTPUTS MODULE (2 endpoints) - Python uses /v1/output (singular)
        .route("/output/targets", get(outputs::get_targets))
        .route(
            "/output/motor_snapshot/last",
            get(outputs::get_motor_snapshot_last),
        )
        .route(
            "/output/configure",
            axum::routing::post(outputs::post_configure),
        )
        // ===== PHYSIOLOGY MODULE (2 endpoints) =====
        .route(
            "/physiology/",
            get(physiology::get_physiology).put(physiology::put_physiology),
        )
        // ===== SIMULATION MODULE (6 endpoints) =====
        .route(
            "/simulation/upload/string",
            axum::routing::post(simulation::post_stimulation_upload),
        )
        .route(
            "/simulation/reset",
            axum::routing::post(simulation::post_reset),
        )
        .route("/simulation/status", get(simulation::get_status))
        .route("/simulation/stats", get(simulation::get_stats))
        .route(
            "/simulation/config",
            axum::routing::post(simulation::post_config),
        )
        .route(
            "/simulation/stimulus_schedule",
            get(simulation::get_stimulus_schedules)
                .post(simulation::post_stimulus_schedule)
                .delete(simulation::delete_stimulus_schedules_by_label),
        )
        .route(
            "/simulation/stimulus_schedule/:schedule_id",
            axum::routing::delete(simulation::delete_stimulus_schedule),
        )
        .route(
            "/simulation/stimulus_schedule/renew",
            axum::routing::post(simulation::post_stimulus_schedule_renew_by_label),
        )
        .route(
            "/simulation/stimulus_schedule/:schedule_id/renew",
            axum::routing::post(simulation::post_stimulus_schedule_renew),
        )
        // ===== TRAINING MODULE (25 endpoints) =====
        .route("/training/shock", axum::routing::post(training::post_shock))
        .route("/training/shock/options", get(training::get_shock_options))
        .route("/training/shock/status", get(training::get_shock_status))
        .route(
            "/training/shock/activate",
            axum::routing::post(training::post_shock_activate),
        )
        .route(
            "/training/reward/intensity",
            axum::routing::post(training::post_reward_intensity),
        )
        .route(
            "/training/reward",
            axum::routing::post(training::post_reward),
        )
        .route(
            "/training/punishment/intensity",
            axum::routing::post(training::post_punishment_intensity),
        )
        .route(
            "/training/punishment",
            axum::routing::post(training::post_punishment),
        )
        .route(
            "/training/gameover",
            axum::routing::post(training::post_gameover),
        )
        .route("/training/brain_fitness", get(training::get_brain_fitness))
        .route(
            "/training/fitness_criteria",
            get(training::get_fitness_criteria)
                .put(training::put_fitness_criteria)
                .post(training::post_fitness_criteria),
        )
        .route(
            "/training/fitness_stats",
            get(training::get_fitness_stats)
                .put(training::put_fitness_stats)
                .delete(training::delete_fitness_stats),
        )
        .route(
            "/training/reset_fitness_stats",
            axum::routing::delete(training::delete_reset_fitness_stats),
        )
        .route(
            "/training/training_report",
            get(training::get_training_report),
        )
        .route("/training/status", get(training::get_status))
        .route("/training/stats", get(training::get_stats))
        .route(
            "/training/config",
            axum::routing::post(training::post_config),
        )
        // ===== VISUALIZATION MODULE (4 endpoints) =====
        .route(
            "/visualization/register_client",
            axum::routing::post(visualization::post_register_client),
        )
        .route(
            "/visualization/unregister_client",
            axum::routing::post(visualization::post_unregister_client),
        )
        .route(
            "/visualization/heartbeat",
            axum::routing::post(visualization::post_heartbeat),
        )
        .route("/visualization/status", get(visualization::get_status))
        // ===== MONITORING MODULE (5 endpoints) =====
        .route("/monitoring/status", get(monitoring::get_status))
        .route("/monitoring/metrics", get(monitoring::get_metrics))
        .route("/monitoring/data", get(monitoring::get_data))
        .route("/monitoring/performance", get(monitoring::get_performance))
        .route(
            "/monitoring/cortical_activity",
            get(monitoring::get_cortical_activity),
        )
        // ===== EVOLUTION MODULE (3 endpoints) =====
        .route("/evolution/status", get(evolution::get_status))
        .route(
            "/evolution/config",
            axum::routing::post(evolution::post_config),
        )
        // ===== NETWORK MODULE (3 endpoints) =====
        .route("/network/status", get(network::get_status))
        .route("/network/config", axum::routing::post(network::post_config))
        .route(
            "/network/connection_info",
            get(network::get_connection_info),
        )
}

/// OpenAPI spec handler
#[allow(dead_code)] // In development - will be wired to OpenAPI route
async fn openapi_spec() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

// ============================================================================
// CORS CONFIGURATION
// ============================================================================

/// Create CORS layer for the API
///
/// TODO: Configure for production:
/// - Restrict allowed origins
/// - Allowed methods restricted
/// - Credentials support as needed
fn create_cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
}

/// Maximum characters retained from a failed mutation response body.
const FAILED_MUTATION_ERROR_PREVIEW_CHARS: usize = 500;

/// Paths that must never overwrite the last-failed-mutation slot.
fn is_failed_mutation_excluded_path(path: &str) -> bool {
    matches!(
        path,
        "/v1/system/last_failed_mutation"
            | "/v1/system/health_check"
            | "/v1/system/readiness_check"
            | "/v1/system/log_tail"
    )
}

/// Extract a compact error string from a JSON API error body when present.
fn error_message_from_response_body(bytes: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let message = value
        .get("message")
        .and_then(|v| v.as_str())
        .or_else(|| value.get("error").and_then(|v| v.as_str()))?;
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return None;
    }
    let preview: String = trimmed
        .chars()
        .take(FAILED_MUTATION_ERROR_PREVIEW_CHARS)
        .collect();
    Some(preview)
}

/// Record the most recent failed mutating HTTP request for agent diagnostics.
/// Attribute genome changes made while handling this request.
///
/// Reads the caller identity from `X-FEAGI-Agent-Id` (rejecting an invalid value
/// with 400) and gives every change the request records one shared group id.
async fn attribute_genome_changes(
    State(state): State<ApiState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    use feagi_services::change_ledger::{with_change_context, ChangeContext};

    let Some(ledger) = state.change_ledger.as_ref() else {
        return next.run(request).await;
    };
    let agent_id = match request
        .headers()
        .get(crate::endpoints::genome_changes::AGENT_ID_HEADER)
    {
        None => None,
        Some(raw) => {
            let validated = raw
                .to_str()
                .map_err(|_| {
                    crate::common::ApiError::invalid_input("X-FEAGI-Agent-Id must be visible ASCII")
                })
                .and_then(|value| {
                    ledger
                        .validate_agent_id(value)
                        .map_err(crate::common::ApiError::from)
                });
            match validated {
                Ok(agent_id) => Some(agent_id),
                Err(error) => return error.into_response(),
            }
        }
    };
    let context = ChangeContext {
        agent_id,
        group_id: Some(uuid::Uuid::now_v7().to_string()),
        source: Default::default(),
        replay: None,
    };
    with_change_context(context, next.run(request)).await
}

async fn record_failed_mutations(
    State(state): State<ApiState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let content_type = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let content_length = request
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());

    let response = next.run(request).await;

    let is_mutation = matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if !is_mutation || response.status().as_u16() < 400 || is_failed_mutation_excluded_path(&path) {
        return response;
    }

    let status = response.status().as_u16();
    let (parts, body) = response.into_parts();
    let body_bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => {
            return Response::from_parts(parts, Body::empty());
        }
    };
    let error_message = error_message_from_response_body(&body_bytes);
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);

    *state.last_failed_mutation.lock() = Some(crate::endpoints::system::LastFailedMutation {
        method: method.as_str().to_string(),
        path,
        status,
        content_type,
        content_length,
        error_message,
        timestamp_ms,
    });

    Response::from_parts(parts, Body::from(body_bytes))
}

/// True when the request is a `multipart/form-data` upload.
///
/// Artifact endpoints (connectome/genome files) must keep the original body
/// stream. Buffering them here duplicates large payloads and can hide the
/// real upload size from later extractors.
fn is_multipart_form_request(parts: &axum::http::request::Parts) -> bool {
    parts
        .headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|content_type| content_type.split(';').next())
        .is_some_and(|media_type| {
            media_type
                .trim()
                .eq_ignore_ascii_case("multipart/form-data")
        })
}

/// Middleware to log request and response bodies for debugging
async fn log_request_response_bodies(
    request: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let (parts, body) = request.into_parts();

    // Only log bodies for POST/PUT/PATCH/DELETE requests
    let should_log_request = matches!(parts.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    let pass_through_body = !should_log_request || is_multipart_form_request(&parts);

    let request = if pass_through_body {
        Request::from_parts(parts, body)
    } else {
        match body.collect().await {
            Ok(collected) => {
                let bytes = collected.to_bytes();
                if let Ok(body_str) = String::from_utf8(bytes.to_vec()) {
                    if !body_str.is_empty() {
                        tracing::trace!(target: "feagi-api", "Request body: {}", body_str);
                    }
                }
                Request::from_parts(parts, Body::from(bytes))
            }
            Err(_) => {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    };

    // Call the next handler
    let response = next.run(request).await;

    // Log response body
    let (parts, body) = response.into_parts();

    match body.collect().await {
        Ok(collected) => {
            let bytes = collected.to_bytes();
            // Log response body if it's JSON and not too large
            if bytes.len() < 10000 {
                // Only log responses < 10KB
                if let Ok(body_str) = String::from_utf8(bytes.to_vec()) {
                    if !body_str.is_empty() && body_str.starts_with('{') {
                        tracing::trace!(target: "feagi-api", "Response body: {}", body_str);
                    }
                }
            }
            // Reconstruct response
            Ok(Response::from_parts(parts, Body::from(bytes)))
        }
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

// ============================================================================
// HELPER HANDLERS
// ============================================================================

/// Root redirect handler - redirects to Swagger UI
async fn root_redirect() -> Redirect {
    Redirect::permanent("/swagger-ui/")
}

// Custom Swagger UI with FEAGI branding and dark/light themes
// Embedded from templates/custom-swagger-ui.html at compile time
async fn custom_swagger_ui() -> Html<&'static str> {
    const CUSTOM_SWAGGER_HTML: &str = include_str!("../../../templates/custom-swagger-ui.html");
    Html(CUSTOM_SWAGGER_HTML)
}

// ============================================================================
// PLACEHOLDER HANDLERS (for endpoints not yet implemented)
// ============================================================================

/// Placeholder handler for unimplemented endpoints
/// Returns 501 Not Implemented with a clear message
#[allow(dead_code)] // In development - will be used for placeholder routes
async fn placeholder_handler(State(_state): State<ApiState>) -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "Not yet implemented",
            "message": "This endpoint is registered but not yet implemented in Rust. See Python implementation."
        }))
    ).into_response()
}

/// Placeholder health check - returns basic response
#[allow(dead_code)] // In development - will be used for basic health route
async fn placeholder_health_check(State(_state): State<ApiState>) -> Response {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "message": "Health check placeholder - Python-compatible path structure confirmed",
            "burst_engine": false,
            "brain_readiness": false
        })),
    )
        .into_response()
}
