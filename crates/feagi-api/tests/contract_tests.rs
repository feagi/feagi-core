// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

#![allow(dead_code, unused_imports, unused_variables)] // TODO: Update tests to use new API

//! Contract Tests for FEAGI Rust API
//!
//! These tests ensure that the Rust API produces correct responses
//! and handles errors properly.
//!
//! NOTE: Currently disabled - tests need to be updated to use axum test utilities
//! instead of tower::util::ServiceExt (which requires the "util" feature).
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::{engine::general_purpose, Engine as _};
#[cfg(feature = "feagi-agent")]
use feagi_agent::clients::{AgentRegistrationStatus, CommandControlAgent};
#[cfg(feature = "feagi-agent")]
use feagi_agent::command_and_control::FeagiMessage;
#[cfg(feature = "feagi-agent")]
use feagi_agent::server::auth::DummyAuth;
#[cfg(feature = "feagi-agent")]
use feagi_agent::server::{AgentLivenessConfig, FeagiAgentHandler};
#[cfg(feature = "feagi-agent")]
use feagi_agent::AgentCapabilities;
#[cfg(feature = "feagi-agent")]
use feagi_agent::{AgentDescriptor, AuthToken};
#[cfg(feature = "feagi-agent")]
use feagi_api::common::agent_registration::{
    auto_create_cortical_areas_from_device_registrations,
    derive_motor_cortical_ids_from_device_registrations,
    derive_sensory_cortical_ids_from_device_registrations,
};
#[cfg(feature = "feagi-agent")]
use feagi_api::common::device_registration_store::build_device_registration_store_compare;
use feagi_api::common::{Json as ApiJson, State as ApiStateExtract};
use feagi_api::endpoints::agent::register_agent;
use feagi_api::endpoints::cortical_area::delete_multi_cortical_area;
#[cfg(feature = "feagi-agent")]
use feagi_api::endpoints::genome::post_upload;
use feagi_api::transports::http::server::{create_http_server, ApiState};
use feagi_api::v1::AgentRegistrationRequest;
use feagi_brain_development::ConnectomeManager;
use feagi_evolutionary::templates::create_genome_with_core_areas;
#[cfg(feature = "feagi-agent")]
use feagi_io::protocol_implementations::websocket::websocket_std::{
    FeagiWebSocketServerPublisherProperties, FeagiWebSocketServerPullerProperties,
    FeagiWebSocketServerRouterProperties,
};
#[cfg(feature = "feagi-agent")]
use feagi_io::traits_and_enums::client::{FeagiClient, FeagiClientPusher};
#[cfg(feature = "feagi-agent")]
use feagi_io::AgentID;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::TracingMutex;
use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
use feagi_npu_runtime::StdRuntime;
#[cfg(feature = "feagi-agent")]
use feagi_serialization::FeagiByteContainer;
use feagi_services::change_ledger::{
    ChangeLedger, ChangeLedgerConfig, RecordingConnectomeService, RecordingGenomeService,
};
use feagi_services::impls::{
    AnalyticsServiceImpl, ConnectomeServiceImpl, GenomeServiceImpl, NeuronServiceImpl,
    RuntimeServiceImpl, SystemServiceImpl,
};
use feagi_services::types::{CreateBrainRegionParams, CreateCorticalAreaParams};
#[cfg(feature = "feagi-agent")]
use feagi_services::RuntimeService;
use feagi_services::{ConnectomeService, GenomeService};
#[cfg(feature = "feagi-agent")]
use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
#[cfg(feature = "feagi-agent")]
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, IOCorticalAreaConfigurationFlag, PercentageNeuronPositioning,
};
#[cfg(feature = "feagi-agent")]
use feagi_structures::genomic::cortical_area::CorticalID;
#[cfg(feature = "feagi-agent")]
use feagi_structures::genomic::SensoryCorticalUnit;
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::collections::HashMap;
#[cfg(feature = "feagi-agent")]
use std::collections::HashSet;
#[cfg(feature = "feagi-agent")]
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(feature = "feagi-agent")]
use std::time::{Duration, Instant};
use tower::ServiceExt;
// tower::util::ServiceExt requires the "util" feature which may not be enabled
// Using axum's test utilities instead

/// Build ApiState with initialized components.
/// Each test gets a fresh, isolated manager (no singleton conflicts)
/// Last frequency applied through the mock runtime (f64 bits); 0 means never set.
static MOCK_RUNTIME_FREQUENCY_BITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
use std::sync::atomic::Ordering;

/// Workspace-level `feagi_configuration.toml` checked into this repository.
fn repo_config_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../feagi_configuration.toml")
}

/// Point `FEAGI_CONFIG_PATH` at the repo config exactly once per process (library code
/// resolves configuration through this variable). Tests that need a different config
/// go through [`set_temp_config`], which serializes on `CONFIG_ENV_LOCK`.
fn ensure_base_config_env() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        if std::env::var_os("FEAGI_CONFIG_PATH").is_none() {
            std::env::set_var("FEAGI_CONFIG_PATH", repo_config_path());
        }
    });
}

fn build_test_state() -> ApiState {
    ensure_base_config_env();

    // Initialize NPU (fire_ledger_window=10)
    let runtime = StdRuntime;
    let backend = CPUBackend::new();
    let npu_result = RustNPU::new(runtime, backend, 1_000_000, 10_000_000, 10).unwrap();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(npu_result),
        "api-contract-test-npu",
    ));

    // Create isolated ConnectomeManager for testing (bypasses singleton)
    let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
        Arc::clone(&npu),
    )));

    // Create services
    let genome_service_impl = Arc::new(GenomeServiceImpl::new(Arc::clone(&manager)));
    let current_genome = genome_service_impl.get_current_genome_arc();
    let genome_load_counter = genome_service_impl.get_genome_load_counter_arc();
    let genome_load_timestamp = genome_service_impl.get_genome_load_timestamp_arc();
    {
        let mut genome_guard = current_genome.write();
        *genome_guard = Some(create_genome_with_core_areas(
            "test-genome".to_string(),
            "test".to_string(),
        ));
    }
    let genome_service = genome_service_impl;
    let mut connectome_service_impl =
        ConnectomeServiceImpl::new(Arc::clone(&manager), current_genome.clone());
    connectome_service_impl.set_genome_load_signals(genome_load_counter, genome_load_timestamp);
    let connectome_service_impl: Arc<dyn ConnectomeService + Send + Sync> =
        Arc::new(connectome_service_impl);
    let genome_config = feagi_config::GenomeConfig::default();
    let change_ledger = Arc::new(
        ChangeLedger::new(
            ChangeLedgerConfig {
                session_capacity: genome_config.change_ledger_session_capacity,
                max_persisted_entries: genome_config.change_history_max_entries,
                max_persisted_bytes: genome_config.change_history_max_bytes,
                agent_id_max_length: genome_config.change_agent_id_max_length,
            },
            current_genome.clone(),
        )
        .expect("change ledger"),
    );
    let genome_service: Arc<dyn GenomeService + Send + Sync> =
        Arc::new(RecordingGenomeService::new(
            genome_service,
            Arc::clone(&connectome_service_impl),
            Arc::clone(&change_ledger),
        ));
    let connectome_service: Arc<dyn ConnectomeService + Send + Sync> = Arc::new(
        RecordingConnectomeService::new(connectome_service_impl, Arc::clone(&change_ledger)),
    );
    // For tests, use empty version info
    let version_info = feagi_services::types::VersionInfo::default();
    let system_service = Arc::new(SystemServiceImpl::new(
        Arc::clone(&manager),
        None, // No BurstLoopRunner for basic tests
        version_info,
    ));
    let analytics_service = Arc::new(AnalyticsServiceImpl::new(
        Arc::clone(&manager),
        None, // No BurstLoopRunner for basic tests
    ));
    let neuron_service = Arc::new(NeuronServiceImpl::new(Arc::clone(&manager)));

    // Create a mock RuntimeService that always returns NotImplemented
    // This is acceptable for tests that don't exercise runtime control
    struct MockRuntimeService;
    #[async_trait::async_trait]
    impl feagi_services::RuntimeService for MockRuntimeService {
        async fn start(&self) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn stop(&self) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn pause(&self) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn resume(&self) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn step(&self, _n: u32) -> feagi_services::ServiceResult<u64> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn get_status(&self) -> feagi_services::ServiceResult<feagi_services::RuntimeStatus> {
            Ok(feagi_services::RuntimeStatus {
                is_running: false,
                is_paused: false,
                frequency_hz: 1000.0,
                burst_count: 0,
                current_rate_hz: 0.0,
                last_burst_neuron_count: 0,
                avg_burst_time_ms: 0.0,
            })
        }
        async fn set_frequency(&self, frequency: f64) -> feagi_services::ServiceResult<()> {
            MOCK_RUNTIME_FREQUENCY_BITS.store(frequency.to_bits(), Ordering::SeqCst);
            Ok(())
        }
        async fn get_burst_count(&self) -> feagi_services::ServiceResult<u64> {
            Ok(0)
        }
        async fn reset_burst_count(&self) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn get_fcl_snapshot(&self) -> feagi_services::ServiceResult<Vec<(u64, f32)>> {
            Ok(vec![])
        }
        async fn get_fcl_snapshot_with_cortical_idx(
            &self,
        ) -> feagi_services::ServiceResult<Vec<(u64, u32, f32)>> {
            Ok(vec![])
        }
        async fn get_fire_queue_sample(
            &self,
        ) -> feagi_services::ServiceResult<
            std::collections::HashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>,
        > {
            Ok(std::collections::HashMap::new())
        }
        async fn get_fire_history(
            &self,
            areas: &[u32],
            bursts: usize,
        ) -> feagi_services::ServiceResult<feagi_services::types::FireHistory> {
            use feagi_services::types::{FireHistoryArea, FireHistoryFrame, FiredNeuron};
            Ok(feagi_services::types::FireHistory {
                current_burst: 42,
                areas: areas
                    .iter()
                    .map(|idx| FireHistoryArea {
                        cortical_idx: *idx,
                        window: bursts,
                        frames: vec![
                            FireHistoryFrame {
                                burst: 41,
                                neurons: vec![],
                            },
                            FireHistoryFrame {
                                burst: 42,
                                neurons: vec![
                                    FiredNeuron {
                                        neuron_id: 7,
                                        voxel: Some((1, 2, 3)),
                                        fire_kind: 0,
                                    },
                                    FiredNeuron {
                                        neuron_id: 50_000_001,
                                        voxel: None,
                                        fire_kind: 1,
                                    },
                                ],
                            },
                        ],
                    })
                    .collect(),
            })
        }
        async fn unsubscribe_fire_history(
            &self,
            areas: &[u32],
        ) -> feagi_services::ServiceResult<usize> {
            Ok(areas.len())
        }
        async fn get_fire_ledger_configs(
            &self,
        ) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
            Ok(vec![])
        }
        async fn configure_fire_ledger_window(
            &self,
            _cortical_id: u32,
            _window_size: usize,
        ) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn get_fcl_sampler_config(&self) -> feagi_services::ServiceResult<(f64, u32)> {
            Ok((0.0, 0))
        }
        async fn set_fcl_sampler_config(
            &self,
            _sample_rate: Option<f64>,
            _max_samples: Option<u32>,
        ) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn get_area_fcl_sample_rate(
            &self,
            _cortical_id: u32,
        ) -> feagi_services::ServiceResult<f64> {
            Ok(0.0)
        }
        async fn set_area_fcl_sample_rate(
            &self,
            _cortical_id: u32,
            _sample_rate: f64,
        ) -> feagi_services::ServiceResult<()> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }
        async fn inject_sensory_by_coordinates(
            &self,
            _cortical_area_name: &str,
            _coordinates: &[(u32, u32, u32, f32)],
            _mode: feagi_services::traits::runtime_service::ManualStimulationMode,
        ) -> feagi_services::ServiceResult<usize> {
            Err(feagi_services::ServiceError::NotImplemented(
                "MockRuntimeService".to_string(),
            ))
        }

        async fn register_motor_subscriptions(
            &self,
            _agent_id: &str,
            _cortical_ids: Vec<String>,
            _rate_hz: f64,
        ) -> feagi_services::ServiceResult<()> {
            Ok(())
        }

        async fn register_visualization_subscriptions(
            &self,
            _agent_id: &str,
            _rate_hz: f64,
        ) -> feagi_services::ServiceResult<()> {
            Ok(())
        }
        fn unregister_motor_subscriptions(&self, _agent_id: &str) {}
        fn unregister_visualization_subscriptions(&self, _agent_id: &str) {}
        async fn reset_cortical_area_states(
            &self,
            cortical_indices: &[u32],
        ) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
            Ok(cortical_indices.iter().map(|&i| (i, 0)).collect())
        }
        fn clear_all_motor_subscriptions(&self) {}
        fn clear_all_visualization_subscriptions(&self) {}
    }

    let runtime_service =
        Arc::new(MockRuntimeService) as Arc<dyn feagi_services::RuntimeService + Send + Sync>;

    // Create API state
    // Get FEAGI session timestamp (when this instance started)
    let feagi_session_timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let (genome_transition_lock, genome_transition_in_progress) =
        ApiState::init_genome_transition_controls();
    let filesystem_data_root = ApiState::filesystem_data_root_from_config(std::path::Path::new(""));
    ApiState {
        network_connection_info_provider: None,
        agent_service: None,
        analytics_service,
        connectome_service,
        genome_service,
        neuron_service,
        runtime_service,
        system_service,
        feagi_session_timestamp,
        filesystem_data_root,
        memory_stats_cache: None,
        amalgamation_state: ApiState::init_amalgamation_state(),
        genome_transition_lock,
        genome_transition_in_progress,
        genome_transition_holder: ApiState::init_genome_transition_holder(),
        last_failed_mutation: ApiState::init_last_failed_mutation(),
        change_ledger: Some(change_ledger),
        #[cfg(feature = "feagi-agent")]
        agent_handler: Some(ApiState::init_agent_registration_handler()),
    }
}

#[cfg(feature = "feagi-agent")]
#[derive(Default)]
struct RuntimeTransitionTracker {
    motor_subscriptions: Mutex<HashSet<String>>,
    visualization_subscriptions: Mutex<HashSet<String>>,
    /// Every `set_frequency` call, in order (registration must never add one).
    frequency_calls: Mutex<Vec<f64>>,
    /// Whether the burst engine is running (`start`/`stop` flip it; `get_status` reports it).
    running: std::sync::atomic::AtomicBool,
}

#[cfg(feature = "feagi-agent")]
struct TrackingRuntimeService {
    tracker: Arc<RuntimeTransitionTracker>,
}

#[cfg(feature = "feagi-agent")]
impl TrackingRuntimeService {
    fn new(tracker: Arc<RuntimeTransitionTracker>) -> Self {
        Self { tracker }
    }
}

#[cfg(feature = "feagi-agent")]
#[async_trait::async_trait]
impl feagi_services::RuntimeService for TrackingRuntimeService {
    async fn start(&self) -> feagi_services::ServiceResult<()> {
        self.tracker.running.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn stop(&self) -> feagi_services::ServiceResult<()> {
        self.tracker.running.store(false, Ordering::SeqCst);
        Ok(())
    }
    async fn pause(&self) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn resume(&self) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn step(&self, _n: u32) -> feagi_services::ServiceResult<u64> {
        Ok(0)
    }
    async fn get_status(&self) -> feagi_services::ServiceResult<feagi_services::RuntimeStatus> {
        // Last applied frequency, or the 40 Hz a user dialed in before registering.
        let frequency_hz = self
            .tracker
            .frequency_calls
            .lock()
            .unwrap()
            .last()
            .copied()
            .unwrap_or(40.0);
        Ok(feagi_services::RuntimeStatus {
            is_running: self.tracker.running.load(Ordering::SeqCst),
            is_paused: false,
            frequency_hz,
            burst_count: 0,
            current_rate_hz: 0.0,
            last_burst_neuron_count: 0,
            avg_burst_time_ms: 0.0,
        })
    }
    async fn set_frequency(&self, frequency: f64) -> feagi_services::ServiceResult<()> {
        self.tracker.frequency_calls.lock().unwrap().push(frequency);
        Ok(())
    }
    async fn get_burst_count(&self) -> feagi_services::ServiceResult<u64> {
        Ok(0)
    }
    async fn reset_burst_count(&self) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn get_fcl_snapshot(&self) -> feagi_services::ServiceResult<Vec<(u64, f32)>> {
        Ok(vec![])
    }
    async fn get_fcl_snapshot_with_cortical_idx(
        &self,
    ) -> feagi_services::ServiceResult<Vec<(u64, u32, f32)>> {
        Ok(vec![])
    }
    async fn get_fire_queue_sample(
        &self,
    ) -> feagi_services::ServiceResult<
        std::collections::HashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>,
    > {
        Ok(std::collections::HashMap::new())
    }
    async fn get_fire_ledger_configs(&self) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
        Ok(vec![])
    }
    async fn configure_fire_ledger_window(
        &self,
        _cortical_id: u32,
        _window_size: usize,
    ) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn get_fcl_sampler_config(&self) -> feagi_services::ServiceResult<(f64, u32)> {
        Ok((0.0, 0))
    }
    async fn set_fcl_sampler_config(
        &self,
        _sample_rate: Option<f64>,
        _max_samples: Option<u32>,
    ) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn get_area_fcl_sample_rate(
        &self,
        _cortical_id: u32,
    ) -> feagi_services::ServiceResult<f64> {
        Ok(0.0)
    }
    async fn set_area_fcl_sample_rate(
        &self,
        _cortical_id: u32,
        _sample_rate: f64,
    ) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn inject_sensory_by_coordinates(
        &self,
        _cortical_area_name: &str,
        _coordinates: &[(u32, u32, u32, f32)],
        _mode: feagi_services::traits::runtime_service::ManualStimulationMode,
    ) -> feagi_services::ServiceResult<usize> {
        Ok(0)
    }
    async fn register_motor_subscriptions(
        &self,
        agent_id: &str,
        _cortical_ids: Vec<String>,
        _rate_hz: f64,
    ) -> feagi_services::ServiceResult<()> {
        self.tracker
            .motor_subscriptions
            .lock()
            .unwrap()
            .insert(agent_id.to_string());
        Ok(())
    }
    async fn register_visualization_subscriptions(
        &self,
        agent_id: &str,
        _rate_hz: f64,
    ) -> feagi_services::ServiceResult<()> {
        self.tracker
            .visualization_subscriptions
            .lock()
            .unwrap()
            .insert(agent_id.to_string());
        Ok(())
    }
    fn unregister_motor_subscriptions(&self, agent_id: &str) {
        self.tracker
            .motor_subscriptions
            .lock()
            .unwrap()
            .remove(agent_id);
    }
    fn unregister_visualization_subscriptions(&self, agent_id: &str) {
        self.tracker
            .visualization_subscriptions
            .lock()
            .unwrap()
            .remove(agent_id);
    }
    async fn reset_cortical_area_states(
        &self,
        cortical_indices: &[u32],
    ) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
        Ok(cortical_indices.iter().map(|&i| (i, 0)).collect())
    }
    fn clear_all_motor_subscriptions(&self) {
        self.tracker.motor_subscriptions.lock().unwrap().clear();
    }
    fn clear_all_visualization_subscriptions(&self) {
        self.tracker
            .visualization_subscriptions
            .lock()
            .unwrap()
            .clear();
    }
}

#[cfg(feature = "feagi-agent")]
fn wait_for_registered_agent(
    handler: &Arc<Mutex<FeagiAgentHandler>>,
    client: &mut CommandControlAgent,
    timeout: Duration,
) -> (
    String,
    feagi_io::traits_and_enums::shared::TransportProtocolEndpoint,
) {
    let deadline = Instant::now() + timeout;
    loop {
        {
            let mut guard = handler.lock().unwrap();
            guard
                .poll_command_and_control()
                .expect("command/control polling failed");
        }
        client
            .poll_for_messages()
            .expect("client poll_for_messages failed");
        if let AgentRegistrationStatus::Registered(session_id, endpoints) =
            client.registration_status()
        {
            let sensory_endpoint = endpoints
                .get(&AgentCapabilities::SendSensorData)
                .cloned()
                .expect("registration response missing sensory endpoint");
            return (session_id.to_base64(), sensory_endpoint);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for agent registration"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(feature = "feagi-agent")]
fn wait_for_sensory_data(handler: &Arc<Mutex<FeagiAgentHandler>>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        {
            let mut guard = handler.lock().unwrap();
            match guard.poll_agent_sensors() {
                Ok(Some(_)) => return true,
                Ok(None) => {}
                Err(_) => return false,
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(feature = "feagi-agent")]
fn reserve_free_port() -> u16 {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .expect("failed to bind ephemeral port");
    listener
        .local_addr()
        .expect("failed to read local addr")
        .port()
}

#[cfg(feature = "feagi-agent")]
/// Helper to create a test server with initialized components
async fn create_test_server() -> axum::Router {
    let state = build_test_state();
    create_http_server(state)
}

#[cfg(feature = "feagi-agent")]
static CONFIG_ENV_LOCK: Mutex<()> = Mutex::new(());

/// Serializes tests that load a genome (successfully or not): every load writes the
/// process-wide `StateManager` genome state that `health_check` reports.
static GENOME_STATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Attach an NPU to the process-wide ConnectomeManager, which `load_genome` develops
/// into. Test states use isolated managers, so the singleton has none by default.
fn ensure_singleton_connectome_has_npu() {
    let singleton = ConnectomeManager::instance();
    let mut singleton = singleton.write();
    if singleton.get_npu().is_none() {
        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000_000, 10_000_000, 10)
            .expect("singleton npu");
        singleton.set_npu(Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "api-contract-test-singleton-npu",
        )));
    }
}

#[tokio::test]
async fn test_health_check_reports_genome_loaded_after_service_load() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    ensure_singleton_connectome_has_npu();
    let state = build_test_state();

    // Before any load in this test the state is whatever the process holds; load a
    // genome through the service layer (no HTTP upload wrapper involved) and the
    // health check must report it.
    let genome = create_genome_with_core_areas(
        "health-genome-state".to_string(),
        "health-genome-state".to_string(),
    );
    let json_str = feagi_evolutionary::save_genome_to_json(&genome).expect("genome json");
    state
        .genome_service
        .load_genome(feagi_services::LoadGenomeParams { json_str })
        .await
        .expect("load genome through service");

    let (status, body) = request_json(
        create_http_server(state),
        "GET",
        "/v1/system/health_check",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["genome_state"], "loaded", "{body}");
    assert_eq!(body["genome_loading"], false, "{body}");
    assert_eq!(body["genome_validity"], true, "{body}");
}

#[tokio::test]
async fn test_genome_name_properties_and_save_with_no_genome_stored() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    // The test state preloads a genome; resetting the connectome clears the stored one.
    let state = build_test_state();
    state
        .genome_service
        .reset_connectome()
        .await
        .expect("reset connectome");

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/name",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_null(), "{body}");

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/properties",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["genome_loaded"], false, "{body}");
    assert_eq!(body["genome_title"], "", "{body}");
    assert_eq!(body["genome_id"], "", "{body}");
    assert!(body["simulation_timestep"].is_null(), "{body}");
    assert_eq!(body["cortical_area_count"], 0, "{body}");

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/genome/save",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // The stored-genome case (real title, loaded true) is covered by the service test
    // `genome_info_reports_loaded_and_real_title`; the preloaded test state shows it here.
    let state = build_test_state();
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/name",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!("test"), "{body}");
    let (_, body) = request_json(
        create_http_server(state),
        "GET",
        "/v1/genome/properties",
        None,
    )
    .await;
    assert_eq!(body["genome_loaded"], true, "{body}");
    assert_eq!(body["genome_id"], "test-genome", "{body}");
    assert!(
        body["simulation_timestep"].as_f64().unwrap() > 0.0,
        "{body}"
    );
}

#[cfg(feature = "feagi-agent")]
struct ConfigEnvGuard {
    previous: Option<std::ffi::OsString>,
    path: std::path::PathBuf,
    /// Held for the whole test so no other config-mutating test overlaps.
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(feature = "feagi-agent")]
impl Drop for ConfigEnvGuard {
    fn drop(&mut self) {
        if let Some(value) = self.previous.take() {
            std::env::set_var("FEAGI_CONFIG_PATH", value);
        } else {
            std::env::remove_var("FEAGI_CONFIG_PATH");
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(feature = "feagi-agent")]
fn set_temp_config(auto_create: bool) -> ConfigEnvGuard {
    ensure_base_config_env();
    let lock = CONFIG_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("Time went backwards")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("feagi-config-{nanos}--temp.toml"));
    let base_path = repo_config_path();
    let base_contents =
        std::fs::read_to_string(&base_path).expect("Failed to read base FEAGI config");
    let mut contents = String::new();
    let mut in_agent = false;
    let mut injected = false;

    for line in base_contents.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("[agent]") {
            in_agent = true;
            contents.push_str(line);
            contents.push('\n');
            continue;
        }
        if in_agent && trimmed.starts_with('[') {
            if !injected {
                contents.push_str(&format!(
                    "auto_create_missing_cortical_areas = {}\n",
                    auto_create
                ));
                injected = true;
            }
            in_agent = false;
        }
        if in_agent && trimmed.starts_with("auto_create_missing_cortical_areas") {
            contents.push_str(&format!(
                "auto_create_missing_cortical_areas = {}\n",
                auto_create
            ));
            injected = true;
            continue;
        }
        contents.push_str(line);
        contents.push('\n');
    }

    if in_agent && !injected {
        contents.push_str(&format!(
            "auto_create_missing_cortical_areas = {}\n",
            auto_create
        ));
    }

    std::fs::write(&path, contents).expect("Failed to write temp config");

    let previous = std::env::var_os("FEAGI_CONFIG_PATH");
    std::env::set_var("FEAGI_CONFIG_PATH", &path);

    ConfigEnvGuard {
        previous,
        path,
        _lock: lock,
    }
}

#[cfg(feature = "feagi-agent")]
fn sample_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "Vision": [
                [
                    {
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {}
                ]
            ]
        },
        "output_units_and_decoder_properties": {
            "RotaryMotor": [
                [
                    {
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {}
                ]
            ]
        },
        "feedbacks": {}
    })
}

/// Multi-limb device_registrations: 4 limbs (groups 0-3), 3 PositionalServo channels per limb.
#[cfg(feature = "feagi-agent")]
fn sample_multi_limb_device_registrations() -> Value {
    json!({
        "output_units_and_decoder_properties": {
            "PositionalServo": [
                [
                    {
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}, {"id": 1}, {"id": 2}]
                    },
                    {}
                ],
                [
                    {
                        "cortical_unit_index": 1,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}, {"id": 1}, {"id": 2}]
                    },
                    {}
                ],
                [
                    {
                        "cortical_unit_index": 2,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}, {"id": 1}, {"id": 2}]
                    },
                    {}
                ],
                [
                    {
                        "cortical_unit_index": 3,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}, {"id": 1}, {"id": 2}]
                    },
                    {}
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_named_motor_device_registrations() -> Value {
    json!({
        "output_units_and_decoder_properties": {
            "PositionalServo": [
                [
                    {
                        "friendly_name": "front_left_leg",
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [
                            {
                                "friendly_name": "front_left_hip",
                                "device_properties": {
                                    "bundle_id": "front_left_leg",
                                    "bundle_type": "leg"
                                }
                            },
                            {
                                "friendly_name": "front_left_knee",
                                "device_properties": {
                                    "bundle_id": "front_left_leg",
                                    "bundle_type": "leg"
                                }
                            }
                        ]
                    },
                    {}
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_motor_device_registrations_with_io_flags() -> Value {
    json!({
        "output_units_and_decoder_properties": {
            "RotaryMotor": [
                [
                    {
                        "friendly_name": "arm_motor",
                        "cortical_unit_index": 0,
                        "device_grouping": [{"id": 0}, {"id": 1}],
                        "io_configuration_flags": {
                            "frame_change_handling": "Absolute",
                            "percentage_neuron_positioning": "Linear"
                        }
                    },
                    {}
                ]
            ]
        },
        "feedbacks": {}
    })
}

/// Grouped Servo encoder (3 joints) with the io flags a MuJoCo controller sends.
#[cfg(feature = "feagi-agent")]
fn sample_servo_sensory_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "Servo": [
                [
                    {
                        "friendly_name": "arm_joints",
                        "cortical_unit_index": 0,
                        "device_grouping": [{"id": 0}, {"id": 1}, {"id": 2}],
                        "io_configuration_flags": {
                            "frame_change_handling": "Absolute",
                            "percentage_neuron_positioning": "Linear"
                        }
                    },
                    {}
                ]
            ]
        },
        "output_units_and_decoder_properties": {},
        "feedbacks": {}
    })
}

/// Pre-creates the Servo IPU twice as wide as its registration declares (a user
/// widened it by hand) and returns `(cortical_id, declared_dimensions, widened_dimensions)`.
#[cfg(feature = "feagi-agent")]
async fn precreate_hand_widened_servo_area(
    state: &ApiState,
    registrations: &Value,
) -> (String, (usize, usize, usize), (usize, usize, usize)) {
    use feagi_api::common::agent_registration::diff_device_registrations;

    let declared = diff_device_registrations(state, registrations).await;
    assert_eq!(declared.len(), 1, "Servo registration resolves to one IPU");
    let area = &declared[0];
    assert!(
        area.live_dimensions.is_none(),
        "area must not exist before the test pre-creates it"
    );
    let [dx, dy, dz] = area.declared_dimensions;
    let widened = (dx * 2, dy, dz);
    let per_device = (widened.0 / area.declared_device_count, dy, dz);
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: area.cortical_id.clone(),
            name: "hand_widened_servo".to_string(),
            dimensions: widened,
            position: (-50, 20, 0),
            area_type: "sensory".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(HashMap::from([
                ("dev_count".to_string(), json!(area.declared_device_count)),
                (
                    "cortical_dimensions_per_device".to_string(),
                    json!([per_device.0, per_device.1, per_device.2]),
                ),
            ])),
        }])
        .await
        .expect("failed pre-creating widened servo area");
    (area.cortical_id.clone(), (dx, dy, dz), widened)
}

#[cfg(feature = "feagi-agent")]
fn registration_request_with(agent_id: &AgentID, registrations: Value) -> AgentRegistrationRequest {
    let mut capabilities: HashMap<String, Value> = HashMap::new();
    capabilities.insert("device_registrations".to_string(), registrations);
    AgentRegistrationRequest {
        agent_type: "embodiment".to_string(),
        agent_id: agent_id.to_base64(),
        agent_data_port: 0,
        agent_version: "0.0.0-test".to_string(),
        controller_version: "0.0.0-test".to_string(),
        capabilities,
        agent_ip: None,
        metadata: None,
        auth_token: Some(AuthToken::new([1u8; 32]).to_base64()),
        chosen_transport: None,
    }
}

#[cfg(feature = "feagi-agent")]
fn sample_multi_segmented_vision_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "SegmentedVision": [
                [
                    {
                        "friendly_name": "front_camera_segmented",
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {
                        "segment_xy_resolutions": {
                            "lower_left": {"width": 32, "height": 32},
                            "lower_middle": {"width": 32, "height": 32},
                            "lower_right": {"width": 32, "height": 32},
                            "middle_left": {"width": 32, "height": 32},
                            "center": {"width": 128, "height": 128},
                            "middle_right": {"width": 32, "height": 32},
                            "upper_left": {"width": 32, "height": 32},
                            "upper_middle": {"width": 32, "height": 32},
                            "upper_right": {"width": 32, "height": 32}
                        },
                        "center_color_channel": "RGB",
                        "peripheral_color_channels": "GrayScale"
                    }
                ],
                [
                    {
                        "friendly_name": "rear_camera_segmented",
                        "cortical_unit_index": 1,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {
                        "segment_xy_resolutions": {
                            "lower_left": {"width": 32, "height": 32},
                            "lower_middle": {"width": 32, "height": 32},
                            "lower_right": {"width": 32, "height": 32},
                            "middle_left": {"width": 32, "height": 32},
                            "center": {"width": 128, "height": 128},
                            "middle_right": {"width": 32, "height": 32},
                            "upper_left": {"width": 32, "height": 32},
                            "upper_middle": {"width": 32, "height": 32},
                            "upper_right": {"width": 32, "height": 32}
                        },
                        "center_color_channel": "RGB",
                        "peripheral_color_channels": "GrayScale"
                    }
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_depth_map_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "DepthMap": [
                [
                    {
                        "friendly_name": "front_depth_camera",
                        "cortical_unit_index": 0,
                        "device_grouping": [{"id": 0}],
                        "io_configuration_flags": {
                            "frame_change_handling": "Absolute"
                        }
                    },
                    {
                        "dimension_x": 64,
                        "dimension_y": 64,
                        "dimension_z": 1
                    }
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_segmented_vision_group1_only_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "SegmentedVision": [
                [
                    {
                        "friendly_name": "rear_camera_segmented",
                        "cortical_unit_index": 1,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {
                        "segment_xy_resolutions": {
                            "lower_left": {"width": 32, "height": 32},
                            "lower_middle": {"width": 32, "height": 32},
                            "lower_right": {"width": 32, "height": 32},
                            "middle_left": {"width": 32, "height": 32},
                            "center": {"width": 128, "height": 128},
                            "middle_right": {"width": 32, "height": 32},
                            "upper_left": {"width": 32, "height": 32},
                            "upper_middle": {"width": 32, "height": 32},
                            "upper_right": {"width": 32, "height": 32}
                        },
                        "center_color_channel": "RGB",
                        "peripheral_color_channels": "GrayScale"
                    }
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_named_sensory_only_device_registrations() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "Vision": [
                [
                    {
                        "friendly_name": "head_camera",
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [
                            {
                                "friendly_name": "rgb_camera",
                                "device_properties": {
                                    "bundle_id": "head_camera",
                                    "bundle_type": "camera_rig"
                                }
                            }
                        ]
                    },
                    {}
                ]
            ]
        },
        "feedbacks": {}
    })
}

#[cfg(feature = "feagi-agent")]
fn sample_sensory_device_registrations_with_large_vision_encoder() -> Value {
    json!({
        "input_units_and_encoder_properties": {
            "Vision": [
                [
                    {
                        "friendly_name": "head_camera",
                        "cortical_unit_index": 0,
                        "frame_change_handling": "Absolute",
                        "device_grouping": [{"id": 0}]
                    },
                    {
                        "CartesianPlane": {
                            "image_resolution": {
                                "width": 128,
                                "height": 96
                            },
                            "color_space": "Gamma",
                            "color_channel_layout": "RGBA"
                        }
                    }
                ]
            ]
        },
        "feedbacks": {}
    })
}

/// Helper to make a request and get response as JSON
async fn request_json(
    app: axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request_builder = Request::builder()
        .uri(path)
        .method(method)
        .header("content-type", "application/json");

    let request = if let Some(body_json) = body {
        request_builder
            .body(Body::from(serde_json::to_vec(&body_json).unwrap()))
            .unwrap()
    } else {
        request_builder.body(Body::empty()).unwrap()
    };

    let response = app.oneshot(request).await.unwrap();
    let status = response.status();

    let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();

    let json: Value = if body_bytes.is_empty() {
        json!(null)
    } else {
        serde_json::from_slice(&body_bytes).unwrap_or(json!(null))
    };

    (status, json)
}

// ============================================================================
// HEALTH & SYSTEM TESTS
// ============================================================================

#[tokio::test]
async fn test_health_endpoint() {
    let app = create_test_server().await;

    let (status, response) = request_json(app, "GET", "/v1/system/health_check", None).await;

    assert_eq!(status, StatusCode::OK);
    assert!(response["status"].is_string() || !response.is_null());
}

#[tokio::test]
async fn test_manual_stimulation_rejects_invalid_potential() {
    // JSON cannot carry NaN or infinity; those are covered by the resolver unit test.
    for bad in [0.0, -1.0] {
        let app = create_test_server().await;
        let (status, body) = request_json(
            app,
            "POST",
            "/v1/agent/manual_stimulation",
            Some(json!({ "stimulation_payload": {}, "potential": bad })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "potential {bad}: {body}");
        assert!(body.to_string().contains("potential"), "{body}");
    }
}

#[tokio::test]
async fn test_stimulus_schedule_rejects_invalid_potential() {
    for bad in [0.0, -1.0] {
        let app = create_test_server().await;
        let (status, body) = request_json(
            app,
            "POST",
            "/v1/simulation/stimulus_schedule",
            Some(json!({ "entries": [
                { "burst_offset": 0, "stimulation": {}, "potential": bad }
            ] })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "potential {bad}: {body}");
        assert!(body.to_string().contains("potential"), "{body}");
    }
}

// ---------------------------------------------------------------------------
// Burst-indexed stimulus schedules: bounded repeats, labels, renew, caps, echo
// ---------------------------------------------------------------------------

struct ScheduleNoViz;
impl feagi_npu_burst_engine::VisualizationPublisher for ScheduleNoViz {
    fn publish_raw_fire_queue_for_agent(
        &self,
        _agent_id: &str,
        _fire_data: feagi_npu_burst_engine::RawFireQueueSnapshot,
    ) -> Result<(), String> {
        Ok(())
    }
}

struct ScheduleNoMotor;
impl feagi_npu_burst_engine::MotorPublisher for ScheduleNoMotor {
    fn publish_motor(&self, _agent_id: &str, _data: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// Router backed by the real `RuntimeServiceImpl` and a real (not started) burst runner, plus
/// the base64 id of a custom area that exists in the connectome. The burst counter stays 0, so
/// offset 0 resolves to absolute burst 1.
async fn schedule_test_app() -> (axum::Router, String) {
    let mut state = build_test_state();
    let cortical_id = CorticalID::try_from_bytes(b"cstm0sch").unwrap();
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.as_base_64(),
            name: "schedule_target".to_string(),
            dimensions: (4, 4, 1),
            position: (0, 0, 0),
            area_type: "custom".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("create schedule target area");
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap()),
        "api-schedule-test-npu",
    ));
    let runner = Arc::new(RwLock::new(feagi_npu_burst_engine::BurstLoopRunner::new::<
        ScheduleNoViz,
        ScheduleNoMotor,
    >(npu, None, None, 100.0)));
    state.runtime_service = Arc::new(RuntimeServiceImpl::new(runner))
        as Arc<dyn feagi_services::RuntimeService + Send + Sync>;
    (create_http_server(state), cortical_id.as_base_64())
}

fn schedule_body(area: &str, extra: Value) -> Value {
    let mut body = json!({
        "entries": [ { "burst_offset": 0, "stimulation": { area: [[0, 0, 0]] }, "potential": 5.0 } ]
    });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

async fn post_schedule(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    request_json(
        app.clone(),
        "POST",
        "/v1/simulation/stimulus_schedule",
        Some(body),
    )
    .await
}

#[tokio::test]
async fn test_stimulus_schedule_bounded_repeat_is_echoed_by_post_and_list() {
    let (app, area) = schedule_test_app().await;
    let body = schedule_body(
        &area,
        json!({ "repeat": { "period_bursts": 1 }, "repeat_bursts": 5, "label": "  hold-a " }),
    );
    let (status, resp) = post_schedule(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    // Window of 5 bursts from burst 1 ends (inclusive) at burst 5.
    assert_eq!(resp["start_burst"], 1);
    assert_eq!(resp["repeat_until_burst"], 5, "{resp}");
    assert_eq!(resp["end_burst"], 5);
    assert_eq!(resp["label"], "hold-a");
    assert_eq!(resp["applied_potential"], 5.0);

    let (status, resp) = post_schedule(
        &app,
        schedule_body(
            &area,
            json!({ "repeat": { "period_bursts": 2 }, "repeat_until_burst": 9 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["repeat_until_burst"], 9);
    assert_eq!(resp["end_burst"], 9);
    assert!(resp["label"].is_null() && resp.as_object().unwrap().contains_key("label"));

    // Unbounded repeat: keys present and null.
    let (status, resp) = post_schedule(
        &app,
        schedule_body(&area, json!({ "repeat": { "period_bursts": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert!(resp.as_object().unwrap().contains_key("repeat_until_burst"));
    assert!(resp["repeat_until_burst"].is_null() && resp["end_burst"].is_null());

    let (status, list) = request_json(app, "GET", "/v1/simulation/stimulus_schedule", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let schedules = list["schedules"].as_array().unwrap();
    assert_eq!(schedules.len(), 3);
    assert_eq!(schedules[0]["repeat_until_burst"], 5);
    assert_eq!(schedules[0]["end_burst"], 5);
    assert_eq!(schedules[0]["label"], "hold-a");
    assert_eq!(schedules[1]["repeat_until_burst"], 9);
    assert!(schedules[1]["label"].is_null());
    assert!(schedules[2]["repeat_until_burst"].is_null());
    assert!(schedules[2]
        .as_object()
        .unwrap()
        .contains_key("repeat_until_burst"));
}

#[tokio::test]
async fn test_stimulus_schedule_delayed_hold_uses_offset_with_period_one() {
    let (app, area) = schedule_test_app().await;
    // Offset D with period 1 was a 400 under the old "period > largest offset" rule.
    let delay = 7;
    let body = json!({
        "entries": [ { "burst_offset": delay, "stimulation": { area.clone(): [[0, 0, 0]] } } ],
        "repeat": { "period_bursts": 1 },
        "repeat_bursts": 4,
    });
    let (status, resp) = post_schedule(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    // Burst counter is 0: the next burst is 1, so the hold starts at 1 + D.
    assert_eq!(resp["start_burst"], 1 + delay, "{resp}");
    assert_eq!(resp["repeat_until_burst"], 1 + delay + 3);
    assert_eq!(resp["end_burst"], 1 + delay + 3);
    let (_, list) =
        request_json(app.clone(), "GET", "/v1/simulation/stimulus_schedule", None).await;
    assert_eq!(list["schedules"][0]["start_burst"], 1 + delay);
    assert_eq!(list["schedules"][0]["next_burst"], 1 + delay);

    // The period still has to exceed the span (last - first offset), and the error names it.
    let two = json!({
        "entries": [
            { "burst_offset": 5, "stimulation": { area.clone(): [[0, 0, 0]] } },
            { "burst_offset": 7, "stimulation": { area.clone(): [[0, 0, 0]] } },
        ],
        "repeat": { "period_bursts": 2 },
    });
    let (status, resp) = post_schedule(&app, two.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert!(resp.to_string().contains("span"), "{resp}");
    assert!(resp.to_string().contains("2 = 7 - 5"), "{resp}");
    let mut ok = two;
    ok["repeat"] = json!({ "period_bursts": 3 });
    let (status, resp) = post_schedule(&app, ok).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["start_burst"], 6);
}

#[tokio::test]
async fn test_stimulus_schedule_rejects_invalid_repeat_end_and_label() {
    let (app, area) = schedule_test_app().await;
    let repeat = json!({ "period_bursts": 1 });
    let cases = [
        (
            "both ends",
            json!({ "repeat": repeat, "repeat_until_burst": 9, "repeat_bursts": 3 }),
            "mutually exclusive",
        ),
        (
            "until without repeat",
            json!({ "repeat_until_burst": 9 }),
            "require 'repeat'",
        ),
        (
            "bursts without repeat",
            json!({ "repeat_bursts": 3 }),
            "require 'repeat'",
        ),
        (
            "zero bursts",
            json!({ "repeat": repeat, "repeat_bursts": 0 }),
            "at least 1",
        ),
        (
            "end before first entry",
            json!({ "repeat": repeat, "repeat_until_burst": 0 }),
            "first entry",
        ),
        ("empty label", json!({ "label": "   " }), "label"),
        ("long label", json!({ "label": "x".repeat(65) }), "label"),
    ];
    for (name, extra, needle) in cases {
        let (status, resp) = post_schedule(&app, schedule_body(&area, extra)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {resp}");
        assert!(resp.to_string().contains(needle), "{name}: {resp}");
    }
    let (_, list) = request_json(app, "GET", "/v1/simulation/stimulus_schedule", None).await;
    assert!(list["schedules"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn test_stimulus_schedule_caps_come_from_config_and_reject_with_a_clear_error() {
    ensure_base_config_env();
    let config = feagi_config::load_config(None, None).expect("load config");
    let max_schedules = config.burst_engine.stimulus_schedule_max_schedules;
    let max_voxels = config
        .burst_engine
        .stimulus_schedule_max_voxels_per_schedule;
    let (app, area) = schedule_test_app().await;

    // One voxel over the per-schedule cap.
    let coords: Vec<Value> = (0..=max_voxels).map(|i| json!([i as u32, 0, 0])).collect();
    let (status, resp) = post_schedule(
        &app,
        json!({ "entries": [ { "burst_offset": 0, "stimulation": { area.clone(): coords } } ] }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{}",
        resp.to_string().len()
    );
    assert!(
        resp.to_string()
            .contains("stimulus_schedule_max_voxels_per_schedule"),
        "{resp}"
    );
    // Exactly at the cap is accepted.
    let coords: Vec<Value> = (0..max_voxels).map(|i| json!([i as u32, 0, 0])).collect();
    let (status, resp) = post_schedule(
        &app,
        json!({ "entries": [ { "burst_offset": 0, "stimulation": { area.clone(): coords } } ] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", resp.to_string().len());
    let (status, _) = request_json(
        app.clone(),
        "DELETE",
        &format!(
            "/v1/simulation/stimulus_schedule/{}",
            resp["schedule_id"].as_u64().unwrap()
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Schedule-count cap.
    for i in 0..max_schedules {
        let (status, resp) = post_schedule(&app, schedule_body(&area, json!({}))).await;
        assert_eq!(status, StatusCode::OK, "schedule {i}: {resp}");
    }
    let (status, resp) = post_schedule(&app, schedule_body(&area, json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert!(
        resp.to_string().contains("stimulus_schedule_max_schedules"),
        "{resp}"
    );
}

#[tokio::test]
async fn test_stimulus_schedule_delete_by_label() {
    let (app, area) = schedule_test_app().await;
    let mut ids = Vec::new();
    for label in ["a", "b", "a"] {
        let (status, resp) = post_schedule(
            &app,
            schedule_body(
                &area,
                json!({ "repeat": { "period_bursts": 1 }, "label": label }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        ids.push(resp["schedule_id"].as_u64().unwrap());
    }
    let (status, resp) = request_json(
        app.clone(),
        "DELETE",
        "/v1/simulation/stimulus_schedule?label=a",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["label"], "a");
    assert_eq!(resp["cancelled"], json!([ids[0], ids[2]]));

    // Nothing left under the label: 200 with an empty list.
    let (status, resp) = request_json(
        app.clone(),
        "DELETE",
        "/v1/simulation/stimulus_schedule?label=a",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["cancelled"], json!([]));

    let (_, list) =
        request_json(app.clone(), "GET", "/v1/simulation/stimulus_schedule", None).await;
    let left: Vec<u64> = list["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["schedule_id"].as_u64().unwrap())
        .collect();
    assert_eq!(left, vec![ids[1]]);

    for path in [
        "/v1/simulation/stimulus_schedule?label=",
        "/v1/simulation/stimulus_schedule?label=%20%20",
        "/v1/simulation/stimulus_schedule",
    ] {
        let (status, resp) = request_json(app.clone(), "DELETE", path, None).await;
        assert!(status.is_client_error(), "{path}: {status} {resp}");
    }
    // The id route still cancels by id.
    let (status, _) = request_json(
        app,
        "DELETE",
        &format!("/v1/simulation/stimulus_schedule/{}", ids[1]),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn test_stimulus_schedule_renew_by_id_and_by_label() {
    let (app, area) = schedule_test_app().await;
    let add = |extra: Value| {
        let app = app.clone();
        let area = area.clone();
        async move {
            let (status, resp) = post_schedule(&app, schedule_body(&area, extra)).await;
            assert_eq!(status, StatusCode::OK, "{resp}");
            resp["schedule_id"].as_u64().unwrap()
        }
    };
    let bounded = add(json!({
        "repeat": { "period_bursts": 1 }, "repeat_bursts": 3, "label": "grp"
    }))
    .await;
    let unbounded = add(json!({ "repeat": { "period_bursts": 1 }, "label": "grp" })).await;
    let one_shot = add(json!({ "label": "grp" })).await;

    // By id: burst counter is 0, so the end moves to 0 + 40.
    let (status, resp) = request_json(
        app.clone(),
        "POST",
        &format!("/v1/simulation/stimulus_schedule/{bounded}/renew"),
        Some(json!({ "bursts": 40 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(
        resp["results"],
        json!([{ "schedule_id": bounded, "renewed": true, "repeat_until_burst": 40 }])
    );
    let (_, list) =
        request_json(app.clone(), "GET", "/v1/simulation/stimulus_schedule", None).await;
    assert_eq!(list["schedules"][0]["repeat_until_burst"], 40);
    assert_eq!(list["schedules"][0]["end_burst"], 40);

    // An unbounded schedule is an error entry, not a failed call.
    let (status, resp) = request_json(
        app.clone(),
        "POST",
        &format!("/v1/simulation/stimulus_schedule/{unbounded}/renew"),
        Some(json!({ "bursts": 40 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["results"][0]["renewed"], false);
    assert!(resp["results"][0]["error"]
        .as_str()
        .unwrap()
        .contains("repeat end"));

    // By label: one result per schedule, in id order.
    let (status, resp) = request_json(
        app.clone(),
        "POST",
        "/v1/simulation/stimulus_schedule/renew",
        Some(json!({ "label": " grp ", "bursts": 7 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let results = resp["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["schedule_id"], bounded);
    assert_eq!(results[0]["renewed"], true);
    assert_eq!(results[0]["repeat_until_burst"], 7);
    assert_eq!(results[1]["schedule_id"], unbounded);
    assert_eq!(results[1]["renewed"], false);
    assert_eq!(results[2]["schedule_id"], one_shot);
    assert_eq!(results[2]["renewed"], false);

    // Unmatched id or label: 404. Zero bursts: 400.
    let (status, _) = request_json(
        app.clone(),
        "POST",
        "/v1/simulation/stimulus_schedule/9999/renew",
        Some(json!({ "bursts": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request_json(
        app.clone(),
        "POST",
        "/v1/simulation/stimulus_schedule/renew",
        Some(json!({ "label": "nope", "bursts": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request_json(
        app.clone(),
        "POST",
        &format!("/v1/simulation/stimulus_schedule/{bounded}/renew"),
        Some(json!({ "bursts": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = request_json(
        app,
        "POST",
        "/v1/simulation/stimulus_schedule/renew",
        Some(json!({ "label": "", "bursts": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[test]
fn test_stimulus_schedule_routes_are_in_the_openapi_document() {
    let doc = serde_json::to_value(<feagi_api::openapi::ApiDoc as utoipa::OpenApi>::openapi())
        .expect("openapi json");
    let paths = &doc["paths"];
    let schedule = &paths["/v1/simulation/stimulus_schedule"];
    for method in ["get", "post", "delete"] {
        assert!(schedule[method].is_object(), "{method} missing: {schedule}");
    }
    assert!(paths["/v1/simulation/stimulus_schedule/{schedule_id}"]["delete"].is_object());
    assert!(paths["/v1/simulation/stimulus_schedule/{schedule_id}/renew"]["post"].is_object());
    assert!(paths["/v1/simulation/stimulus_schedule/renew"]["post"].is_object());
    let props = &doc["components"]["schemas"]["StimulusScheduleRequest"]["properties"];
    for key in ["repeat_until_burst", "repeat_bursts", "label"] {
        assert!(props[key].is_object(), "request field {key} missing");
    }
    let echo = &doc["components"]["schemas"]["StimulusScheduleResponse"]["properties"];
    for key in [
        "repeat_until_burst",
        "label",
        "end_burst",
        "applied_potential",
        "applied_potentials",
    ] {
        assert!(echo[key].is_object(), "response field {key} missing");
    }
    assert_eq!(echo["applied_potentials"]["type"], "array");
}

#[tokio::test]
async fn test_stimulus_schedule_echoes_every_entry_potential() {
    let (app, area) = schedule_test_app().await;
    let body = json!({
        "entries": [
            { "burst_offset": 0, "stimulation": { area.clone(): [[0, 0, 0]] }, "potential": 5.0 },
            { "burst_offset": 1, "stimulation": { area.clone(): [[1, 0, 0]] }, "potential": 7.5 },
            { "burst_offset": 2, "stimulation": { area: [[2, 0, 0]] } }
        ]
    });
    let (status, resp) = post_schedule(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["applied_potential"], 5.0);
    assert_eq!(
        resp["applied_potentials"],
        json!([
            5.0,
            7.5,
            feagi_services::traits::agent_service::DEFAULT_STIMULATION_POTENTIAL
        ])
    );
}

#[tokio::test]
async fn test_modulator_by_id_routes_resolve() {
    // axum 0.7 path parameters are `:name`; a `{name}` segment is matched literally, so these
    // routes used to 404 with an empty body for every real id.
    for path in [
        "/v1/modulator/modulator/no_such_modulator",
        "/v1/modulator/usage/no_such_modulator",
    ] {
        let app = create_test_server().await;
        let (status, body) = request_json(app, "GET", path, None).await;
        assert!(
            !body.is_null(),
            "{path}: expected an API response body, got an empty router miss ({status})"
        );
    }
}

#[tokio::test]
async fn test_reset_weights_routes_return_404_for_unknown_areas() {
    let app = create_test_server().await;
    let (status, body) = request_json(
        app,
        "PUT",
        "/v1/cortical_mapping/reset_weights",
        Some(serde_json::json!({
            "src_cortical_area": "no_such_src",
            "dst_cortical_area": "no_such_dst"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let app = create_test_server().await;
    let (status, body) = request_json(
        app,
        "PUT",
        "/v1/cortical_area/reset_weights",
        Some(serde_json::json!({ "area_list": ["no_such_area"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn test_cortical_area_read_waits_for_genome_transition() {
    let state = build_test_state();
    let transition_lock = Arc::clone(&state.genome_transition_lock);
    let transition_guard = transition_lock.write_owned().await;
    state
        .genome_transition_in_progress
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let app = create_http_server(state);

    let read_task = tokio::spawn(request_json(
        app,
        "GET",
        "/v1/cortical_area/cortical_area_name_list",
        None,
    ));
    tokio::task::yield_now().await;
    assert!(
        !read_task.is_finished(),
        "cortical-area read must wait until the active genome transition completes"
    );

    drop(transition_guard);
    let (status, _response) = read_task.await.expect("read task should complete");
    assert_eq!(status, StatusCode::OK);
}

/// A genome service whose `load_genome` waits until released, standing in for a long
/// synapse build. Everything else is unused by the transition tests.
#[cfg(feature = "feagi-agent")]
struct GatedGenomeService {
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[cfg(feature = "feagi-agent")]
fn gated_not_implemented<T>() -> feagi_services::ServiceResult<T> {
    Err(feagi_services::ServiceError::NotImplemented(
        "GatedGenomeService".to_string(),
    ))
}

#[cfg(feature = "feagi-agent")]
#[async_trait::async_trait]
impl GenomeService for GatedGenomeService {
    async fn load_genome(
        &self,
        _params: feagi_services::LoadGenomeParams,
    ) -> feagi_services::ServiceResult<feagi_services::types::GenomeInfo> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(feagi_services::types::GenomeInfo {
            genome_id: "gated".to_string(),
            genome_title: "gated".to_string(),
            version: "0".to_string(),
            cortical_area_count: 0,
            brain_region_count: 0,
            simulation_timestep: 0.025,
            genome_num: None,
            genome_timestamp: None,
            genome_loaded: true,
        })
    }
    async fn save_genome(
        &self,
        _params: feagi_services::types::SaveGenomeParams,
    ) -> feagi_services::ServiceResult<String> {
        gated_not_implemented()
    }
    async fn export_region_genome(
        &self,
        _region_id: String,
    ) -> feagi_services::ServiceResult<String> {
        gated_not_implemented()
    }
    async fn get_genome_info(
        &self,
    ) -> feagi_services::ServiceResult<feagi_services::types::GenomeInfo> {
        gated_not_implemented()
    }
    async fn validate_genome(&self, _json_str: String) -> feagi_services::ServiceResult<bool> {
        gated_not_implemented()
    }
    async fn reset_connectome(&self) -> feagi_services::ServiceResult<()> {
        Ok(())
    }
    async fn update_cortical_area(
        &self,
        _cortical_id: &str,
        _changes: HashMap<String, Value>,
    ) -> feagi_services::ServiceResult<feagi_services::types::CorticalAreaInfo> {
        gated_not_implemented()
    }
    async fn create_cortical_areas(
        &self,
        _params: Vec<CreateCorticalAreaParams>,
    ) -> feagi_services::ServiceResult<Vec<feagi_services::types::CorticalAreaInfo>> {
        gated_not_implemented()
    }
    async fn list_modulator_types(&self) -> feagi_services::ServiceResult<Vec<String>> {
        gated_not_implemented()
    }
    async fn list_modulators(&self) -> feagi_services::ServiceResult<Value> {
        gated_not_implemented()
    }
    async fn get_modulator(&self, _id: &str) -> feagi_services::ServiceResult<Value> {
        gated_not_implemented()
    }
    async fn create_modulator(
        &self,
        _id: String,
        _write: feagi_evolutionary::ModulatorWrite,
    ) -> feagi_services::ServiceResult<Value> {
        gated_not_implemented()
    }
    async fn update_modulator(
        &self,
        _id: &str,
        _write: feagi_evolutionary::ModulatorWrite,
    ) -> feagi_services::ServiceResult<Value> {
        gated_not_implemented()
    }
    async fn rename_modulator(
        &self,
        _old_id: &str,
        _new_id: String,
    ) -> feagi_services::ServiceResult<()> {
        gated_not_implemented()
    }
    async fn modulator_usage(&self, _id: &str) -> feagi_services::ServiceResult<Value> {
        gated_not_implemented()
    }
    async fn delete_modulator(&self, _id: &str, _force: bool) -> feagi_services::ServiceResult<()> {
        gated_not_implemented()
    }
    async fn set_simulation_timestep(
        &self,
        _timestep_s: f64,
    ) -> feagi_services::ServiceResult<f64> {
        gated_not_implemented()
    }
}

/// Test state whose genome load is gated and whose burst engine tracks running/stopped.
#[cfg(feature = "feagi-agent")]
fn gated_transition_state(
    running: bool,
) -> (
    ApiState,
    Arc<RuntimeTransitionTracker>,
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
) {
    let tracker = Arc::new(RuntimeTransitionTracker::default());
    tracker.running.store(running, Ordering::SeqCst);
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let mut state = build_test_state();
    state.runtime_service = Arc::new(TrackingRuntimeService::new(Arc::clone(&tracker)))
        as Arc<dyn RuntimeService + Send + Sync>;
    state.genome_service = Arc::new(GatedGenomeService {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
    }) as Arc<dyn GenomeService + Send + Sync>;
    (state, tracker, started, release)
}

#[cfg(feature = "feagi-agent")]
#[tokio::test(start_paused = true)]
async fn test_dropped_upload_request_leaves_transition_running_and_second_upload_gets_409() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let (state, tracker, started, release) = gated_transition_state(true);
    let lock = Arc::clone(&state.genome_transition_lock);
    let app = create_http_server(state);

    let upload = tokio::spawn(request_json(
        app.clone(),
        "POST",
        "/v1/genome/upload",
        Some(json!({"any": "genome"})),
    ));
    started.notified().await;
    // The client goes away mid-build: the handler future is dropped.
    upload.abort();
    let _ = upload.await;

    let (status, health) = request_json(app.clone(), "GET", "/v1/system/health_check", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["genome_state"], "loading", "{health}");
    assert_eq!(health["genome_transition"]["kind"], "upload", "{health}");
    assert_eq!(
        health["genome_transition"]["source"], "post_upload",
        "{health}"
    );
    assert!(
        health["genome_transition"]["started_at"].is_string(),
        "{health}"
    );
    assert!(
        !tracker.running.load(Ordering::SeqCst),
        "burst engine stays stopped while the build runs"
    );

    // A second upload in that window is refused with the holder named.
    let (status, body) = request_json(
        app.clone(),
        "POST",
        "/v1/genome/upload",
        Some(json!({"any": "genome"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("A genome upload from post_upload started at ")
            && message.ends_with(" is still in progress; wait for it to finish."),
        "{message}"
    );

    // The build ends: the transition completes on its own.
    release.notify_one();
    let _drained = lock.read().await;
    let (_, health) = request_json(app, "GET", "/v1/system/health_check", None).await;
    assert_eq!(health["genome_state"], "loaded", "{health}");
    assert!(health["genome_transition"].is_null(), "{health}");
    assert!(
        tracker.running.load(Ordering::SeqCst),
        "burst engine running state is restored at the end"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test(start_paused = true)]
async fn test_upload_waits_for_a_slow_get_then_succeeds() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let (state, _tracker, _started, release) = gated_transition_state(false);
    release.notify_one();
    let lock = Arc::clone(&state.genome_transition_lock);
    let in_flight_get = Arc::clone(&lock).read_owned().await;
    let app = create_http_server(state);

    let upload = tokio::spawn(request_json(
        app,
        "POST",
        "/v1/genome/upload",
        Some(json!({"any": "genome"})),
    ));
    // The GET ends within the 5 s bound.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        drop(in_flight_get);
    });
    let (status, body) = upload.await.expect("upload task");
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[cfg(feature = "feagi-agent")]
#[tokio::test(start_paused = true)]
async fn test_upload_gets_reader_message_when_gets_outlast_the_wait() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let (state, _tracker, _started, _release) = gated_transition_state(false);
    let in_flight_get = Arc::clone(&state.genome_transition_lock).read_owned().await;
    let app = create_http_server(state);

    let (status, body) = request_json(
        app,
        "POST",
        "/v1/genome/upload",
        Some(json!({"any": "genome"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["message"],
        "Requests reading the brain are still finishing; try again in a moment."
    );
    drop(in_flight_get);
}

#[cfg(feature = "feagi-agent")]
#[tokio::test(start_paused = true)]
async fn test_reads_overlap_and_genome_transition_waits_then_proceeds() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let (state, _tracker, _started, release) = gated_transition_state(false);
    release.notify_one();
    let lock = Arc::clone(&state.genome_transition_lock);
    // Simulate a slow in-flight GET that holds the shared transition lock.
    let in_flight_read = Arc::clone(&lock).read_owned().await;
    let app = create_http_server(state);

    // A second GET must run to completion while the first one is still in flight.
    let second = tokio::time::timeout(
        Duration::from_secs(1),
        request_json(
            app.clone(),
            "GET",
            "/v1/cortical_area/cortical_area_name_list",
            None,
        ),
    )
    .await
    .expect("a GET must not be serialized behind another in-flight GET");
    assert_eq!(second.0, StatusCode::OK);

    // A genome transition waits while a read is in flight...
    let upload = tokio::spawn(request_json(
        app,
        "POST",
        "/v1/genome/upload",
        Some(json!({"any": "genome"})),
    ));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !upload.is_finished(),
        "transition must not start while a GET is in flight"
    );
    // ...and proceeds once reads have drained.
    drop(in_flight_read);
    let (status, body) = upload.await.expect("upload task");
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn test_system_status() {
    let app = create_test_server().await;

    let (status, response) = request_json(app, "GET", "/v1/monitoring/status", None).await;

    assert_eq!(status, StatusCode::OK);
    // Response should have burst_engine_active field
    assert!(response.is_object());
}

// ============================================================================
// AGENT REGISTRATION TESTS
// ============================================================================

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_register_agent_returns_session_and_endpoints() {
    let _state = build_test_state();
    let _descriptor = AgentDescriptor::new("neuraville", "api-test", 1).unwrap();
    let agent_id = AgentID::new_random();
    let auth_token = AuthToken::new([1u8; 32]).to_base64();

    let device_registrations = json!({
        "input_units_and_encoder_properties": { "camera": [] },
        "output_units_and_decoder_properties": {},
        "feedbacks": {}
    });

    let mut capabilities: HashMap<String, Value> = HashMap::new();
    capabilities.insert("device_registrations".to_string(), device_registrations);

    let request = AgentRegistrationRequest {
        agent_type: "visualization".to_string(),
        agent_id: agent_id.to_base64(),
        agent_data_port: 0,
        agent_version: "0.0.0-test".to_string(),
        controller_version: "0.0.0-test".to_string(),
        capabilities,
        agent_ip: None,
        metadata: None,
        auth_token: Some(auth_token),
        chosen_transport: None,
    };

    let response = register_agent(ApiStateExtract(_state), ApiJson(request))
        .await
        .expect("Registration should succeed");
    let body = response.0;

    assert!(body.success);
    // The legacy `transport` field is deprecated; transport details are reported via
    // `transports` (see endpoints/agent.rs.disabled, commit 1ed916ca).
    assert!(
        body.transport.is_none(),
        "Legacy transport field must stay unset"
    );
    assert!(body.transports.is_some(), "Expected transports array");
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_register_visualization_only_agent_returns_session_and_endpoints() {
    let _state = build_test_state();
    let agent_id = AgentID::new_random();
    let auth_token = AuthToken::new([4u8; 32]).to_base64();

    let mut capabilities: HashMap<String, Value> = HashMap::new();
    capabilities.insert(
        "visualization".to_string(),
        json!({ "visualization_type": "3d_brain", "rate_hz": 20.0, "bridge_proxy": false }),
    );

    let request = AgentRegistrationRequest {
        agent_type: "visualization".to_string(),
        agent_id: agent_id.to_base64(),
        agent_data_port: 0,
        agent_version: "0.0.0-test".to_string(),
        controller_version: "0.0.0-test".to_string(),
        capabilities,
        agent_ip: None,
        metadata: None,
        auth_token: Some(auth_token),
        chosen_transport: None,
    };

    let response = register_agent(ApiStateExtract(_state), ApiJson(request))
        .await
        .expect("Visualization-only registration should succeed");
    let body = response.0;

    assert!(body.success);
    // The legacy `transport` field is deprecated; transport details are reported via
    // `transports` (see endpoints/agent.rs.disabled, commit 1ed916ca).
    assert!(
        body.transport.is_none(),
        "Legacy transport field must stay unset"
    );
    assert!(body.transports.is_some(), "Expected transports array");
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_register_agent_rejects_rate_above_burst_frequency() {
    let _state = build_test_state();
    let agent_id = AgentID::new_random();
    let auth_token = AuthToken::new([2u8; 32]).to_base64();

    let mut capabilities: HashMap<String, Value> = HashMap::new();
    capabilities.insert(
        "device_registrations".to_string(),
        sample_device_registrations(),
    );
    capabilities.insert("motor".to_string(), json!({ "rate_hz": 2000.0 }));

    let request = AgentRegistrationRequest {
        agent_type: "motor".to_string(),
        agent_id: agent_id.to_base64(),
        agent_data_port: 0,
        agent_version: "0.0.0-test".to_string(),
        controller_version: "0.0.0-test".to_string(),
        capabilities,
        agent_ip: None,
        metadata: None,
        auth_token: Some(auth_token),
        chosen_transport: None,
    };

    let result = register_agent(ApiStateExtract(_state), ApiJson(request)).await;
    assert!(result.is_err());
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_register_agent_rejects_visualization_rate_above_burst_frequency() {
    let _state = build_test_state();
    let agent_id = AgentID::new_random();
    let auth_token = AuthToken::new([3u8; 32]).to_base64();

    let mut capabilities: HashMap<String, Value> = HashMap::new();
    capabilities.insert(
        "device_registrations".to_string(),
        sample_device_registrations(),
    );
    capabilities.insert("visualization".to_string(), json!({ "rate_hz": 2000.0 }));

    let request = AgentRegistrationRequest {
        agent_type: "visualization".to_string(),
        agent_id: agent_id.to_base64(),
        agent_data_port: 0,
        agent_version: "0.0.0-test".to_string(),
        controller_version: "0.0.0-test".to_string(),
        capabilities,
        agent_ip: None,
        metadata: None,
        auth_token: Some(auth_token),
        chosen_transport: None,
    };

    let result = register_agent(ApiStateExtract(_state), ApiJson(request)).await;
    assert!(result.is_err());
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_disabled_skips_creation() {
    let _guard = set_temp_config(false);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(&state, &sample_device_registrations())
        .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    assert!(areas.is_empty());
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_enabled_creates_areas() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(&state, &sample_device_registrations())
        .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    assert!(!areas.is_empty());
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_creates_all_limb_cortical_areas() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_multi_limb_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let motor_areas: Vec<_> = areas
        .iter()
        .filter(|a| a.area_type == "motor" || a.cortical_group == "OPU")
        .collect();
    assert_eq!(
        motor_areas.len(),
        12,
        "Expected 12 PositionalServo areas (abs+inc+speed per limb), got {}",
        motor_areas.len()
    );
    let mut abs_width_count = 0;
    let mut inc_width_count = 0;
    let mut speed_width_count = 0;
    for area in &motor_areas {
        if area.name.ends_with("-1") {
            assert_eq!(
                area.dimensions.0, 6,
                "Incremental subunit width should be 6"
            );
            inc_width_count += 1;
        } else if area.name.ends_with(" Speed") {
            assert_eq!(area.dimensions.0, 3, "Speed subunit width should be 3");
            speed_width_count += 1;
        } else if area.name.ends_with("-0") {
            assert_eq!(area.dimensions.0, 3, "Absolute subunit width should be 3");
            abs_width_count += 1;
        }
        assert_eq!(
            area.properties.get("dev_count").and_then(|v| v.as_u64()),
            Some(3),
            "Each limb area should have dev_count=3"
        );
    }
    assert_eq!(abs_width_count, 4, "Expected 4 absolute limb areas");
    assert_eq!(inc_width_count, 4, "Expected 4 incremental limb areas");
    assert_eq!(speed_width_count, 4, "Expected 4 speed limb areas");
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_places_segmented_vision_groups_horizontally_by_unit_index() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_multi_segmented_vision_device_registrations();

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");

    let mut group0_by_subunit: HashMap<u8, (i32, i32, i32)> = HashMap::new();
    let mut group1_by_subunit: HashMap<u8, (i32, i32, i32)> = HashMap::new();

    for area in &areas {
        let Ok(cortical_id) = CorticalID::try_from_base_64(&area.cortical_id) else {
            continue;
        };
        let bytes = cortical_id.as_bytes();
        if bytes[0] != b'i' || &bytes[1..4] != b"svi" {
            continue;
        }
        let subunit_index = *cortical_id.io_cortical_sub_unit_index();
        let group_index = *cortical_id.io_cortical_unit_index();
        if group_index == 0 {
            group0_by_subunit.insert(subunit_index, area.position);
        } else if group_index == 1 {
            group1_by_subunit.insert(subunit_index, area.position);
        }
    }

    assert_eq!(
        group0_by_subunit.len(),
        9,
        "Expected 9 segmented-vision subunits for group 0"
    );
    assert_eq!(
        group1_by_subunit.len(),
        9,
        "Expected 9 segmented-vision subunits for group 1"
    );

    for subunit in 0u8..9u8 {
        let pos0 = group0_by_subunit
            .get(&subunit)
            .expect("Missing segmented-vision subunit in group 0");
        let pos1 = group1_by_subunit
            .get(&subunit)
            .expect("Missing segmented-vision subunit in group 1");

        assert_eq!(
            pos0.1, pos1.1,
            "Expected Y to match template for both segmented groups (subunit {})",
            subunit
        );
        assert_eq!(
            pos0.2, pos1.2,
            "Expected Z to match template for both segmented groups (subunit {})",
            subunit
        );
        assert!(
            pos1.0 > pos0.0,
            "Expected group 1 subunit {} to be to the right of group 0 (x1={}, x0={})",
            subunit,
            pos1.0,
            pos0.0
        );
    }

    let group0_max_x = group0_by_subunit
        .values()
        .map(|(x, _, _)| *x)
        .max()
        .expect("Group 0 should not be empty");
    let group1_min_x = group1_by_subunit
        .values()
        .map(|(x, _, _)| *x)
        .min()
        .expect("Group 1 should not be empty");
    assert!(
        group1_min_x > group0_max_x,
        "Expected segmented-vision group 1 assembly to be placed to the right of group 0 assembly"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_aligns_segmented_vision_yz_to_existing_scene_group() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    // Seed the scene with an existing segmented-vision group (group 0) at custom Y/Z positions.
    let mut config = serde_json::Map::new();
    config.insert(
        "frame_change_handling".to_string(),
        serde_json::to_value(FrameChangeHandling::Absolute).expect("Serialize frame handling"),
    );
    config.insert(
        "percentage_neuron_positioning".to_string(),
        serde_json::to_value(PercentageNeuronPositioning::Linear)
            .expect("Serialize percentage neuron positioning"),
    );

    let existing_ids = SensoryCorticalUnit::SegmentedVision
        .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(
            CorticalUnitIndex::from(0u16),
            config,
        )
        .expect("Generate segmented-vision cortical IDs for group 0");

    let mut existing_params: Vec<CreateCorticalAreaParams> = Vec::new();
    for (subunit, cortical_id) in existing_ids.iter().enumerate() {
        let subunit_i32 = subunit as i32;
        existing_params.push(CreateCorticalAreaParams {
            cortical_id: cortical_id.as_base_64(),
            name: format!("seeded-segmented-{}", subunit),
            dimensions: if subunit == 4 {
                (128, 128, 3)
            } else {
                (32, 32, 1)
            },
            position: (-100 + subunit_i32, 200 + subunit_i32, -300 - subunit_i32),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        });
    }

    state
        .genome_service
        .create_cortical_areas(existing_params)
        .await
        .expect("Seed existing segmented-vision group");

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_segmented_vision_group1_only_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");

    let mut group0_by_subunit: HashMap<u8, (i32, i32, i32)> = HashMap::new();
    let mut group1_by_subunit: HashMap<u8, (i32, i32, i32)> = HashMap::new();
    for area in &areas {
        let Ok(cortical_id) = CorticalID::try_from_base_64(&area.cortical_id) else {
            continue;
        };
        let bytes = cortical_id.as_bytes();
        if bytes[0] != b'i' || &bytes[1..4] != b"svi" {
            continue;
        }
        let subunit_index = *cortical_id.io_cortical_sub_unit_index();
        let group_index = *cortical_id.io_cortical_unit_index();
        if group_index == 0 {
            group0_by_subunit.insert(subunit_index, area.position);
        } else if group_index == 1 {
            group1_by_subunit.insert(subunit_index, area.position);
        }
    }

    assert_eq!(
        group0_by_subunit.len(),
        9,
        "Expected seeded group 0 subunits"
    );
    assert_eq!(
        group1_by_subunit.len(),
        9,
        "Expected newly created group 1 subunits"
    );

    for subunit in 0u8..9u8 {
        let pos0 = group0_by_subunit
            .get(&subunit)
            .expect("Missing seeded group 0 subunit");
        let pos1 = group1_by_subunit
            .get(&subunit)
            .expect("Missing created group 1 subunit");

        assert_eq!(
            pos1.1, pos0.1,
            "Expected group 1 subunit {} Y to align with existing segmented group",
            subunit
        );
        assert_eq!(
            pos1.2, pos0.2,
            "Expected group 1 subunit {} Z to align with existing segmented group",
            subunit
        );
        assert!(
            pos1.0 > pos0.0,
            "Expected group 1 subunit {} X to be to the right after horizontal expansion",
            subunit
        );
    }
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_segmented_vision_falls_back_to_template_yz_when_existing_anchor_incomplete(
) {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    // Seed an INCOMPLETE existing segmented-vision group (group 0): only one subunit.
    let mut config = serde_json::Map::new();
    config.insert(
        "frame_change_handling".to_string(),
        serde_json::to_value(FrameChangeHandling::Absolute).expect("Serialize frame handling"),
    );
    config.insert(
        "percentage_neuron_positioning".to_string(),
        serde_json::to_value(PercentageNeuronPositioning::Linear)
            .expect("Serialize percentage neuron positioning"),
    );
    let existing_ids = SensoryCorticalUnit::SegmentedVision
        .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(
            CorticalUnitIndex::from(0u16),
            config,
        )
        .expect("Generate segmented-vision cortical IDs for group 0");

    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: existing_ids[0].as_base_64(),
            name: "seeded-incomplete-segmented-0".to_string(),
            dimensions: (32, 32, 1),
            position: (999, 777, 555),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("Seed incomplete segmented-vision anchor");

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_segmented_vision_group1_only_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");

    let mut group1_by_subunit: HashMap<u8, (i32, i32, i32)> = HashMap::new();
    for area in &areas {
        let Ok(cortical_id) = CorticalID::try_from_base_64(&area.cortical_id) else {
            continue;
        };
        let bytes = cortical_id.as_bytes();
        if bytes[0] != b'i' || &bytes[1..4] != b"svi" {
            continue;
        }
        if *cortical_id.io_cortical_unit_index() == 1 {
            group1_by_subunit.insert(*cortical_id.io_cortical_sub_unit_index(), area.position);
        }
    }

    assert_eq!(
        group1_by_subunit.len(),
        9,
        "Expected complete group 1 segmented-vision creation"
    );

    // Subunit 0 template-relative Y/Z for segmented vision is (-70, 0) in sensory template.
    // With an incomplete anchor, Y/Z must come from template (not the seeded 777/555).
    let subunit0 = group1_by_subunit
        .get(&0)
        .expect("Missing group 1 subunit 0");
    assert_eq!(
        subunit0.1, -70,
        "Expected template Y when existing segmented anchor is incomplete"
    );
    assert_eq!(
        subunit0.2, 0,
        "Expected template Z when existing segmented anchor is incomplete"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_uses_registration_friendly_name_for_motor_areas() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_named_motor_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    assert!(
        areas
            .iter()
            .any(|area| area.name.starts_with("front_left_leg")),
        "Expected created motor area names to use registration friendly name"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_sets_firing_threshold_for_simple_vision() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(&state, &sample_device_registrations())
        .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let vision_area = areas
        .iter()
        .find(|area| {
            general_purpose::STANDARD
                .decode(&area.cortical_id)
                .ok()
                .is_some_and(|bytes| bytes.len() == 8 && bytes[0] == b'i' && &bytes[1..4] == b"img")
        })
        .expect("Expected simple vision area to be auto-created");

    assert_eq!(
        vision_area.firing_threshold, 150.0,
        "Expected simple vision auto-created area firing_threshold=150.0"
    );
    assert!(
        !vision_area.mp_charge_accumulation,
        "Expected simple vision auto-created area mp_charge_accumulation=false"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_sets_firing_threshold_for_segmented_vision() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_multi_segmented_vision_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");

    let segmented_vision_areas: Vec<_> = areas
        .iter()
        .filter(|area| {
            general_purpose::STANDARD
                .decode(&area.cortical_id)
                .ok()
                .is_some_and(|bytes| bytes.len() == 8 && bytes[0] == b'i' && &bytes[1..4] == b"svi")
        })
        .collect();

    assert!(
        !segmented_vision_areas.is_empty(),
        "Expected segmented vision areas to be auto-created"
    );
    for area in segmented_vision_areas {
        assert_eq!(
            area.firing_threshold, 150.0,
            "Expected segmented vision area {} firing_threshold=150.0",
            area.cortical_id
        );
        assert!(
            !area.mp_charge_accumulation,
            "Expected segmented vision area {} mp_charge_accumulation=false",
            area.cortical_id
        );
    }
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_sets_depth_map_threshold_defaults() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    let registrations = sample_depth_map_device_registrations();
    let sensory_ids = derive_sensory_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving sensory cortical IDs for depth map");
    let cortical_id = sensory_ids
        .iter()
        .next()
        .cloned()
        .expect("Expected derived depth map cortical ID");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let depth_area = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected depth map area to be auto-created");

    assert_eq!(
        depth_area.firing_threshold, 0.0001,
        "Expected depth map auto-created area firing_threshold=0.0001"
    );
    assert_eq!(
        depth_area.firing_threshold_increment,
        [0.0, 0.0, 0.0],
        "Depth map is one layer; depth rides on potential, not on graded Z thresholds"
    );
    assert_eq!(depth_area.dimensions.2, 1, "Depth map is one layer deep");
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_migrates_existing_depth_map_legacy_thresholds() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_depth_map_device_registrations();
    let sensory_ids = derive_sensory_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving sensory cortical IDs for depth map");
    let cortical_id = sensory_ids
        .iter()
        .next()
        .cloned()
        .expect("Expected derived depth map cortical ID");

    let mut props: HashMap<String, serde_json::Value> = HashMap::new();
    props.insert("firing_threshold".to_string(), serde_json::json!(150.0));
    props.insert(
        "firing_threshold_increment_x".to_string(),
        serde_json::json!(0.0),
    );
    props.insert(
        "firing_threshold_increment_y".to_string(),
        serde_json::json!(0.0),
    );
    props.insert(
        "firing_threshold_increment_z".to_string(),
        serde_json::json!(0.0),
    );
    props.insert("dev_count".to_string(), serde_json::json!(1));

    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "legacy_depth".to_string(),
            // Same geometry the registration declares (template 64x64x1). A different
            // size is a dimension conflict and is not rewritten; see the test below.
            dimensions: (64, 64, 1),
            position: (-140, 30, 0),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(props),
        }])
        .await
        .expect("Failed to pre-create legacy depth map area");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let depth_area = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected depth map area to exist after auto-create reconciliation");

    assert_eq!(
        depth_area.firing_threshold, 0.0001,
        "Expected legacy depth map threshold to migrate to 0.0001"
    );
    assert_eq!(
        depth_area.dimensions,
        (64, 64, 1),
        "Matching depth-map geometry is not resized while the threshold migrates"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_migrates_depth_map_threshold_from_legacy_35() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_depth_map_device_registrations();
    let sensory_ids = derive_sensory_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving sensory cortical IDs for depth map");
    let cortical_id = sensory_ids
        .iter()
        .next()
        .cloned()
        .expect("Expected derived depth map cortical ID");

    let mut props: HashMap<String, serde_json::Value> = HashMap::new();
    props.insert("firing_threshold".to_string(), serde_json::json!(35.0));
    props.insert(
        "firing_threshold_increment_x".to_string(),
        serde_json::json!(0.0),
    );
    props.insert(
        "firing_threshold_increment_y".to_string(),
        serde_json::json!(0.0),
    );
    props.insert(
        "firing_threshold_increment_z".to_string(),
        serde_json::json!(0.0),
    );
    props.insert("dev_count".to_string(), serde_json::json!(1));

    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "legacy_depth_35".to_string(),
            dimensions: (64, 64, 1),
            position: (-140, 30, 0),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(props),
        }])
        .await
        .expect("Failed to pre-create legacy depth map area");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let depth_area = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected depth map area to exist after auto-create reconciliation");

    assert_eq!(
        depth_area.firing_threshold, 0.0001,
        "Expected legacy 35.0 depth map threshold to migrate to 0.0001"
    );
    assert_eq!(depth_area.dimensions, (64, 64, 1));
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_does_not_resize_or_migrate_a_depth_map_whose_dimensions_differ() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_depth_map_device_registrations();
    let sensory_ids = derive_sensory_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving sensory cortical IDs for depth map");
    let cortical_id = sensory_ids
        .iter()
        .next()
        .cloned()
        .expect("Expected derived depth map cortical ID");

    let mut props: HashMap<String, serde_json::Value> = HashMap::new();
    props.insert("firing_threshold".to_string(), serde_json::json!(150.0));
    props.insert("dev_count".to_string(), serde_json::json!(1));
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "legacy_binned_depth".to_string(),
            dimensions: (64, 64, 64),
            position: (-140, 30, 0),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(props),
        }])
        .await
        .expect("Failed to pre-create a binned depth map");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let depth_area = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected depth map area to remain");
    assert_eq!(
        depth_area.firing_threshold, 150.0,
        "A size mismatch is a registration conflict; auto-create must not migrate the threshold"
    );
    assert_eq!(
        depth_area.dimensions,
        (64, 64, 64),
        "Registration does not resize an existing area"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_supports_sensory_only_registrations() {
    let _guard = set_temp_config(true);
    let state = build_test_state();

    auto_create_cortical_areas_from_device_registrations(
        &state,
        &sample_named_sensory_only_device_registrations(),
    )
    .await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    assert!(
        areas.iter().any(|area| area.name == "head_camera"),
        "Expected sensory-only registration to create sensory area with registration name"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_updates_existing_sensory_area_dimensions_from_encoder_properties() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_sensory_device_registrations_with_large_vision_encoder();
    let sensory_ids = derive_sensory_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving sensory cortical IDs");
    let cortical_id = sensory_ids
        .into_iter()
        .next()
        .expect("Expected a vision cortical ID");

    // Pre-create an undersized sensory area to verify auto-create update logic expands it.
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "legacy_vision".to_string(),
            dimensions: (64, 64, 3),
            position: (-100, 30, 0),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("Failed to pre-create sensory area");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let resized = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected sensory area to exist after auto-create");

    assert_eq!(
        resized.dimensions,
        (64, 64, 3),
        "Registration does not resize an existing sensory area when the encoder disagrees"
    );
    assert_eq!(
        resized.position,
        (-100, 30, 0),
        "Existing sensory area position must remain unchanged during auto-create reconciliation"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_post_cortical_area_resizes_existing_segmented_tile_for_the_same_group() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let ids = SensoryCorticalUnit::get_cortical_ids_array_for_segmented_vision_with_parameters(
        FrameChangeHandling::Absolute,
        CorticalUnitIndex::from(0u16),
    );
    let mut seed_properties = HashMap::new();
    seed_properties.insert("dev_count".to_string(), json!(1));
    seed_properties.insert(
        "cortical_dimensions_per_device".to_string(),
        json!([8, 8, 1]),
    );
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: ids[0].as_base_64(),
            name: "partial-segmented".to_string(),
            dimensions: (8, 8, 1),
            position: (999, 777, 555),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(seed_properties),
        }])
        .await
        .expect("Failed to seed one segmented-vision tile");

    let data_type = IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute)
        .to_data_type_configuration_flag();
    let mut dimensions_by_subunit = serde_json::Map::new();
    let mut data_type_configs_by_subunit = serde_json::Map::new();
    for index in 0..9 {
        let volume = if index == 4 {
            json!([100, 80, 3])
        } else {
            json!([40, 24, 1])
        };
        dimensions_by_subunit.insert(index.to_string(), volume);
        data_type_configs_by_subunit.insert(index.to_string(), json!(data_type));
    }
    let mut request = HashMap::new();
    request.insert("cortical_id".to_string(), json!("isvi"));
    request.insert("cortical_type".to_string(), json!("IPU"));
    request.insert("group_id".to_string(), json!(0));
    request.insert("device_count".to_string(), json!(1));
    request.insert("coordinates_3d".to_string(), json!([0, 0, 0]));
    request.insert(
        "per_device_dimensions_by_subunit".to_string(),
        Value::Object(dimensions_by_subunit),
    );
    request.insert(
        "data_type_configs_by_subunit".to_string(),
        Value::Object(data_type_configs_by_subunit),
    );

    let _response = feagi_api::endpoints::cortical_area::post_cortical_area(
        ApiStateExtract(state.clone()),
        ApiJson(request),
    )
    .await
    .expect(
        "Same-group segmented vision align should resize the existing tile and create the rest",
    );

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let mut group0 = HashMap::new();
    for area in areas {
        let Ok(cortical_id) = CorticalID::try_from_base_64(&area.cortical_id) else {
            continue;
        };
        let bytes = cortical_id.as_bytes();
        if bytes[0] != b'i' || &bytes[1..4] != b"svi" {
            continue;
        }
        if *cortical_id.io_cortical_unit_index() != 0 {
            continue;
        }
        group0.insert(
            *cortical_id.io_cortical_sub_unit_index(),
            (
                area.dimensions.0,
                area.dimensions.1,
                area.dimensions.2,
                area.position,
            ),
        );
    }
    assert_eq!(group0.len(), 9, "Expected all nine tiles of group 0");
    assert_eq!(
        group0.get(&0).copied(),
        Some((40, 24, 1, (999, 777, 555))),
        "Existing tile of the targeted group must be resized without moving it"
    );
    assert_eq!(
        group0.get(&4).map(|tile| (tile.0, tile.1, tile.2)),
        Some((100, 80, 3)),
        "Missing center tile must be created at the registered size"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_auto_create_preserves_existing_motor_area_position_while_reconciling_structure() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_motor_device_registrations_with_io_flags();
    let motor_ids = derive_motor_cortical_ids_from_device_registrations(&registrations)
        .expect("Failed deriving motor cortical IDs");
    let cortical_id = motor_ids
        .into_iter()
        .next()
        .expect("Expected at least one motor cortical ID");
    let preserved_position = (777, 888, 9);

    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "legacy_motor".to_string(),
            dimensions: (1, 1, 1),
            position: preserved_position,
            area_type: "motor".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("Failed to pre-create motor area");

    auto_create_cortical_areas_from_device_registrations(&state, &registrations).await;

    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("Failed to list cortical areas");
    let reconciled = areas
        .iter()
        .find(|area| area.cortical_id == cortical_id)
        .expect("Expected motor area to exist after auto-create");

    assert_eq!(
        reconciled.position, preserved_position,
        "Existing motor area position must remain unchanged"
    );
    assert_eq!(
        reconciled.dimensions,
        (1, 1, 1),
        "Registration does not resize an existing motor area when the registration disagrees"
    );
    assert!(
        !reconciled.properties.contains_key("dev_count"),
        "A size mismatch skips the dev_count rewrite as well"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_registration_conflicting_with_widened_area_returns_409_and_changes_nothing() {
    use feagi_api::endpoints::agent::get_registration_diff;
    use feagi_api::v1::RegistrationDiffQuery;

    let _guard = set_temp_config(true);
    let state = build_test_state();
    let registrations = sample_servo_sensory_device_registrations();
    let (cortical_id, declared, widened) =
        precreate_hand_widened_servo_area(&state, &registrations).await;
    assert!(widened.0 > declared.0);

    // Registrations are refused for every fresh agent id, and nothing is stored or resized.
    for seed in [11u8, 12u8] {
        let agent_id = AgentID::new([seed; AgentID::NUMBER_BYTES]);
        let error = register_agent(
            ApiStateExtract(state.clone()),
            ApiJson(registration_request_with(&agent_id, registrations.clone())),
        )
        .await
        .expect_err("registration must conflict with the widened area");
        assert_eq!(error.code, 409);
        assert_eq!(
            error.error_code.as_deref(),
            Some("registration_depth_conflict")
        );
        let conflicts = error.conflicts.expect("conflict list");
        assert_eq!(conflicts.as_array().map(|a| a.len()), Some(1));
        assert_eq!(conflicts[0]["cortical_id"], json!(cortical_id));
        assert_eq!(conflicts[0]["direction"], json!("ipu"));
        assert_eq!(
            conflicts[0]["declared_dimensions"],
            json!([declared.0, declared.1, declared.2])
        );
        assert_eq!(
            conflicts[0]["live_dimensions"],
            json!([widened.0, widened.1, widened.2])
        );

        let live = state
            .connectome_service
            .get_cortical_area(&cortical_id)
            .await
            .expect("widened servo area must still exist");
        assert_eq!(
            live.dimensions, widened,
            "registration must never resize an existing area (declared {:?})",
            declared
        );
        assert_eq!(live.dev_count, Some(3));
    }

    // Nothing was stored for the refused agents, so the diff route lists none.
    let all = get_registration_diff(
        ApiStateExtract(state.clone()),
        feagi_api::common::Query(RegistrationDiffQuery { agent_id: None }),
    )
    .await
    .expect("registration diff should succeed")
    .0;
    assert_eq!(all.agents.len(), 0);

    // The diff of the declared registration still reports declared < live.
    let diff =
        feagi_api::common::agent_registration::diff_device_registrations(&state, &registrations)
            .await;
    let area = diff
        .iter()
        .find(|a| a.cortical_id == cortical_id)
        .expect("diff must list the servo IPU");
    assert_eq!(area.declared_device_count, 3);
    assert_eq!(area.live_device_count, Some(3));
    assert!(!area.matches);
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_registration_diff_reports_missing_area_as_no_live() {
    let _guard = set_temp_config(true);
    let state = build_test_state();
    let diff = feagi_api::common::agent_registration::diff_device_registrations(
        &state,
        &sample_servo_sensory_device_registrations(),
    )
    .await;
    assert_eq!(diff.len(), 1);
    assert!(diff[0].live_dimensions.is_none());
    assert!(diff[0].live_device_count.is_none());
    assert!(!diff[0].matches);
    let areas = state
        .connectome_service
        .list_cortical_areas()
        .await
        .expect("list areas");
    assert!(
        !areas.iter().any(|a| a.cortical_id == diff[0].cortical_id),
        "diff must not create areas"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_registration_against_existing_area_leaves_burst_frequency_unchanged() {
    let _guard = set_temp_config(true);
    let tracker = Arc::new(RuntimeTransitionTracker::default());
    let mut state = build_test_state();
    state.runtime_service = Arc::new(TrackingRuntimeService::new(Arc::clone(&tracker)))
        as Arc<dyn RuntimeService + Send + Sync>;
    let registrations = sample_servo_sensory_device_registrations();
    let _ = precreate_hand_widened_servo_area(&state, &registrations).await;

    let before = state
        .runtime_service
        .get_status()
        .await
        .expect("status")
        .frequency_hz;
    assert_eq!(before, 40.0);

    let agent_id = AgentID::new([21u8; AgentID::NUMBER_BYTES]);
    let _ = register_agent(
        ApiStateExtract(state.clone()),
        ApiJson(registration_request_with(&agent_id, registrations)),
    )
    .await;

    let after = state
        .runtime_service
        .get_status()
        .await
        .expect("status")
        .frequency_hz;
    assert_eq!(
        after, before,
        "agent registration must not touch the burst engine frequency"
    );
    assert!(
        tracker.frequency_calls.lock().unwrap().is_empty(),
        "registration must not call RuntimeService::set_frequency, got {:?}",
        tracker.frequency_calls.lock().unwrap()
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_genome_transition_clears_agents_subscriptions_and_blocks_sensory_until_reregister() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let tracker = Arc::new(RuntimeTransitionTracker::default());
    let runtime_service = Arc::new(TrackingRuntimeService::new(Arc::clone(&tracker)))
        as Arc<dyn RuntimeService + Send + Sync>;

    let mut state = build_test_state();
    state.runtime_service = runtime_service.clone();
    let handler = Arc::new(Mutex::new(feagi_agent::server::FeagiAgentHandler::new(
        Box::new(feagi_agent::server::auth::DummyAuth {}),
    )));
    state.agent_handler = Some(Arc::clone(&handler));

    let session_id = AgentID::new([7u8; AgentID::NUMBER_BYTES]);
    let descriptor = AgentDescriptor::new("neuraville", "transition-test-agent", 1)
        .expect("descriptor creation failed");
    {
        let mut guard = handler.lock().unwrap();
        guard.register_logical_agent(
            session_id,
            descriptor.clone(),
            vec![
                AgentCapabilities::SendSensorData,
                AgentCapabilities::ReceiveMotorData,
            ],
        );
    }
    let session_id_b64 = session_id.to_base64();
    assert_eq!(
        handler.lock().unwrap().get_all_registered_agents().len(),
        1,
        "expected an active registered agent before genome load"
    );

    runtime_service
        .register_motor_subscriptions(&session_id_b64, vec!["b21vdAUAAAA=".to_string()], 10.0)
        .await
        .expect("failed to seed motor subscriptions");
    runtime_service
        .register_visualization_subscriptions(&session_id_b64, 10.0)
        .await
        .expect("failed to seed visualization subscriptions");

    // Use a malformed genome payload so load fails fast while still exercising
    // strict transition teardown logic that runs before genome parsing/loading.
    let bad_genome_value = json!({"invalid": "payload"});
    let transition_result =
        post_upload(ApiStateExtract(state.clone()), ApiJson(bad_genome_value)).await;
    assert!(
        transition_result.is_err(),
        "expected malformed genome upload to fail"
    );

    assert_eq!(
        handler.lock().unwrap().get_all_registered_agents().len(),
        0,
        "agent list should be empty after genome transition"
    );
    assert!(
        tracker.motor_subscriptions.lock().unwrap().is_empty(),
        "motor subscriptions should be empty after genome transition"
    );
    assert!(
        tracker
            .visualization_subscriptions
            .lock()
            .unwrap()
            .is_empty(),
        "visualization subscriptions should be empty after genome transition"
    );

    // Before re-registration there is no active transport session, so handler
    // polling cannot consume sensory frames.
    {
        let mut guard = handler.lock().unwrap();
        assert!(
            guard
                .poll_agent_sensors()
                .expect("polling sensory should not fail")
                .is_none(),
            "sensory must not be consumed after genome transition before re-registration"
        );
    }

    // Re-registration path: a new logical session can be added after transition.
    let new_session_id = AgentID::new([9u8; AgentID::NUMBER_BYTES]);
    {
        let mut guard = handler.lock().unwrap();
        guard.register_logical_agent(
            new_session_id,
            descriptor,
            vec![
                AgentCapabilities::SendSensorData,
                AgentCapabilities::ReceiveMotorData,
            ],
        );
    }
    assert_eq!(
        handler.lock().unwrap().get_all_registered_agents().len(),
        1,
        "agent should reappear only after explicit re-registration"
    );
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
async fn test_force_deregister_preserves_descriptor_device_registrations_for_reconnect() {
    let mut handler = FeagiAgentHandler::new(Box::new(DummyAuth {}));
    let descriptor =
        AgentDescriptor::new("neuraville", "mujoco-agent", 1).expect("descriptor creation failed");
    let initial_session = AgentID::new([3u8; AgentID::NUMBER_BYTES]);

    handler.set_device_registrations_by_descriptor(
        initial_session.to_base64(),
        descriptor.clone(),
        json!({
            "outputs": {
                "servo": {
                    "type": "opu",
                    "properties": {"feagi_index": 0}
                }
            }
        }),
    );
    handler.register_logical_agent(
        initial_session,
        descriptor.clone(),
        vec![AgentCapabilities::ReceiveMotorData],
    );

    let removed = handler.force_deregister_all_agents("test transition");
    assert_eq!(removed.len(), 1, "expected one agent to be deregistered");
    assert!(
        handler.get_all_registered_agents().is_empty(),
        "all active agent sessions must be removed"
    );
    assert!(
        handler
            .get_device_registrations_by_descriptor(&descriptor)
            .is_some(),
        "descriptor device registrations should persist for reconnect mapping"
    );
}

#[cfg(feature = "feagi-agent")]
#[test]
fn test_device_registration_store_compare_flags_stale_segmented_vision() {
    let mut handler = FeagiAgentHandler::new(Box::new(DummyAuth {}));
    let descriptor =
        AgentDescriptor::new("neuraville", "Lite6", 1).expect("descriptor creation failed");
    let session_id = AgentID::new([5u8; AgentID::NUMBER_BYTES]);
    handler.set_device_registrations_by_descriptor(
        session_id.to_base64(),
        descriptor.clone(),
        json!({
            "input_units_and_encoder_properties": {
                "SegmentedVision": [[
                    {"friendly_name": "hand_bottom", "cortical_unit_index": 0},
                    {}
                ]]
            },
            "output_units_and_decoder_properties": {}
        }),
    );
    handler.set_device_registrations_by_agent(
        session_id,
        json!({
            "input_units_and_encoder_properties": {
                "Vision": [[
                    {"friendly_name": "scene_cam", "cortical_unit_index": 0},
                    {}
                ]]
            },
            "output_units_and_decoder_properties": {}
        }),
    );
    handler.register_logical_agent(
        session_id,
        descriptor,
        vec![AgentCapabilities::SendSensorData],
    );

    let compare = build_device_registration_store_compare(
        handler.get_all_registered_agents(),
        handler.get_device_registrations_by_descriptor_store(),
        handler.get_device_registrations_by_agent_store(),
        handler.get_descriptor_session_ids(),
    );
    assert_eq!(compare.count, 1);
    assert_eq!(compare.mismatch_count, 1);
    assert_eq!(compare.segmented_vision_descriptor_stale_count, 1);
    let row = &compare.agents[0];
    assert_eq!(row.poll_source, "descriptor");
    assert!(row.segmented_vision_only_in_descriptor);
    assert!(row
        .keys_only_in_descriptor
        .contains(&"SegmentedVision".to_string()));
    assert!(row.keys_only_in_session.contains(&"Vision".to_string()));
}

/// A device `physical_range` is kept verbatim in the stored registration JSON the API reads
/// back, and does not change what the API derives from the registration or how it compares
/// stores.
#[cfg(feature = "feagi-agent")]
#[test]
fn test_stored_registration_keeps_physical_range_and_api_derivation_is_unchanged() {
    let range = json!({"value_at_0": -1.0, "value_at_1": 1.0, "unit": "rad"});
    let plain = sample_servo_sensory_device_registrations();
    let mut with_range = plain.clone();
    with_range["input_units_and_encoder_properties"]["Servo"][0][0]["device_grouping"][0]
        ["physical_range"] = range.clone();

    let mut handler = FeagiAgentHandler::new(Box::new(DummyAuth {}));
    let descriptor =
        AgentDescriptor::new("neuraville", "range-agent", 1).expect("descriptor creation failed");
    let session_id = AgentID::new([6u8; AgentID::NUMBER_BYTES]);
    handler.set_device_registrations_by_descriptor(
        session_id.to_base64(),
        descriptor.clone(),
        with_range.clone(),
    );
    handler.set_device_registrations_by_agent(session_id, with_range.clone());
    handler.register_logical_agent(
        session_id,
        descriptor.clone(),
        vec![AgentCapabilities::SendSensorData],
    );

    // Stored registration JSON, by session and by descriptor, keeps the range untouched.
    let by_agent = handler
        .get_device_registrations_by_agent(session_id)
        .expect("session registration must be stored");
    assert_eq!(
        by_agent["input_units_and_encoder_properties"]["Servo"][0][0]["device_grouping"][0]
            ["physical_range"],
        range
    );
    assert_eq!(
        handler.get_device_registrations_by_descriptor(&descriptor),
        Some(&with_range)
    );

    // What the API derives from the registration is the same with and without the range.
    assert_eq!(
        derive_sensory_cortical_ids_from_device_registrations(&with_range)
            .expect("derive with range"),
        derive_sensory_cortical_ids_from_device_registrations(&plain).expect("derive plain"),
    );

    // The store comparison reports no mismatch for a range-carrying registration.
    let compare = build_device_registration_store_compare(
        handler.get_all_registered_agents(),
        handler.get_device_registrations_by_descriptor_store(),
        handler.get_device_registrations_by_agent_store(),
        handler.get_descriptor_session_ids(),
    );
    assert_eq!(compare.count, 1);
    assert_eq!(compare.mismatch_count, 0);
}

#[cfg(feature = "feagi-agent")]
#[tokio::test]
#[ignore = "real transport path can hang in CI; run manually for websocket validation"]
async fn test_genome_transition_realtime_transport_requires_reregistration() {
    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let tracker = Arc::new(RuntimeTransitionTracker::default());
    let runtime_service = Arc::new(TrackingRuntimeService::new(Arc::clone(&tracker)))
        as Arc<dyn RuntimeService + Send + Sync>;

    let mut state = build_test_state();
    state.runtime_service = runtime_service.clone();
    let host = Ipv4Addr::LOCALHOST.to_string();
    let registration_port = reserve_free_port();
    let sensory_port = reserve_free_port();
    let motor_port = reserve_free_port();
    let viz_port = reserve_free_port();
    let registration_bind = format!("{host}:{registration_port}");
    let registration_remote = format!("ws://{host}:{registration_port}");
    let sensory_bind = format!("{host}:{sensory_port}");
    let sensory_remote = format!("ws://{host}:{sensory_port}");
    let motor_bind = format!("{host}:{motor_port}");
    let motor_remote = format!("ws://{host}:{motor_port}");
    let viz_bind = format!("{host}:{viz_port}");
    let viz_remote = format!("ws://{host}:{viz_port}");

    let mut test_handler = FeagiAgentHandler::new_with_liveness_config(
        Box::new(DummyAuth {}),
        AgentLivenessConfig::default(),
    );
    test_handler
        .add_and_start_command_control_server(Box::new(
            FeagiWebSocketServerRouterProperties::new_with_remote(
                &registration_bind,
                &registration_remote,
            )
            .expect("failed to create websocket router properties"),
        ))
        .expect("failed to start websocket command/control router");
    test_handler.add_puller_server(Box::new(
        FeagiWebSocketServerPullerProperties::new_with_remote(&sensory_bind, &sensory_remote)
            .expect("failed to create websocket sensory puller properties"),
    ));
    test_handler.add_publisher_server(Box::new(
        FeagiWebSocketServerPublisherProperties::new(&motor_bind, &motor_remote)
            .expect("failed to create websocket motor publisher properties"),
    ));
    test_handler.add_publisher_server(Box::new(
        FeagiWebSocketServerPublisherProperties::new(&viz_bind, &viz_remote)
            .expect("failed to create websocket viz publisher properties"),
    ));
    let handler = Arc::new(Mutex::new(test_handler));
    state.agent_handler = Some(Arc::clone(&handler));

    let registration_endpoint = {
        let guard = handler.lock().unwrap();
        guard
            .get_command_control_server_info()
            .into_iter()
            .next()
            .expect("no command/control server available")
            .get_agent_endpoint()
    };

    let mut client = CommandControlAgent::new(
        registration_endpoint
            .try_create_boxed_client_requester_properties()
            .expect("failed to create requester properties"),
    );
    client.request_connect().expect("client connect failed");
    client
        .request_registration(
            AgentDescriptor::new("neuraville", "transition-rt-agent", 1)
                .expect("descriptor creation failed"),
            AuthToken::new([0u8; 32]),
            vec![
                AgentCapabilities::SendSensorData,
                AgentCapabilities::ReceiveMotorData,
            ],
        )
        .expect("registration request failed");

    let (session_id_b64, sensory_endpoint) =
        wait_for_registered_agent(&handler, &mut client, Duration::from_secs(5));
    assert_eq!(
        handler.lock().unwrap().get_all_registered_agents().len(),
        1,
        "expected an active registered agent before genome load"
    );

    runtime_service
        .register_motor_subscriptions(&session_id_b64, vec!["b21vdAUAAAA=".to_string()], 10.0)
        .await
        .expect("failed to seed motor subscriptions");
    runtime_service
        .register_visualization_subscriptions(&session_id_b64, 10.0)
        .await
        .expect("failed to seed visualization subscriptions");

    let pusher_props = sensory_endpoint
        .try_create_boxed_client_pusher_properties()
        .expect("failed to create sensory pusher properties");
    let mut sensory_pusher = pusher_props.as_boxed_client_pusher();
    sensory_pusher
        .request_connect()
        .expect("sensory pusher connect failed");
    let pre_payload: FeagiByteContainer = FeagiMessage::HeartBeat.into();
    sensory_pusher
        .publish_data(pre_payload.get_byte_ref())
        .expect("failed to publish pre-load sensory payload");
    assert!(
        wait_for_sensory_data(&handler, Duration::from_secs(2)),
        "expected sensory data to be consumed before genome transition"
    );

    let bad_genome_value = json!({"invalid": "payload"});
    let transition_result =
        post_upload(ApiStateExtract(state.clone()), ApiJson(bad_genome_value)).await;
    assert!(
        transition_result.is_err(),
        "expected malformed genome upload to fail"
    );

    assert_eq!(
        handler.lock().unwrap().get_all_registered_agents().len(),
        0,
        "agent list should be empty after genome transition"
    );
    assert!(
        tracker.motor_subscriptions.lock().unwrap().is_empty(),
        "motor subscriptions should be empty after genome transition"
    );
    assert!(
        tracker
            .visualization_subscriptions
            .lock()
            .unwrap()
            .is_empty(),
        "visualization subscriptions should be empty after genome transition"
    );

    let post_payload: FeagiByteContainer = FeagiMessage::HeartBeat.into();
    let _ = sensory_pusher.publish_data(post_payload.get_byte_ref());
    assert!(
        !wait_for_sensory_data(&handler, Duration::from_millis(500)),
        "sensory data must not be consumed after genome transition before re-registration"
    );

    let mut reconnected_client = CommandControlAgent::new(
        registration_endpoint
            .try_create_boxed_client_requester_properties()
            .expect("failed to create requester properties for reconnect"),
    );
    reconnected_client
        .request_connect()
        .expect("reconnect client connect failed");
    reconnected_client
        .request_registration(
            AgentDescriptor::new("neuraville", "transition-rt-agent", 1)
                .expect("descriptor creation failed on reconnect"),
            AuthToken::new([0u8; 32]),
            vec![
                AgentCapabilities::SendSensorData,
                AgentCapabilities::ReceiveMotorData,
            ],
        )
        .expect("reconnect registration request failed");
    let (_new_session, new_sensory_endpoint) =
        wait_for_registered_agent(&handler, &mut reconnected_client, Duration::from_secs(5));

    let new_pusher_props = new_sensory_endpoint
        .try_create_boxed_client_pusher_properties()
        .expect("failed to create new sensory pusher properties");
    let mut new_sensory_pusher = new_pusher_props.as_boxed_client_pusher();
    new_sensory_pusher
        .request_connect()
        .expect("new sensory pusher connect failed");
    let rereg_payload: FeagiByteContainer = FeagiMessage::HeartBeat.into();
    new_sensory_pusher
        .publish_data(rereg_payload.get_byte_ref())
        .expect("failed to publish sensory payload after re-registration");
    assert!(
        wait_for_sensory_data(&handler, Duration::from_secs(2)),
        "sensory data should be consumed again after re-registration"
    );
}

// ============================================================================
// CORTICAL AREA TESTS
// ============================================================================

#[tokio::test]
async fn test_create_cortical_area_success() {
    let app = create_test_server().await;

    let create_request = json!({
        "cortical_id": "iinf",
        "cortical_type": "IPU",
        "device_count": 1,
        "coordinates_3d": [0, 0, 0],
        "data_type_configs_by_subunit": {
            "0": 0
        },
        "neurons_per_voxel": 1
    });

    let (status, response) = request_json(
        app,
        "POST",
        "/v1/cortical_area/cortical_area",
        Some(create_request),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "response: {}", response);
    assert!(response.get("cortical_id").is_some());
}

#[tokio::test]
async fn test_create_cortical_area_invalid_id() {
    let app = create_test_server().await;

    // Invalid ID (not 6 characters)
    let create_request = json!({
        "cortical_id": "invalid",
        "cortical_type": "IPU",
        "device_count": 1,
        "coordinates_3d": [0, 0, 0],
        "data_type_configs_by_subunit": {
            "0": 0
        },
        "neurons_per_voxel": 1
    });

    let (status, _response) = request_json(
        app,
        "POST",
        "/v1/cortical_area/cortical_area",
        Some(create_request),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_get_cortical_area_not_found() {
    let app = create_test_server().await;

    let (status, response) = request_json(
        app,
        "GET",
        "/v1/connectome/area_details?area_ids=notfnd",
        None,
    )
    .await;

    assert_eq!(status, StatusCode::OK, "response: {}", response);
    assert!(response.as_object().map(|o| o.is_empty()).unwrap_or(false));
}

#[tokio::test]
async fn test_list_cortical_areas_empty() {
    let app = create_test_server().await;

    let (status, response) =
        request_json(app, "GET", "/v1/cortical_area/cortical_area_id_list", None).await;

    assert_eq!(status, StatusCode::OK);
    let cortical_ids = response
        .get("cortical_ids")
        .and_then(|v| v.as_array())
        .expect("Expected cortical_ids array");
    assert!(cortical_ids.is_empty());
}

#[tokio::test]
async fn test_create_and_get_cortical_area() {
    let app = create_test_server().await;

    // Create
    let create_request = json!({
        "cortical_id": "iinf",
        "cortical_type": "IPU",
        "device_count": 1,
        "coordinates_3d": [0, 0, 0],
        "data_type_configs_by_subunit": {
            "0": 0
        },
        "neurons_per_voxel": 1
    });

    let (status, response) = request_json(
        app,
        "POST",
        "/v1/cortical_area/cortical_area",
        Some(create_request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let created_id = response
        .get("cortical_id")
        .and_then(|v| v.as_str())
        .expect("Expected cortical_id in response")
        .to_string();

    // Get - need to recreate app because oneshot consumes it
    let app2 = create_test_server().await;
    let (status2, response2) = request_json(
        app2,
        "GET",
        &format!("/v1/connectome/area_details?area_ids={}", created_id),
        None,
    )
    .await;

    // Fresh manager: created area not present
    assert_eq!(status2, StatusCode::OK);
    assert!(response2.as_object().map(|o| o.is_empty()).unwrap_or(false));
}

#[tokio::test]
async fn test_io_dev_count_scales_x_and_per_device_stays_independent() {
    let state = build_test_state();
    let cortical_id = general_purpose::STANDARD.encode(*b"cDIMTEST");
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "io-dim-test".to_string(),
            dimensions: (1, 1, 1),
            position: (0, 0, 0),
            area_type: "Custom".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("failed creating test area");

    state
        .genome_service
        .update_cortical_area(
            &cortical_id,
            HashMap::from([
                ("dev_count".to_string(), json!(3)),
                (
                    "cortical_dimensions_per_device".to_string(),
                    json!([4, 5, 7]),
                ),
            ]),
        )
        .await
        .expect("failed seeding per-device baseline");

    let updated_float_dev_count = state
        .genome_service
        .update_cortical_area(
            &cortical_id,
            HashMap::from([("dev_count".to_string(), json!(2.0))]),
        )
        .await
        .expect("failed updating float dev_count");
    assert_eq!(
        updated_float_dev_count.dimensions,
        (8, 5, 7),
        "float dev_count values should be parsed and scale only X"
    );
    assert_eq!(
        updated_float_dev_count.cortical_dimensions_per_device,
        Some((4, 5, 7)),
        "float dev_count updates must not change per-device dimensions"
    );

    let updated_dev_count = state
        .genome_service
        .update_cortical_area(
            &cortical_id,
            HashMap::from([
                ("dev_count".to_string(), json!(5)),
                ("cortical_dimensions".to_string(), json!([12, 5, 7])),
            ]),
        )
        .await
        .expect("failed updating dev_count");
    assert_eq!(
        updated_dev_count.dimensions,
        (20, 5, 7),
        "dev_count must scale only X from per-device dimensions"
    );
    assert_eq!(
        updated_dev_count.cortical_dimensions_per_device,
        Some((4, 5, 7)),
        "changing dev_count must not rewrite per-device dimensions"
    );

    let updated_per_device = state
        .genome_service
        .update_cortical_area(
            &cortical_id,
            HashMap::from([(
                "cortical_dimensions_per_device".to_string(),
                json!([6, 5, 7]),
            )]),
        )
        .await
        .expect("failed updating per-device dimensions");
    assert_eq!(
        updated_per_device.dimensions,
        (30, 5, 7),
        "per-device update must preserve Y/Z and apply dev_count on X only"
    );
    assert_eq!(
        updated_per_device.dev_count,
        Some(5),
        "per-device update must not change dev_count"
    );
    assert_eq!(
        updated_per_device.cortical_dimensions_per_device,
        Some((6, 5, 7)),
        "per-device dimensions should be stored and returned verbatim"
    );
}

#[tokio::test]
async fn test_registration_dimensions_replace_stale_per_device_depth() {
    let state = build_test_state();
    let cortical_id = general_purpose::STANDARD.encode(*b"cREGZ001");
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "servo-encoder-stale-z".to_string(),
            dimensions: (6, 1, 10),
            position: (0, 0, 0),
            area_type: "sensory".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(HashMap::from([
                ("dev_count".to_string(), json!(6)),
                (
                    "cortical_dimensions_per_device".to_string(),
                    json!([1, 1, 10]),
                ),
            ])),
        }])
        .await
        .expect("failed creating stale servo encoder area");

    let updated = state
        .genome_service
        .update_cortical_area(
            &cortical_id,
            HashMap::from([
                ("dimensions".to_string(), json!([6, 1, 20])),
                ("dev_count".to_string(), json!(6)),
                (
                    "cortical_dimensions_per_device".to_string(),
                    json!([1, 1, 20]),
                ),
            ]),
        )
        .await
        .expect("failed applying registration dimensions");
    assert_eq!(
        updated.dimensions,
        (6, 1, 20),
        "registration z-depth must replace leftover genome per-device depth"
    );
    assert_eq!(
        updated.cortical_dimensions_per_device,
        Some((1, 1, 20)),
        "registration must persist the new per-device depth"
    );
    assert_eq!(updated.dev_count, Some(6));
}

#[tokio::test]
async fn test_delete_multi_cortical_area_success() {
    let state = build_test_state();

    let area_1 = general_purpose::STANDARD.encode(*b"cMDLT001");
    let area_2 = general_purpose::STANDARD.encode(*b"cMDLT002");

    let create_params_1 = CreateCorticalAreaParams {
        cortical_id: area_1.clone(),
        name: "multi-delete-area-1".to_string(),
        dimensions: (1, 1, 1),
        position: (0, 0, 0),
        area_type: "Custom".to_string(),
        visible: None,
        sub_group: None,
        neurons_per_voxel: None,
        postsynaptic_current: None,
        plasticity_constant: None,
        degeneration: None,
        psp_uniform_distribution: None,
        firing_threshold_increment: None,
        firing_threshold_limit: None,
        consecutive_fire_count: None,
        snooze_period: None,
        refractory_period: None,
        leak_coefficient: None,
        leak_variability: None,
        neuron_constant_leak: None,
        burst_engine_active: None,
        properties: None,
    };
    let create_params_2 = CreateCorticalAreaParams {
        cortical_id: area_2.clone(),
        name: "multi-delete-area-2".to_string(),
        dimensions: (1, 1, 1),
        position: (1, 0, 0),
        area_type: "Custom".to_string(),
        visible: None,
        sub_group: None,
        neurons_per_voxel: None,
        postsynaptic_current: None,
        plasticity_constant: None,
        degeneration: None,
        psp_uniform_distribution: None,
        firing_threshold_increment: None,
        firing_threshold_limit: None,
        consecutive_fire_count: None,
        snooze_period: None,
        refractory_period: None,
        leak_coefficient: None,
        leak_variability: None,
        neuron_constant_leak: None,
        burst_engine_active: None,
        properties: None,
    };

    state
        .connectome_service
        .create_cortical_area(create_params_1)
        .await
        .expect("Failed to create first cortical area for multi-delete test");
    state
        .connectome_service
        .create_cortical_area(create_params_2)
        .await
        .expect("Failed to create second cortical area for multi-delete test");

    let response = delete_multi_cortical_area(
        ApiStateExtract(state.clone()),
        ApiJson(vec![area_1.clone(), area_2.clone()]),
    )
    .await
    .expect("Multi-delete endpoint should succeed");

    let body = response.0;
    assert_eq!(
        body.get("message").map(String::as_str),
        Some("Deleted 2 cortical areas")
    );

    let area_1_exists = state
        .connectome_service
        .cortical_area_exists(&area_1)
        .await
        .expect("Failed to check first cortical area existence");
    let area_2_exists = state
        .connectome_service
        .cortical_area_exists(&area_2)
        .await
        .expect("Failed to check second cortical area existence");

    assert!(!area_1_exists);
    assert!(!area_2_exists);
}

// ============================================================================
// GENOME TESTS
// ============================================================================

#[tokio::test]
async fn test_genome_validate_minimal() {
    let app = create_test_server().await;

    // Smallest genome the loader accepts: the evolutionary crate's minimal template.
    let genome = feagi_evolutionary::templates::create_minimal_genome(
        "contract_test".to_string(),
        "Contract Test".to_string(),
    );
    let genome_json = feagi_evolutionary::save_genome_to_json(&genome).expect("serialize genome");
    let body: serde_json::Value = serde_json::from_str(&genome_json).unwrap();

    // The request body is the genome itself.
    let (status, response) = request_json(app, "POST", "/v1/genome/validate", Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(response["valid"].is_boolean());
    assert!(response["errors"].is_array());
    assert!(response["warnings"].is_array());
    assert!(response["warnings_total"].is_number());
}

#[tokio::test]
async fn test_genome_validate_rejects_non_genome() {
    let app = create_test_server().await;
    let (status, _) = request_json(
        app,
        "POST",
        "/v1/genome/validate",
        Some(json!({ "genome_json": "not a genome" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ============================================================================
// ERROR FORMAT TESTS
// ============================================================================

/// Build a multipart/form-data body with field `file`.
fn multipart_file_body(boundary: &str, file_name: &str, file_bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(file_bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[tokio::test]
async fn test_connectome_upload_accepts_payload_larger_than_axum_default_body_limit() {
    let app = create_test_server().await;
    let boundary = "----FEAGIConnectomeBoundary";
    let oversized = vec![0u8; (2 * 1024 * 1024) + 1];
    let request = Request::builder()
        .uri("/v1/connectome/upload")
        .method("POST")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(multipart_file_body(
            boundary,
            "oversize.connectome",
            &oversized,
        )))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_text = String::from_utf8_lossy(&body_bytes);

    assert_ne!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "multipart connectome upload must not fail while buffering the body: {body_text}"
    );
    assert!(
        !body_text.contains("Invalid multipart upload"),
        "Axum default 2 MiB limit must not reject connectome multipart: status={status} body={body_text}"
    );
}

/// A brain whose genome has a blocking validator error (leak is a fraction, 150 is not)
/// is saved and resumes in degraded mode: the upload answers 200 and `genome_validity`
/// reads false.
#[tokio::test]
async fn test_connectome_upload_with_blocking_genome_error_imports_in_degraded_mode() {
    use feagi_npu_neural::types::connectome::{
        ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
        SerializableSynapseArray,
    };

    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let genome_json = json!({
        "genome_schema_version": 7,
        "genome_id": "degraded-brain",
        "genome_title": "degraded-brain",
        "genome_description": "",
        "version": "2.0",
        "blueprint": {
            "_power": {
                "cortical_name": "Power",
                "block_boundaries": [1, 1, 1],
                "relative_coordinate": [0, 0, 0],
                "cortical_type": "CORE",
                "leak_coefficient": 150
            }
        },
        "brain_regions": {},
        "neuron_morphologies": {},
        "physiology": { "simulation_timestep": 0.025, "max_age": 1 },
        "stats": { "innate_cortical_area_count": 1, "innate_neuron_count": 0, "innate_synapse_count": 0 },
        "signatures": { "genome": "0", "blueprint": "0", "physiology": "0" },
        "timestamp": 0.0
    })
    .to_string();
    let snapshot = ConnectomeSnapshot {
        version: feagi_npu_neural::types::connectome::CONNECTOME_SNAPSHOT_SCHEMA_VERSION,
        neurons: SerializableNeuronArray::default(),
        synapses: SerializableSynapseArray::default(),
        cortical_area_names: Default::default(),
        burst_count: 0,
        power_amount: 1.0,
        fire_ledger_window: 20,
        metadata: ConnectomeMetadata::default(),
        persist_mode: ConnectomePersistMode::Lite,
        genome_json: Some(genome_json),
        memory_area_ids: Vec::new(),
        learning_frozen_memory_areas: Vec::new(),
        learning_frozen_mappings: Vec::new(),
        plastic_mappings: Vec::new(),
        brain_region_ids: Vec::new(),
        long_term_memory_neurons: Vec::new(),
        long_term_memory_replay_frames: Vec::new(),
        lite_synapses: Vec::new(),
    }
    .to_lite_snapshot();
    let artifact = feagi_services::connectome::save_connectome_to_bytes(&snapshot)
        .expect("a brain with a blocking genome error must still be saved");

    let app = create_test_server().await;
    let boundary = "----FEAGIDegradedBoundary";
    let request = Request::builder()
        .uri("/v1/connectome/upload")
        .method("POST")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(multipart_file_body(
            boundary,
            "degraded.connectome",
            &artifact,
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();

    assert_eq!(
        status,
        StatusCode::OK,
        "degraded import must succeed: {}",
        String::from_utf8_lossy(&body_bytes)
    );
    assert_eq!(
        feagi_state_manager::StateManager::instance()
            .read()
            .get_core_state()
            .get_genome_validity(),
        Some(false)
    );
}

/// An import that fails after it began replacing the brain is rolled back. The previous
/// brain is live, so health reports it loaded (not Error), the validity flag is the previous
/// brain's, and the caller still gets the import's own error.
#[tokio::test]
async fn test_rolled_back_connectome_upload_keeps_health_loaded() {
    use feagi_npu_neural::types::connectome::{
        ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
        SerializableSynapseArray, CONNECTOME_SNAPSHOT_SCHEMA_VERSION,
    };
    use feagi_state_manager::{GenomeState, StateManager};

    let _genome_state = GENOME_STATE_LOCK.lock().await;
    let genome = |id: &str, regions: Value| {
        json!({
            "genome_schema_version": 7,
            "genome_id": id,
            "genome_title": id,
            "genome_description": "",
            "version": "2.0",
            "blueprint": {
                "_power": {
                    "cortical_name": "Power",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [0, 0, 0],
                    "cortical_type": "CORE"
                }
            },
            "brain_regions": regions,
            "neuron_morphologies": {},
            "physiology": { "simulation_timestep": 0.025, "max_age": 1 },
            "stats": { "innate_cortical_area_count": 1, "innate_neuron_count": 0, "innate_synapse_count": 0 },
            "signatures": { "genome": "0", "blueprint": "0", "physiology": "0" },
            "timestamp": 0.0
        })
        .to_string()
    };
    let artifact = |genome_json: String, mode: ConnectomePersistMode| {
        let snapshot = ConnectomeSnapshot {
            version: CONNECTOME_SNAPSHOT_SCHEMA_VERSION,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Lite,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        let snapshot = match mode {
            ConnectomePersistMode::Lite => snapshot.to_lite_snapshot(),
            ConnectomePersistMode::Full => ConnectomeSnapshot {
                persist_mode: ConnectomePersistMode::Full,
                ..snapshot
            },
        };
        feagi_services::connectome::save_connectome_to_bytes(&snapshot).expect("save artifact")
    };
    let upload = |app: axum::Router, bytes: Vec<u8>| async move {
        let boundary = "----FEAGIRollbackBoundary";
        let request = Request::builder()
            .uri("/v1/connectome/upload")
            .method("POST")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(multipart_file_body(
                boundary,
                "brain.connectome",
                &bytes,
            )))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&body).to_string())
    };

    let app = create_test_server().await;
    let (status, body) = upload(
        app.clone(),
        artifact(
            genome("previous-brain", json!({})),
            ConnectomePersistMode::Lite,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = StateManager::instance();
    assert_eq!(state.read().get_genome_state(), GenomeState::Loaded);
    let validity_before = state.read().get_core_state().get_genome_validity();

    // Two regions naming each other as parent: the full import rejects the hierarchy after it
    // has replaced the live areas.
    let cyclic = json!({
        "01a1a966-c1c3-7b53-8c89-4e91cabe3e92": {
            "title": "a", "parent_region_id": "01a1a966-c1c3-7b53-8c89-4e91cabe3e93", "cortical_areas": []
        },
        "01a1a966-c1c3-7b53-8c89-4e91cabe3e93": {
            "title": "b", "parent_region_id": "01a1a966-c1c3-7b53-8c89-4e91cabe3e92", "cortical_areas": []
        }
    });
    let (status, body) = upload(
        app,
        artifact(genome("cyclic-brain", cyclic), ConnectomePersistMode::Full),
    )
    .await;

    assert!(
        status.as_u16() >= 400,
        "the failing import still returns its error: {status} {body}"
    );
    assert_eq!(
        state.read().get_genome_state(),
        GenomeState::Loaded,
        "health must not report Error for a rolled-back import"
    );
    assert_eq!(
        state.read().get_core_state().get_genome_validity(),
        validity_before
    );
}

#[tokio::test]
async fn test_genome_upload_file_accepts_payload_larger_than_axum_default_body_limit() {
    let app = create_test_server().await;
    let boundary = "----FEAGIGenomeBoundary";
    let oversized = vec![b'{'; (2 * 1024 * 1024) + 1];
    let request = Request::builder()
        .uri("/v1/genome/upload/file")
        .method("POST")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(multipart_file_body(
            boundary,
            "oversize.genome",
            &oversized,
        )))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_text = String::from_utf8_lossy(&body_bytes);

    assert_ne!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "multipart genome upload must not fail while buffering the body: {body_text}"
    );
    assert!(
        !body_text.contains("Invalid multipart upload"),
        "Axum default 2 MiB limit must not reject genome multipart: status={status} body={body_text}"
    );
}

#[tokio::test]
async fn test_last_failed_mutation_records_failed_connectome_upload() {
    let app = create_test_server().await;
    let boundary = "----FEAGIConnectomeBoundary";
    let payload = b"not-a-valid-connectome";
    let upload = Request::builder()
        .uri("/v1/connectome/upload")
        .method("POST")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .header("content-length", payload.len().to_string())
        .body(Body::from(multipart_file_body(
            boundary,
            "bad.connectome",
            payload,
        )))
        .unwrap();

    let upload_response = app.clone().oneshot(upload).await.unwrap();
    assert!(
        upload_response.status().as_u16() >= 400,
        "invalid connectome must fail so last_failed_mutation has a record"
    );

    let (status, body) = request_json(app, "GET", "/v1/system/last_failed_mutation", None).await;
    assert_eq!(status, StatusCode::OK);
    let mutation = body
        .get("mutation")
        .expect("mutation field required")
        .as_object()
        .expect("mutation object expected after failed upload");
    assert_eq!(mutation["method"], "POST");
    assert_eq!(mutation["path"], "/v1/connectome/upload");
    assert!(mutation["status"].as_u64().unwrap() >= 400);
    assert!(
        mutation
            .get("content_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("multipart/form-data"),
        "content_type should capture multipart upload: {mutation:?}"
    );
}

#[tokio::test]
async fn test_error_format_consistency() {
    let app = create_test_server().await;

    // All error responses should have consistent format
    let (status, response) = request_json(
        app,
        "POST",
        "/v1/cortical_area/cortical_area",
        Some(json!({})),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Should have some error information
    assert!(response.is_object() || response.is_string());
}

#[test]
fn test_compilation() {
    // This test just ensures the code compiles
}

// ============================================================================
// GENOME CHANGE LEDGER TESTS
// ============================================================================

async fn seed_ledger_test_area(state: &ApiState, raw_id: &[u8; 8]) -> String {
    let cortical_id = general_purpose::STANDARD.encode(raw_id);
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: "ledger-area".to_string(),
            dimensions: (1, 1, 1),
            position: (0, 0, 0),
            area_type: "Custom".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("seed ledger test area");
    cortical_id
}

async fn request_json_as(
    app: axum::Router,
    method: &str,
    path: &str,
    agent_id: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(path)
        .method(method)
        .header("content-type", "application/json")
        .header("x-feagi-agent-id", agent_id)
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(json!(null)),
    )
}

#[tokio::test]
async fn test_genome_changes_record_http_caller_and_advance_health_sequence() {
    let state = build_test_state();
    let cortical_id = seed_ledger_test_area(&state, b"cLEDGER1").await;

    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_area/cortical_area",
        "member-a",
        json!({"cortical_id": cortical_id, "cortical_name": "renamed over http"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, page) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/changes?since=0",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let changes = page["changes"].as_array().expect("changes array");
    assert_eq!(changes.len(), 2, "seed create plus the HTTP update");
    assert!(changes[0].get("agent_id").is_none(), "seed had no caller");
    let update = &changes[1];
    assert_eq!(update["agent_id"], "member-a");
    assert_eq!(update["origin"], "local");
    assert_eq!(update["operation"]["kind"], "update_cortical_area");
    assert_eq!(update["operation"]["cortical_id"], cortical_id.as_str());
    assert_eq!(update["targets"][0]["kind"], "cortical_area");
    assert!(update["before"].is_object() && update["after"].is_object());

    let (_, health) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/system/health_check",
        None,
    )
    .await;
    assert_eq!(health["genome_change_sequence"], page["latest_sequence"]);

    let since = update["sequence"].as_u64().expect("sequence");
    let (_, empty) = request_json(
        create_http_server(state),
        "GET",
        &format!("/v1/genome/changes?since={since}"),
        None,
    )
    .await;
    assert!(empty["changes"].as_array().expect("array").is_empty());
}

#[tokio::test]
async fn test_genome_changes_reject_invalid_agent_header_and_limit() {
    let state = build_test_state();
    let too_long = "a".repeat(
        state
            .change_ledger
            .as_ref()
            .expect("ledger")
            .config()
            .agent_id_max_length
            + 1,
    );
    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_area/cortical_area",
        &too_long,
        json!({"cortical_id": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = request_json(
        create_http_server(state),
        "GET",
        "/v1/genome/changes?since=0&limit=0",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_genome_change_applies_once_on_peer_instance() {
    let source = build_test_state();
    let peer = build_test_state();
    let cortical_id = seed_ledger_test_area(&source, b"cLEDGER2").await;
    seed_ledger_test_area(&peer, b"cLEDGER2").await;

    let (status, _) = request_json_as(
        create_http_server(source.clone()),
        "PUT",
        "/v1/cortical_area/cortical_area",
        "member-a",
        json!({"cortical_id": cortical_id, "cortical_name": "from source"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, page) = request_json(
        create_http_server(source),
        "GET",
        "/v1/genome/changes?since=1",
        None,
    )
    .await;
    let change = page["changes"][0].clone();

    let (status, applied) = request_json(
        create_http_server(peer.clone()),
        "POST",
        "/v1/genome/changes/apply",
        Some(change.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(applied["status"], "applied");

    let (status, again) = request_json(
        create_http_server(peer.clone()),
        "POST",
        "/v1/genome/changes/apply",
        Some(change.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["status"], "already_applied");

    let area = peer
        .connectome_service
        .get_cortical_area(&cortical_id)
        .await
        .expect("area on peer");
    assert_eq!(area.name, "from source");
    let recorded = peer
        .change_ledger
        .as_ref()
        .expect("ledger")
        .find(change["change_id"].as_str().expect("change id"))
        .expect("recorded on peer");
    assert_eq!(recorded.agent_id.as_deref(), Some("member-a"));
    assert_eq!(
        serde_json::to_value(recorded.origin).expect("origin"),
        json!("replayed")
    );
}

#[tokio::test]
async fn test_genome_change_apply_rejects_markers_and_missing_targets() {
    let state = build_test_state();
    let marker = json!({
        "change_id": "marker-1",
        "group_id": "marker-1",
        "timestamp_ms": 0,
        "operation": {"kind": "connectome_reset"}
    });
    let (status, _) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/genome/changes/apply",
        Some(marker),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let missing = json!({
        "change_id": "missing-1",
        "group_id": "missing-1",
        "timestamp_ms": 0,
        "operation": {"kind": "delete_brain_region", "region_id": "no-such-region"}
    });
    let (status, _) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/genome/changes/apply",
        Some(missing),
    )
    .await;
    assert!(
        status.is_client_error(),
        "missing target must be rejected, got {status}"
    );
    assert!(!state
        .change_ledger
        .as_ref()
        .expect("ledger")
        .contains_change_id("missing-1"));
}

#[tokio::test]
async fn test_genome_changes_not_enabled_without_ledger() {
    let mut state = build_test_state();
    state.change_ledger = None;
    let (status, _) = request_json(
        create_http_server(state),
        "GET",
        "/v1/genome/changes?since=0",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}

/// `POST /v1/cortical_area/custom_cortical_area` without a PSP value: a memory area is created
/// with uniform PSP (the type default), a custom area with divided PSP.
#[tokio::test]
async fn test_create_area_without_psp_value_uses_type_default() {
    let state = build_test_state();
    let root_id = "550e8400-e29b-41d4-a716-446655440010";
    let region_id = "550e8400-e29b-41d4-a716-446655440011";
    for (id, name, parent) in [
        (root_id, "root", None),
        (region_id, "circuit", Some(root_id)),
    ] {
        state
            .connectome_service
            .create_brain_region(CreateBrainRegionParams {
                region_id: id.to_string(),
                name: name.to_string(),
                region_type: "Custom".to_string(),
                parent_id: parent.map(str::to_string),
                properties: None,
            })
            .await
            .expect("region");
    }
    let create = |name: &str, sub_group: Option<&str>| {
        let state = state.clone();
        let mut body = json!({
            "cortical_name": name,
            "cortical_dimensions": [1, 1, 1],
            "coordinates_3d": [0, 0, 0],
            "brain_region_id": region_id,
        });
        if let Some(group) = sub_group {
            body["sub_group_id"] = json!(group);
        }
        async move {
            let (status, body) = request_json(
                create_http_server(state),
                "POST",
                "/v1/cortical_area/custom_cortical_area",
                Some(body),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["cortical_id"]
                .as_str()
                .expect("cortical_id")
                .to_string()
        }
    };
    let memory_id = create("psp_default_mem", Some("MEMORY")).await;
    let custom_id = create("psp_default_cus", None).await;
    let memory = state
        .connectome_service
        .get_cortical_area(&memory_id)
        .await
        .expect("memory area");
    let custom = state
        .connectome_service
        .get_cortical_area(&custom_id)
        .await
        .expect("custom area");
    assert!(
        memory.psp_uniform_distribution,
        "memory area default is uniform PSP"
    );
    assert!(
        !custom.psp_uniform_distribution,
        "custom area default is divided PSP"
    );
}

#[tokio::test]
async fn test_clone_replicates_stored_neural_parameters() {
    let state = build_test_state();
    let root_id = "550e8400-e29b-41d4-a716-446655440000";
    let region_id = "550e8400-e29b-41d4-a716-446655440001";
    state
        .connectome_service
        .create_brain_region(CreateBrainRegionParams {
            region_id: root_id.to_string(),
            name: "root".to_string(),
            region_type: "Custom".to_string(),
            parent_id: None,
            properties: None,
        })
        .await
        .expect("root region");
    state
        .connectome_service
        .create_brain_region(CreateBrainRegionParams {
            region_id: region_id.to_string(),
            name: "circuit".to_string(),
            region_type: "Custom".to_string(),
            parent_id: Some(root_id.to_string()),
            properties: None,
        })
        .await
        .expect("circuit region");

    let source_id = general_purpose::STANDARD.encode(b"csource1");
    let mut properties = HashMap::new();
    properties.insert("parent_region_id".to_string(), json!(region_id));
    properties.insert("coordinate_2d".to_string(), json!([10, 20]));
    properties.insert("2d_coordinate".to_string(), json!([10, 20]));
    properties.insert("relative_coordinate".to_string(), json!([100, 0, 0]));
    properties.insert("visible".to_string(), json!(false));
    properties.insert("sub_group".to_string(), json!("assoc"));
    properties.insert("cortical_group".to_string(), json!("CUSTOM"));
    properties.insert("group_id".to_string(), json!("g1"));
    properties.insert("sub_group_id".to_string(), json!("sg1"));
    properties.insert("neurons_per_voxel".to_string(), json!(3));
    properties.insert("postsynaptic_current".to_string(), json!(1.25));
    properties.insert("postsynaptic_current_max".to_string(), json!(42.0));
    properties.insert("plasticity_constant".to_string(), json!(0.4));
    properties.insert("degeneration".to_string(), json!(0.15));
    properties.insert("psp_uniform_distribution".to_string(), json!(true));
    properties.insert("mp_driven_psp".to_string(), json!(true));
    properties.insert("firing_threshold".to_string(), json!(2.5));
    properties.insert("firing_threshold_increment_x".to_string(), json!(0.1));
    properties.insert("firing_threshold_increment_y".to_string(), json!(0.2));
    properties.insert("firing_threshold_increment_z".to_string(), json!(0.3));
    properties.insert("firing_threshold_limit".to_string(), json!(9.0));
    properties.insert("consecutive_fire_limit".to_string(), json!(4));
    properties.insert("snooze_period".to_string(), json!(5));
    properties.insert("refractory_period".to_string(), json!(2));
    properties.insert("leak_coefficient".to_string(), json!(0.25));
    properties.insert("leak_variability".to_string(), json!(0.05));
    properties.insert("mp_charge_accumulation".to_string(), json!(true));
    properties.insert("neuron_excitability".to_string(), json!(7.0));
    properties.insert("burst_engine_active".to_string(), json!(true));
    properties.insert("init_lifespan".to_string(), json!(9));
    properties.insert("lifespan_growth_rate".to_string(), json!(1.5));
    properties.insert("longterm_mem_threshold".to_string(), json!(6));
    properties.insert("synapse_attractivity".to_string(), json!(77.0));
    properties.insert("cortical_mapping_dst".to_string(), json!({}));

    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: source_id.clone(),
            name: "source-area".to_string(),
            dimensions: (2, 3, 1),
            position: (100, 0, 0),
            area_type: "Custom".to_string(),
            visible: Some(false),
            sub_group: Some("assoc".to_string()),
            neurons_per_voxel: Some(3),
            postsynaptic_current: Some(1.25),
            plasticity_constant: Some(0.4),
            degeneration: Some(0.15),
            psp_uniform_distribution: Some(true),
            firing_threshold_increment: None,
            firing_threshold_limit: Some(9.0),
            consecutive_fire_count: Some(4),
            snooze_period: Some(5),
            refractory_period: Some(2),
            leak_coefficient: Some(0.25),
            leak_variability: Some(0.05),
            neuron_constant_leak: None,
            burst_engine_active: Some(true),
            properties: Some(properties),
        }])
        .await
        .expect("create source area");

    let response = feagi_api::endpoints::cortical_area::post_clone(
        ApiStateExtract(state.clone()),
        ApiJson(
            feagi_api::endpoints::cortical_area::CloneCorticalAreaRequest {
                source_area_id: source_id.clone(),
                new_name: "cloned-area".to_string(),
                coordinates_3d: [200, 0, 0],
                coordinates_2d: [40, 50],
                parent_region_id: Some(region_id.to_string()),
                clone_cortical_mapping: false,
            },
        ),
    )
    .await
    .expect("clone cortical area");
    let new_area_id = response.0.get("new_area_id").expect("new area id").clone();

    let source = state
        .connectome_service
        .get_cortical_area(&source_id)
        .await
        .expect("source area");
    let cloned = state
        .connectome_service
        .get_cortical_area(&new_area_id)
        .await
        .expect("cloned area");

    assert_eq!(cloned.name, "cloned-area");
    assert_eq!(cloned.dimensions, source.dimensions);
    assert_eq!(cloned.position, (200, 0, 0));
    assert_eq!(cloned.visible, source.visible);
    assert_eq!(cloned.sub_group, source.sub_group);
    assert_eq!(cloned.neurons_per_voxel, source.neurons_per_voxel);
    assert_eq!(cloned.postsynaptic_current, source.postsynaptic_current);
    assert_eq!(
        cloned.postsynaptic_current_max,
        source.postsynaptic_current_max
    );
    assert_eq!(cloned.plasticity_constant, source.plasticity_constant);
    assert_eq!(cloned.degeneration, source.degeneration);
    assert_eq!(
        cloned.psp_uniform_distribution,
        source.psp_uniform_distribution
    );
    assert_eq!(cloned.mp_driven_psp, source.mp_driven_psp);
    assert_eq!(cloned.firing_threshold, source.firing_threshold);
    assert_eq!(
        cloned.firing_threshold_increment,
        source.firing_threshold_increment
    );
    assert_eq!(cloned.firing_threshold_limit, source.firing_threshold_limit);
    assert_eq!(cloned.consecutive_fire_count, source.consecutive_fire_count);
    assert_eq!(cloned.snooze_period, source.snooze_period);
    assert_eq!(cloned.refractory_period, source.refractory_period);
    assert_eq!(cloned.leak_coefficient, source.leak_coefficient);
    assert_eq!(cloned.leak_variability, source.leak_variability);
    assert_eq!(cloned.mp_charge_accumulation, source.mp_charge_accumulation);
    assert_eq!(cloned.neuron_excitability, source.neuron_excitability);
    assert_eq!(cloned.burst_engine_active, source.burst_engine_active);
    assert_eq!(cloned.init_lifespan, source.init_lifespan);
    assert_eq!(cloned.lifespan_growth_rate, source.lifespan_growth_rate);
    assert_eq!(cloned.longterm_mem_threshold, source.longterm_mem_threshold);

    let cloned_raw = state
        .connectome_service
        .get_cortical_area_properties(&new_area_id)
        .await
        .expect("cloned raw properties");
    assert_eq!(cloned_raw.get("synapse_attractivity"), Some(&json!(77.0)));
    assert_eq!(cloned_raw.get("cortical_group"), Some(&json!("CUSTOM")));
    assert_eq!(cloned_raw.get("group_id"), Some(&json!("g1")));
    assert_eq!(cloned_raw.get("sub_group_id"), Some(&json!("sg1")));
    assert_eq!(cloned_raw.get("coordinate_2d"), Some(&json!([40, 50])));
    assert_eq!(cloned_raw.get("2d_coordinate"), Some(&json!([40, 50])));
    assert_eq!(
        cloned_raw.get("relative_coordinate"),
        Some(&json!([200, 0, 0]))
    );
    assert!(
        cloned_raw
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .map(|map| map.is_empty())
            .unwrap_or(true),
        "mappings are reapplied separately, not copied as a stale destination map"
    );
}

#[tokio::test]
async fn test_saved_genome_carries_change_history() {
    let state = build_test_state();
    let cortical_id = seed_ledger_test_area(&state, b"cLEDGER3").await;
    let saved = state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save");
    let saved: Value = serde_json::from_str(&saved).expect("saved JSON");
    let history = saved["change_history"].as_array().expect("history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["operation"]["kind"], "create_cortical_areas");
    assert_eq!(history[0]["targets"][0]["id"], cortical_id.as_str());
}

/// `sensory_hold_last_frame` is readable through the cortical area property routes,
/// writable through PUT as a metadata change, and persisted in the saved genome.
#[tokio::test]
async fn test_sensory_hold_last_frame_put_get_and_save() {
    use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
    use feagi_structures::genomic::SensoryCorticalUnit;

    let state = build_test_state();
    let imu_id = SensoryCorticalUnit::RawIMU
        .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16))
        .as_base_64();
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: imu_id.clone(),
            name: "imu".to_string(),
            dimensions: (1, 1, 4),
            position: (0, 0, 0),
            area_type: "sensory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: None,
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }])
        .await
        .expect("create IMU area");

    // Template default for a scalar IMU input: hold on, even with no stored property.
    let (status, props) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/cortical_area/cortical_area_properties",
        Some(json!({"cortical_id": imu_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(props["sensory_hold_last_frame"], json!(true));

    let (status, _) = request_json(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_area/cortical_area",
        Some(json!({"cortical_id": imu_id, "sensory_hold_last_frame": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, props) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/cortical_area/cortical_area_properties",
        Some(json!({"cortical_id": imu_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(props["sensory_hold_last_frame"], json!(false));

    let (status, geometry) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/cortical_area/cortical_area/geometry",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(geometry[&imu_id]["sensory_hold_last_frame"], json!(false));

    // Persisted in the flat genome (`snhold-b`) so it survives save/load.
    let saved = state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save");
    let saved: Value = serde_json::from_str(&saved).expect("saved JSON");
    let blueprint = saved["blueprint"].as_object().expect("flat blueprint");
    let hold_entry = blueprint
        .iter()
        .find(|(key, _)| key.ends_with("-snhold-b") && key.contains(&imu_id))
        .map(|(_, value)| value.clone());
    assert_eq!(hold_entry, Some(json!(false)));
}

// ---- simulation_timestep: physiology stores + applies live; burst_engine/config stores too ----

/// Tests share one process-wide mock frequency cell, so they run under this lock.
/// Async mutex so the guard can stay held across `.await` without blocking a worker.
static TIMESTEP_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn mock_applied_frequency_hz() -> f64 {
    f64::from_bits(MOCK_RUNTIME_FREQUENCY_BITS.load(Ordering::SeqCst))
}

async fn stored_timestep(state: &ApiState) -> f64 {
    // Read the way a save/export does.
    let json = state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save genome");
    let value: Value = serde_json::from_str(&json).expect("genome json");
    value["physiology"]["simulation_timestep"]
        .as_f64()
        .expect("physiology.simulation_timestep in saved genome")
}

#[tokio::test]
async fn test_physiology_timestep_is_stored_and_applied_live() {
    let _guard = TIMESTEP_TEST_LOCK.lock().await;
    let state = build_test_state();
    MOCK_RUNTIME_FREQUENCY_BITS.store(0, Ordering::SeqCst);
    let before = state
        .genome_service
        .get_genome_info()
        .await
        .map(|i| i.simulation_timestep)
        .unwrap_or(0.0);
    assert!((before - 0.0125).abs() > 1e-9);

    let (status, body) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/physiology/",
        "t",
        json!({"physiology": {"simulation_timestep": 0.0125}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], json!(true));
    assert_eq!(body["updated"]["simulation_timestep"], json!(0.0125));
    // Running rate follows.
    assert!((mock_applied_frequency_hz() - 80.0).abs() < 1e-9);
    // Stored genome follows, and a save/export carries it.
    assert!((stored_timestep(&state).await - 0.0125).abs() < 1e-12);
    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/download",
        "t",
        json!(null),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// With no genome loaded, download is a typed 409 (`no_genome_loaded`), not an opaque 500.
#[tokio::test]
async fn test_genome_download_without_loaded_genome_is_typed_409() {
    let state = build_test_state();
    state
        .genome_service
        .reset_connectome()
        .await
        .expect("reset clears the stored genome");
    let (status, body) = request_json_as(
        create_http_server(state.clone()),
        "GET",
        "/v1/genome/download",
        "t",
        json!(null),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error_code"], json!("no_genome_loaded"), "{body}");
}

#[tokio::test]
async fn test_burst_engine_config_stores_timestep_and_reloads() {
    let _guard = TIMESTEP_TEST_LOCK.lock().await;
    let state = build_test_state();
    MOCK_RUNTIME_FREQUENCY_BITS.store(0, Ordering::SeqCst);
    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/physiology/",
        "t",
        json!({"physiology": {"simulation_timestep": 0.0125}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stored_before = stored_timestep(&state).await;
    assert!((stored_before - 0.0125).abs() < 1e-12);

    let (status, body) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/burst_engine/config",
        "t",
        json!({"burst_frequency_hz": 40.0}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!((mock_applied_frequency_hz() - 40.0).abs() < 1e-9);
    // Stored: a save/export carries 1/40 s, and the info a reload applies matches.
    assert!((stored_timestep(&state).await - 0.025).abs() < 1e-12);
    let info = state.genome_service.get_genome_info().await.expect("info");
    assert!((info.simulation_timestep - 0.025).abs() < 1e-12);

    // A non-positive rate is rejected and changes nothing.
    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "PUT",
        "/v1/burst_engine/config",
        "t",
        json!({"burst_frequency_hz": 0.0}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!((stored_timestep(&state).await - 0.025).abs() < 1e-12);
}

#[tokio::test]
async fn test_physiology_timestep_rejects_invalid_values() {
    let _guard = TIMESTEP_TEST_LOCK.lock().await;
    let state = build_test_state();
    let stored_before = stored_timestep(&state).await;
    for bad in [json!(0.0), json!(-0.01), json!("fast"), json!(1e-320)] {
        MOCK_RUNTIME_FREQUENCY_BITS.store(0, Ordering::SeqCst);
        let (status, body) = request_json_as(
            create_http_server(state.clone()),
            "PUT",
            "/v1/physiology/",
            "t",
            json!({"physiology": {"simulation_timestep": bad}}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "value {bad}: {body}");
        assert_eq!(mock_applied_frequency_hz(), 0.0, "rate changed for {bad}");
        assert!((stored_timestep(&state).await - stored_before).abs() < 1e-15);
    }
    // The burst_engine POST route shares the validation.
    let (status, _) = request_json_as(
        create_http_server(state.clone()),
        "POST",
        "/v1/burst_engine/simulation_timestep",
        "t",
        json!({"simulation_timestep": 0.0}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ============================================================================
// ROUTE PATH PARAMETER STYLE
// ============================================================================

/// Source of the HTTP router. The axum `Router` cannot be introspected, so the
/// route table is read straight from the file that registers it.
const HTTP_SERVER_SOURCE: &str = include_str!("../src/transports/http/server.rs");

/// Every string literal passed as the first argument of a `.route(` call.
fn registered_route_paths(source: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut rest = source;
    while let Some(pos) = rest.find(".route(") {
        rest = &rest[pos + ".route(".len()..];
        let after = rest.trim_start();
        let Some(literal) = after.strip_prefix('"') else {
            panic!(
                "`.route(` argument is not a string literal near: {:?}",
                &after[..after.len().min(60)]
            );
        };
        let end = literal
            .find('"')
            .expect("unterminated route string literal");
        paths.push(literal[..end].to_string());
        rest = &literal[end..];
    }
    paths
}

/// axum 0.7 matches `{id}` literally, so such a route 404s for every real id;
/// path parameters must be written `:name`.
fn route_path_style_violations(paths: &[String]) -> Vec<String> {
    let mut violations = Vec::new();
    for path in paths {
        if path.contains('{') || path.contains('}') {
            violations.push(format!("{path}: brace-style parameter (use `:name`)"));
            continue;
        }
        for segment in path.split('/') {
            if let Some(name) = segment.strip_prefix(':') {
                let valid =
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !valid {
                    violations.push(format!("{path}: malformed parameter segment `{segment}`"));
                }
            } else if segment.contains(':') {
                violations.push(format!(
                    "{path}: `:` must start a whole segment (`{segment}`)"
                ));
            }
        }
    }
    violations
}

#[test]
fn test_registered_routes_use_colon_path_parameters() {
    let paths = registered_route_paths(HTTP_SERVER_SOURCE);
    assert!(
        paths.len() > 100,
        "route parser found only {} routes; the parser or server.rs layout changed",
        paths.len()
    );
    assert!(
        paths.iter().any(|p| p.contains("/:")),
        "expected at least one `:name` route in server.rs"
    );
    let violations = route_path_style_violations(&paths);
    assert!(
        violations.is_empty(),
        "axum 0.7 path parameters must be `:name`, not `{{name}}`:\n{}",
        violations.join("\n")
    );
}

#[test]
fn test_route_path_style_check_rejects_brace_parameters() {
    let sample = r#"
        Router::new()
            .route("/v1/foo/:id", get(a))
            .route(
                "/v1/foo/{id}",
                get(b),
            )
            .route("/v1/bar/x:id", get(c))
    "#;
    let paths = registered_route_paths(sample);
    assert_eq!(paths, ["/v1/foo/:id", "/v1/foo/{id}", "/v1/bar/x:id"]);
    let violations = route_path_style_violations(&paths);
    assert_eq!(violations.len(), 2, "{violations:?}");
    assert!(violations[0].starts_with("/v1/foo/{id}"));
    assert!(violations[1].starts_with("/v1/bar/x:id"));
}

// ============================================================================
// BURST-ALIGNED FIRE HISTORY
// ============================================================================

/// `GET|DELETE /v1/burst_engine/fire_history` resolve cortical ids, enforce the area and
/// burst caps, and shape the service's frames into aligned voxel lists.
#[tokio::test]
async fn test_burst_engine_fire_history_route_shape_and_limits() {
    let state = build_test_state();
    let area_id = create_plain_custom_area(&state, b"cfirehA1", "fire-history", (0, 0, 0)).await;
    let cortical_idx = state
        .connectome_service
        .get_cortical_area(&area_id)
        .await
        .expect("area")
        .cortical_idx;

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/burst_engine/fire_history?areas={area_id}&bursts=5"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["current_burst"], json!(42));
    assert_eq!(body["bursts"], json!(5));
    assert_eq!(body["max_bursts"], json!(2000));
    assert_eq!(
        body["max_areas"],
        json!(feagi_api::endpoints::burst_engine::FIRE_HISTORY_MAX_AREAS)
    );
    assert_eq!(body["subscription_ttl_s"], json!(300));
    let area = &body["areas"][&area_id];
    assert_eq!(area["cortical_idx"], json!(cortical_idx));
    assert_eq!(area["name"], json!("fire-history"));
    assert_eq!(area["window"], json!(5));
    assert_eq!(area["frames"][0]["burst"], json!(41));
    assert_eq!(area["frames"][0]["voxels"], json!([]));
    assert_eq!(area["frames"][1]["burst"], json!(42));
    assert_eq!(area["frames"][1]["voxels"], json!([[1, 2, 3]]));
    assert_eq!(area["frames"][1]["memory_neuron_ids"], json!([50000001]));
    assert_eq!(area["frames"][1]["voxel_fire_kinds"], json!([0]));
    assert_eq!(area["frames"][1]["memory_fire_kinds"], json!([1]));
    assert_eq!(
        body["fire_kind_names"],
        json!({"0": "stdp_eligible", "1": "episodic_memory", "2": "chain_recall", "3": "associative_recall"})
    );

    // Default bursts, duplicate ids collapse to one area.
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/burst_engine/fire_history?areas={area_id},{area_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bursts"], json!(100));
    assert_eq!(body["areas"].as_object().map(|m| m.len()), Some(1));

    for (path, expected) in [
        (
            "/v1/burst_engine/fire_history".to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/v1/burst_engine/fire_history?areas=".to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("/v1/burst_engine/fire_history?areas={area_id}&bursts=0"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("/v1/burst_engine/fire_history?areas={area_id}&bursts=2001"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("/v1/burst_engine/fire_history?areas={area_id}&bursts=ten"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!(
                "/v1/burst_engine/fire_history?areas={}",
                (0..=feagi_api::endpoints::burst_engine::FIRE_HISTORY_MAX_AREAS)
                    .map(|i| format!("Y2ZpcmVoQ{i:02}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/v1/burst_engine/fire_history?areas=Y25vc3VjaDE=".to_string(),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, body) =
            request_json(create_http_server(state.clone()), "GET", &path, None).await;
        assert_eq!(status, expected, "{path}: {body}");
    }

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "DELETE",
        &format!("/v1/burst_engine/fire_history?areas={area_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["unsubscribed"], json!(1));
    assert_eq!(body["areas"], json!([area_id]));
}

// ============================================================================
// CORTICAL MAPPING: WEIGHT RESET AND PLASTICITY FREEZE
// ============================================================================

async fn create_plain_custom_area(
    state: &ApiState,
    id_bytes: &[u8; 8],
    name: &str,
    position: (i32, i32, i32),
) -> String {
    let cortical_id = general_purpose::STANDARD.encode(id_bytes);
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: cortical_id.clone(),
            name: name.to_string(),
            dimensions: (1, 1, 1),
            position,
            area_type: "Custom".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: Some(1.0),
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: Some(true),
            properties: None,
        }])
        .await
        .expect("create custom area");
    cortical_id
}

fn plastic_projector_rule(weight: f64) -> Value {
    json!({
        "morphology_id": "projector",
        "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": weight,
        "plasticity_flag": true,
        "plasticity_constant": 1,
        "ltp_multiplier": 1,
        "ltd_multiplier": 1,
        "plasticity_window": 1
    })
}

/// `GET /v1/cortical_area/memory?detail=true` and `GET /v1/connectome/memory_neuron` report an
/// episode neuron's kind and ordered member list, and the area's recording state, episode count
/// and blocked-replay counts.
#[tokio::test]
async fn test_memory_routes_report_episode_kind_members_recording_and_blocked_counts() {
    use feagi_npu_plasticity::executor::PlasticityExecutor;
    use feagi_npu_plasticity::{
        episode_pattern_hash, AsyncPlasticityExecutor, MemoryMpMode, MemoryNeuronDetail,
    };

    let state = build_test_state();
    ensure_singleton_connectome_has_npu();
    let memory_id = general_purpose::STANDARD.encode(b"mepimemA");
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: memory_id.clone(),
            name: "episode-mem".to_string(),
            dimensions: (1, 1, 1),
            position: (10, 0, 0),
            area_type: "Memory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: Some(1.0),
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: Some(true),
            properties: None,
        }])
        .await
        .expect("create memory area");
    let area_idx = state
        .connectome_service
        .get_cortical_area(&memory_id)
        .await
        .expect("memory area")
        .cortical_idx;

    // The routes read the process-wide manager's plasticity executor.
    let singleton = ConnectomeManager::instance();
    let npu = singleton.read().get_npu().expect("singleton npu").clone();
    let exec = Arc::new(Mutex::new(AsyncPlasticityExecutor::new(
        feagi_npu_plasticity::PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu,
    )));
    singleton.write().set_plasticity_executor(exec.clone());
    let ids = [50_000_100u32, 50_000_101];
    let episode_id = 50_000_102u32;
    {
        let guard = exec.lock().unwrap();
        PlasticityExecutor::register_memory_area(
            &*guard,
            area_idx,
            "episode-mem".to_string(),
            1,
            Vec::new(),
            None,
            MemoryMpMode::PatternOnly,
        );
        let detail = |neuron_id: u32, hash: u64, members: Vec<u32>| MemoryNeuronDetail {
            neuron_id,
            cortical_area_idx: area_idx,
            pattern_hash: Some(hash),
            is_longterm_memory: true,
            is_active: true,
            lifespan_current: 100,
            lifespan_initial: 20,
            lifespan_growth_rate: 2.0,
            creation_burst: 1,
            last_activation_burst: 2,
            activation_count: 3,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: None,
            episode_members: members,
        };
        guard
            .restore_long_term_memory_neurons(&[
                detail(ids[0], 1, Vec::new()),
                detail(ids[1], 2, Vec::new()),
                detail(episode_id, episode_pattern_hash(&ids), ids.to_vec()),
            ])
            .expect("restore");
    }

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/cortical_area/memory?cortical_id={memory_id}&detail=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["episode_neuron_count"], json!(1));
    assert_eq!(body["recording"], json!(false));
    assert_eq!(body["replay_blocked_by_lockout"], json!(0));
    assert_eq!(body["replay_blocked_by_recording"], json!(0));
    let items = body["memory_neuron_details"].as_array().expect("details");
    let episode = items
        .iter()
        .find(|item| item["neuron_id"] == json!(episode_id))
        .expect("the episode neuron is listed");
    assert_eq!(episode["kind"], json!("episode"));
    assert_eq!(episode["episode_members"], json!(ids));
    let state_item = items
        .iter()
        .find(|item| item["neuron_id"] == json!(ids[0]))
        .expect("a state is listed");
    assert_eq!(state_item["kind"], json!("state"));
    assert_eq!(state_item["episode_members"], json!([]));

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/connectome/memory_neuron?neuron_id={episode_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["kind"], json!("episode"));
    assert_eq!(body["episode_members"], json!(ids));
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/connectome/memory_neuron?neuron_id={}", ids[1]),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["kind"], json!("state"));
    assert_eq!(body["episode_members"], json!([]));
    println!("k: kind, episode_members, recording, episode_neuron_count, blocked counts present");
}

/// `PUT /v1/cortical_area/learning_frozen` and `GET /v1/connectome/learning_frozen`:
/// 200 on a memory area, 400 on a non-memory or unknown area, bulk GET lists the switch.
#[tokio::test]
async fn test_cortical_area_learning_frozen_routes() {
    let state = build_test_state();
    let plain = create_plain_custom_area(&state, b"cfrzplA1", "plain", (0, 0, 0)).await;
    let memory_id = general_purpose::STANDARD.encode(b"mfrzmmA1");
    state
        .genome_service
        .create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: memory_id.clone(),
            name: "mem".to_string(),
            dimensions: (1, 1, 1),
            position: (10, 0, 0),
            area_type: "Memory".to_string(),
            visible: None,
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: Some(1.0),
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: Some(true),
            properties: None,
        }])
        .await
        .expect("create memory area");

    let put = |area: String, frozen: bool| {
        let state = state.clone();
        async move {
            request_json(
                create_http_server(state),
                "PUT",
                "/v1/cortical_area/learning_frozen",
                Some(json!({"cortical_area": area, "frozen": frozen})),
            )
            .await
        }
    };
    let (status, body) = put(memory_id.clone(), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["frozen"], json!(true));
    assert_eq!(body["cortical_area"], json!(memory_id));

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/connectome/learning_frozen",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["memory_areas"], json!([memory_id]));
    assert_eq!(body["mappings"], json!([]));

    let (status, _) = put(plain, true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "non-memory area");
    let (status, _) = put(general_purpose::STANDARD.encode(b"cnosuch1"), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown area");

    let (status, _) = put(memory_id, false).await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/connectome/learning_frozen",
        None,
    )
    .await;
    assert_eq!(body["memory_areas"], json!([]));
}

/// `GET|PUT /v1/cortical_mapping/plasticity_frozen`
/// drive one plastic mapping end to end through the real connectome service and NPU.
#[tokio::test]
async fn test_cortical_mapping_plasticity_frozen_routes() {
    let state = build_test_state();
    state
        .connectome_service
        .create_morphology(
            "projector".to_string(),
            feagi_evolutionary::Morphology {
                morphology_type: feagi_evolutionary::MorphologyType::Functions,
                parameters: feagi_evolutionary::MorphologyParameters::Functions {},
                class: "core".to_string(),
            },
        )
        .await
        .expect("register projector morphology");
    let src = create_plain_custom_area(&state, b"cwrsrcA1", "weights-src", (0, 0, 0)).await;
    let dst = create_plain_custom_area(&state, b"cwrdstA1", "weights-dst", (10, 0, 0)).await;

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_mapping/mapping_properties",
        Some(json!({
            "src_cortical_area": src,
            "dst_cortical_area": dst,
            "mapping_string": [plastic_projector_rule(2.0)]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create mapping: {body}");
    let created = body["synapse_count"].as_u64().expect("synapse_count");
    assert!(
        created >= 1,
        "projector between 1x1x1 areas must create a synapse"
    );

    let frozen_query = format!(
        "/v1/cortical_mapping/plasticity_frozen?src_cortical_area={src}&dst_cortical_area={dst}"
    );
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &frozen_query,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["frozen"], json!(false));

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_mapping/plasticity_frozen",
        Some(json!({"src_cortical_area": src, "dst_cortical_area": dst, "frozen": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["frozen"], json!(true));
    assert_eq!(body["src_cortical_area"], json!(src));
    assert_eq!(body["dst_cortical_area"], json!(dst));

    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &frozen_query,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["frozen"], json!(true));

    // The switch is brain-instance state: the rule carries no flag, the bulk GET lists it.
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/cortical_mapping/mapping?src_cortical_area={src}&dst_cortical_area={dst}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["connections"][0].get("plasticity_frozen").is_none());
    assert_eq!(body["connections"][0]["morphology_id"], json!("projector"));
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        "/v1/connectome/learning_frozen",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mappings"], json!([[src, dst]]));
    assert_eq!(body["memory_areas"], json!([]));

    // Non-memory area: 400.
    let (status, _) = request_json(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_area/learning_frozen",
        Some(json!({"cortical_area": src, "frozen": true})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "non-memory area");

    // Validation: unknown mapping.
    let (status, _) = request_json(
        create_http_server(state.clone()),
        "PUT",
        "/v1/cortical_mapping/plasticity_frozen",
        Some(json!({"src_cortical_area": dst, "dst_cortical_area": src, "frozen": true})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no mapping dst -> src");
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "GET",
        &format!("/v1/cortical_mapping/plasticity_frozen?src_cortical_area={dst}&dst_cortical_area={src}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["frozen"], json!(null));

    // Deleting the mapping drops its synapses; a recreate starts from the rule weight.
    let (status, body) = request_json(
        create_http_server(state.clone()),
        "DELETE",
        &format!("/v1/cortical_mapping/mapping?src_cortical_area={src}&dst_cortical_area={dst}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["synapse_count"].as_u64(), Some(0));
}

// ============================================================================
// CREATE: typed params and `properties` combine (properties win on conflicts)
// ============================================================================

fn typed_create_params(
    id_bytes: &[u8; 8],
    properties: Option<HashMap<String, Value>>,
) -> CreateCorticalAreaParams {
    CreateCorticalAreaParams {
        cortical_id: general_purpose::STANDARD.encode(id_bytes),
        name: "typed-merge".to_string(),
        dimensions: (1, 1, 1),
        position: (0, 0, 0),
        area_type: "Custom".to_string(),
        visible: None,
        sub_group: None,
        neurons_per_voxel: None,
        postsynaptic_current: None,
        plasticity_constant: None,
        degeneration: None,
        psp_uniform_distribution: None,
        firing_threshold_increment: None,
        firing_threshold_limit: None,
        consecutive_fire_count: None,
        snooze_period: None,
        refractory_period: None,
        leak_coefficient: None,
        leak_variability: None,
        neuron_constant_leak: None,
        burst_engine_active: None,
        properties,
    }
}

#[tokio::test]
async fn test_create_custom_area_keeps_typed_params_beside_properties() {
    let state = build_test_state();
    let mut params = typed_create_params(
        b"ctypmrg1",
        Some(HashMap::from([("extra_key".to_string(), json!("kept"))])),
    );
    params.psp_uniform_distribution = Some(true);
    let id = params.cortical_id.clone();
    state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("create");
    let stored = state
        .connectome_service
        .get_cortical_area_properties(&id)
        .await
        .expect("properties");
    assert_eq!(stored.get("psp_uniform_distribution"), Some(&json!(true)));
    assert_eq!(stored.get("extra_key"), Some(&json!("kept")));
}

#[tokio::test]
async fn test_create_properties_win_over_typed_params_on_conflict() {
    let state = build_test_state();
    let mut params = typed_create_params(
        b"ctypmrg2",
        Some(HashMap::from([(
            "postsynaptic_current".to_string(),
            json!(2.0),
        )])),
    );
    params.postsynaptic_current = Some(3.0);
    let id = params.cortical_id.clone();
    state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("create");
    let stored = state
        .connectome_service
        .get_cortical_area_properties(&id)
        .await
        .expect("properties");
    assert_eq!(stored.get("postsynaptic_current"), Some(&json!(2.0)));
}

#[tokio::test]
async fn test_create_keeps_typed_burst_engine_active_beside_properties() {
    let state = build_test_state();
    let mut params = typed_create_params(
        b"ctypmrg3",
        Some(HashMap::from([("extra_key".to_string(), json!(1))])),
    );
    params.burst_engine_active = Some(true);
    let id = params.cortical_id.clone();
    state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("create");
    let stored = state
        .connectome_service
        .get_cortical_area_properties(&id)
        .await
        .expect("properties");
    assert_eq!(stored.get("burst_engine_active"), Some(&json!(true)));
}

/// Properties-carried firing-threshold increments survive a typed zero increment.
#[tokio::test]
async fn test_create_properties_increments_win_over_typed_zero_increment() {
    let state = build_test_state();
    let mut params = typed_create_params(
        b"ctypmrg4",
        Some(HashMap::from([
            ("firing_threshold_increment_x".to_string(), json!(0.5)),
            ("firing_threshold_increment_y".to_string(), json!(0.25)),
            ("firing_threshold_increment_z".to_string(), json!(0.125)),
        ])),
    );
    params.firing_threshold_increment = Some(0.0);
    let id = params.cortical_id.clone();
    state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("create");
    let area = state
        .connectome_service
        .get_cortical_area(&id)
        .await
        .expect("area");
    assert_eq!(area.firing_threshold_increment, [0.5, 0.25, 0.125]);
}

/// REST IPU create stores no postsynaptic current of 0: the effective value stays the default.
#[tokio::test]
async fn test_rest_io_area_create_keeps_default_postsynaptic_current() {
    let state = build_test_state();
    let (status, response) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/cortical_area/cortical_area",
        Some(json!({
            "cortical_id": "iinf",
            "cortical_type": "IPU",
            "device_count": 1,
            "coordinates_3d": [0, 0, 0],
            "data_type_configs_by_subunit": {"0": 0},
            "neurons_per_voxel": 1
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let id = response["cortical_id"].as_str().expect("cortical_id");
    let area = state
        .connectome_service
        .get_cortical_area(id)
        .await
        .expect("area");
    assert_eq!(area.postsynaptic_current, 1.0);
}

/// Classifier answer areas (created through REST) keep leak 0; no leak of 1 takes effect.
#[tokio::test]
async fn test_rest_classifier_answer_areas_keep_zero_leak() {
    let state = build_test_state();
    for morphology_id in ["associative_memory"] {
        state
            .connectome_service
            .create_morphology(
                morphology_id.to_string(),
                feagi_evolutionary::Morphology {
                    morphology_type: feagi_evolutionary::MorphologyType::Functions,
                    parameters: feagi_evolutionary::MorphologyParameters::Functions {},
                    class: "core".to_string(),
                },
            )
            .await
            .expect("register morphology");
    }
    let root = "550e8400-e29b-41d4-a716-446655440020".to_string();
    state
        .connectome_service
        .create_brain_region(CreateBrainRegionParams {
            region_id: root.clone(),
            name: "root".to_string(),
            region_type: "Custom".to_string(),
            parent_id: None,
            properties: None,
        })
        .await
        .expect("root region");
    let (status, response) = request_json(
        create_http_server(state.clone()),
        "POST",
        "/v1/cortical_area/classifier",
        Some(json!({
            "name": "leakcheck",
            "brain_region_id": root,
            "coordinates_3d": [0, 0, 0]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    for key in ["error_area_id", "correct_area_id"] {
        let id = response[key].as_str().expect(key);
        let area = state
            .connectome_service
            .get_cortical_area(id)
            .await
            .expect("answer area");
        assert_eq!(area.leak_coefficient, 0.0, "{key}");
        assert_eq!(area.postsynaptic_current, 1.0, "{key}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_burst_engine_step_route_409_unless_held_then_returns_burst_count() {
    let mut state = build_test_state();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap()),
        "api-step-test-npu",
    ));
    let runner = Arc::new(RwLock::new(feagi_npu_burst_engine::BurstLoopRunner::new::<
        ScheduleNoViz,
        ScheduleNoMotor,
    >(npu, None, None, 1.0)));
    state.runtime_service = Arc::new(RuntimeServiceImpl::new(runner.clone()))
        as Arc<dyn feagi_services::RuntimeService + Send + Sync>;
    let app = create_http_server(state);
    let step = |n: u64| {
        request_json(
            app.clone(),
            "POST",
            "/v1/burst_engine/step",
            Some(json!({ "n": n })),
        )
    };

    // Not started: 409.
    let (status, _) = step(1).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Running (not held): 409 on 10/10 calls.
    runner.write().start().unwrap();
    let mut conflicts = 0;
    for _ in 0..10 {
        let (status, _) = step(1).await;
        if status == StatusCode::CONFLICT {
            conflicts += 1;
        }
    }
    assert_eq!(conflicts, 10, "409 on 10/10 step calls while running");

    // Held: 200 with the counter after burst n; n = 0 is refused.
    let (status, _) = request_json(app.clone(), "POST", "/v1/burst_engine/hold", None).await;
    assert_eq!(status, StatusCode::OK);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let before = runner.read().get_burst_count();
    let (status, body) = step(3).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["burst_count"], before + 3, "{body}");
    let (status, _) = step(0).await;
    assert_eq!(status, StatusCode::CONFLICT);
    runner.write().stop();
}

// ---- Per-agent IO plates: registration and lock ----

#[cfg(feature = "feagi-agent")]
mod io_plate_registration {
    use super::*;
    use feagi_agent::server::AgentIdentityKey;
    use feagi_api::common::agent_registration::{
        reconcile_device_registrations_for_agent, registration_refusal_error, IO_AREA_ASSIGNED_CODE,
    };
    use feagi_api::common::{Json as J, State as S};
    use feagi_api::endpoints::cortical_area::{
        delete_cortical_area, post_move_groups, put_cortical_area,
    };
    use feagi_api::v1::cortical_area_dtos::{MoveGroupEntry, MoveGroupsRequest};

    fn uuid_identity() -> AgentIdentityKey {
        AgentIdentityKey::Uuid(uuid::Uuid::now_v7())
    }

    /// Vision unit 0 plus RotaryMotor unit 0.
    fn blob_a() -> Value {
        sample_device_registrations()
    }

    /// Vision unit 0 (clashes with `blob_a`) plus Vision unit 1 (does not).
    fn blob_b() -> Value {
        json!({
            "input_units_and_encoder_properties": {
                "Vision": [
                    [{"cortical_unit_index": 0, "frame_change_handling": "Absolute", "device_grouping": [{"id": 0}]}, {}],
                    [{"cortical_unit_index": 1, "frame_change_handling": "Absolute", "device_grouping": [{"id": 0}]}, {}]
                ]
            },
            "feedbacks": {}
        })
    }

    async fn area_count(state: &ApiState) -> usize {
        state
            .connectome_service
            .list_cortical_areas()
            .await
            .unwrap()
            .len()
    }

    async fn plates(state: &ApiState) -> Vec<feagi_services::types::IoPlateInfo> {
        state.connectome_service.list_io_plates().await.unwrap()
    }

    #[tokio::test]
    async fn a_b_uuid_agent_gets_one_plate_and_reregistering_keeps_it() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        let id = uuid_identity();
        let out = reconcile_device_registrations_for_agent(&state, &id, "agent-a", &blob_a())
            .await
            .expect("accepted");
        let n = area_count(&state).await;
        assert!(n > 0);
        let list = plates(&state).await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].owner_agent_uuid, id.uuid().unwrap().to_string());
        assert_eq!(list[0].area_ids.len(), n);
        assert_eq!(out.plate_id.as_deref(), Some(list[0].plate_id.as_str()));
        // b: same uuid again.
        reconcile_device_registrations_for_agent(&state, &id, "agent-a", &blob_a())
            .await
            .expect("accepted again");
        assert_eq!(area_count(&state).await, n);
        let list2 = plates(&state).await;
        assert_eq!(list2.len(), 1);
        assert_eq!(list2[0].plate_id, list[0].plate_id);
        assert_eq!(list2[0].area_ids, list[0].area_ids);
    }

    /// Every agent gets its own IO areas: a second UUID declaring the same unit and index is
    /// not refused, it is given another index on its own plate (even with no session).
    #[tokio::test]
    async fn c_f_second_uuid_gets_its_own_areas_and_the_first_is_untouched() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        let owner = uuid_identity();
        let first = reconcile_device_registrations_for_agent(&state, &owner, "agent-a", &blob_a())
            .await
            .unwrap();
        let n = area_count(&state).await;
        let before = plates(&state).await;
        let other = uuid_identity();
        let second = reconcile_device_registrations_for_agent(&state, &other, "agent-b", &blob_a())
            .await
            .expect("a second agent declaring the same index is allocated, not refused");
        // Acceptance a: A has index 0 for both units, B something else, A's areas untouched.
        assert_eq!(first.index_map.get("input/Vision/0"), Some(&0));
        assert_eq!(first.index_map.get("output/RotaryMotor/0"), Some(&0));
        let k_in = second.index_map["input/Vision/0"];
        let k_out = second.index_map["output/RotaryMotor/0"];
        assert!(k_in != 0 && k_out != 0, "{:?}", second.index_map);
        assert!(second.notices.is_empty());
        let after = plates(&state).await;
        assert_eq!(after.len(), 2);
        let plate_a = after
            .iter()
            .find(|p| p.owner_agent_uuid == owner.uuid().unwrap().to_string())
            .unwrap();
        let plate_b = after
            .iter()
            .find(|p| p.owner_agent_uuid == other.uuid().unwrap().to_string())
            .unwrap();
        assert_eq!(
            plate_a,
            before
                .iter()
                .find(|p| p.plate_id == plate_a.plate_id)
                .unwrap()
        );
        assert_eq!(
            plate_b.area_ids.len(),
            n,
            "B has its own copy of every area"
        );
        assert_eq!(area_count(&state).await, 2 * n);
        assert!(plate_a
            .area_ids
            .iter()
            .all(|a| !plate_b.area_ids.contains(a)));
        assert_eq!(plate_b.index_map, second.index_map);
        // The ids B owns carry the assigned indexes.
        let b_ids: Vec<CorticalID> = plate_b
            .area_ids
            .iter()
            .map(|a| CorticalID::try_from_base_64(a).unwrap())
            .collect();
        assert!(b_ids
            .iter()
            .any(|id| id.as_bytes()[0] == b'i' && *id.io_cortical_unit_index() == k_in));
        assert!(b_ids
            .iter()
            .any(|id| id.as_bytes()[0] == b'o' && *id.io_cortical_unit_index() == k_out));
        // Acceptance b: B registers again, same answer, nothing new.
        let again = reconcile_device_registrations_for_agent(&state, &other, "agent-b", &blob_a())
            .await
            .unwrap();
        assert_eq!(again.index_map, second.index_map);
        assert_eq!(area_count(&state).await, 2 * n);
    }

    /// Acceptance e: two groups of one unit on one plate map independently.
    #[tokio::test]
    async fn e_two_groups_of_one_unit_map_independently() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        reconcile_device_registrations_for_agent(&state, &uuid_identity(), "agent-a", &blob_b())
            .await
            .unwrap();
        let out = reconcile_device_registrations_for_agent(
            &state,
            &uuid_identity(),
            "agent-b",
            &blob_b(),
        )
        .await
        .unwrap();
        let x = out.index_map["input/Vision/0"];
        let y = out.index_map["input/Vision/1"];
        assert!(x != y && x > 1 && y > 1, "{:?}", out.index_map);
    }

    /// Acceptance d: after A's plate is unlocked its areas are Unassigned and unwired; C
    /// declaring matching dimensions takes the area at 0, different dimensions get a fresh
    /// index and a notice.
    #[tokio::test]
    async fn d_unlocked_areas_are_taken_when_dimensions_match_else_fresh_index() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        let a = uuid_identity();
        reconcile_device_registrations_for_agent(&state, &a, "agent-a", &blob_a())
            .await
            .unwrap();
        let n = area_count(&state).await;
        let plate = plates(&state).await.remove(0);
        state
            .connectome_service
            .unlock_io_plate(&plate.plate_id)
            .await
            .unwrap();
        let c = reconcile_device_registrations_for_agent(
            &state,
            &uuid_identity(),
            "agent-c",
            &blob_a(),
        )
        .await
        .unwrap();
        assert_eq!(
            c.index_map["input/Vision/0"], 0,
            "takes the Unassigned area at 0"
        );
        assert_eq!(c.index_map["output/RotaryMotor/0"], 0);
        assert!(c.notices.is_empty());
        assert_eq!(area_count(&state).await, n, "no new areas");
        // A different agent declares a Vision unit 0 with another channel count: the Unassigned
        // area (now on C's plate) is taken anyway, so unlock again and declare a wider unit.
        let plate_c = plates(&state).await.remove(0);
        state
            .connectome_service
            .unlock_io_plate(&plate_c.plate_id)
            .await
            .unwrap();
        let wider = json!({
            "output_units_and_decoder_properties": {
                "RotaryMotor": [
                    [{"cortical_unit_index": 0, "frame_change_handling": "Absolute",
                      "device_grouping": [{"id": 0}, {"id": 1}]}, {}]
                ]
            },
            "feedbacks": {}
        });
        let d =
            reconcile_device_registrations_for_agent(&state, &uuid_identity(), "agent-d", &wider)
                .await
                .unwrap();
        assert_ne!(d.index_map["output/RotaryMotor/0"], 0);
        assert_eq!(d.notices.len(), 1, "{:?}", d.notices);
        assert!(d.notices[0].contains("different dimensions"));
    }

    /// Acceptance g: a legacy agent on Unassigned areas works as before.
    #[tokio::test]
    async fn g_legacy_agent_works_on_unassigned_after_unlock() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        reconcile_device_registrations_for_agent(&state, &uuid_identity(), "agent-a", &blob_a())
            .await
            .unwrap();
        let n = area_count(&state).await;
        let plate = plates(&state).await.remove(0);
        state
            .connectome_service
            .unlock_io_plate(&plate.plate_id)
            .await
            .unwrap();
        auto_create_cortical_areas_from_device_registrations(&state, &blob_a()).await;
        assert_eq!(area_count(&state).await, n);
        assert!(plates(&state).await.is_empty());
    }

    /// Acceptance j: a UUID agent's new areas sit at plate anchor + the per-unit placement; the
    /// legacy placement stays the template position.
    #[tokio::test]
    async fn j_uuid_areas_are_placed_relative_to_the_plate_legacy_unchanged() {
        let _guard = set_temp_config(true);
        let legacy_state = build_test_state();
        auto_create_cortical_areas_from_device_registrations(&legacy_state, &blob_a()).await;
        let legacy: HashMap<String, (i32, i32, i32)> = legacy_state
            .connectome_service
            .list_cortical_areas()
            .await
            .unwrap()
            .into_iter()
            .map(|a| (a.cortical_id, a.position))
            .collect();

        let state = build_test_state();
        let a = reconcile_device_registrations_for_agent(
            &state,
            &uuid_identity(),
            "agent-a",
            &blob_a(),
        )
        .await
        .unwrap();
        let b = reconcile_device_registrations_for_agent(
            &state,
            &uuid_identity(),
            "agent-b",
            &blob_a(),
        )
        .await
        .unwrap();
        let list = plates(&state).await;
        assert_eq!(list.len(), 2);
        let positions: HashMap<String, (i32, i32, i32)> = state
            .connectome_service
            .list_cortical_areas()
            .await
            .unwrap()
            .into_iter()
            .map(|a| (a.cortical_id, a.position))
            .collect();
        for (plate_agent, out) in [("agent-a", &a), ("agent-b", &b)] {
            let plate = list.iter().find(|p| p.label == plate_agent).unwrap();
            assert!(!plate.area_ids.is_empty());
            for id in &plate.area_ids {
                let cid = CorticalID::try_from_base_64(id).unwrap();
                let unit_idx = *cid.io_cortical_unit_index();
                // Same area at index 0 (legacy rule): template position; here shifted by anchor.
                let local = feagi_structures::genomic::io_plates::with_unit_index(&cid, 0);
                let base = legacy[&local.as_base_64()];
                let p = positions[id];
                assert_eq!(
                    (
                        p.0 - plate.anchor[0],
                        p.1 - plate.anchor[1],
                        p.2 - plate.anchor[2]
                    ),
                    base,
                    "unit index {unit_idx} of {plate_agent}"
                );
            }
            assert!(!out.index_map.is_empty());
        }
        assert_ne!(list[0].anchor, list[1].anchor);
    }

    /// Exhaustion is a refusal with its own stable code naming the real maximum.
    #[test]
    fn f_exhausted_refusal_carries_code_and_max_index() {
        use feagi_api::common::agent_registration::{
            IoIndexExhausted, RegistrationRefusal, IO_UNIT_INDEXES_EXHAUSTED_CODE,
        };
        let refusal = RegistrationRefusal {
            exhausted: vec![IoIndexExhausted {
                direction: "input".to_string(),
                unit: "Vision".to_string(),
                max_index: u16::MAX,
            }],
            ..Default::default()
        };
        let err = registration_refusal_error(&refusal);
        assert_eq!(
            err.error_code.as_deref(),
            Some(IO_UNIT_INDEXES_EXHAUSTED_CODE)
        );
        assert!(err.message.contains("65535"), "{}", err.message);
    }

    #[tokio::test]
    async fn d_unassigned_declared_is_taken_undeclared_stays_unassigned() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        let owner = uuid_identity();
        reconcile_device_registrations_for_agent(&state, &owner, "agent-a", &blob_a())
            .await
            .unwrap();
        let plate = plates(&state).await.remove(0);
        state
            .connectome_service
            .unlock_io_plate(&plate.plate_id)
            .await
            .unwrap();
        assert!(plates(&state).await.is_empty());
        // Agent B declares only Vision unit 0 + 1; the motor area stays unassigned.
        let other = uuid_identity();
        reconcile_device_registrations_for_agent(&state, &other, "agent-b", &blob_b())
            .await
            .expect("unassigned areas are taken silently");
        let list = plates(&state).await;
        assert_eq!(list.len(), 1);
        let motor: Vec<String> = derive_motor_cortical_ids_from_device_registrations(&blob_a())
            .unwrap()
            .into_iter()
            .collect();
        for m in motor {
            assert!(state
                .connectome_service
                .get_io_plate_for_area(&m)
                .await
                .unwrap()
                .is_none());
        }
    }

    #[tokio::test]
    async fn e_legacy_agent_stamps_nothing_and_is_refused_on_assigned() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        auto_create_cortical_areas_from_device_registrations(&state, &blob_a()).await;
        let n = area_count(&state).await;
        assert!(n > 0);
        assert!(plates(&state).await.is_empty());
        // A UUID agent takes the same (unassigned) areas.
        let owner = uuid_identity();
        reconcile_device_registrations_for_agent(&state, &owner, "agent-a", &blob_a())
            .await
            .unwrap();
        let before = plates(&state).await;
        assert_eq!(before.len(), 1);
        // Legacy declares an assigned area plus a new one: nothing changes.
        auto_create_cortical_areas_from_device_registrations(&state, &blob_b()).await;
        assert_eq!(area_count(&state).await, n);
        assert_eq!(plates(&state).await, before);
    }

    /// The post-genome-load step (`endpoints/genome.rs`) re-applies each connected session's
    /// registrations through its own identity. A connected UUID agent keeps its plate; a
    /// connected legacy agent with the same blob is refused and changes nothing.
    #[tokio::test]
    async fn reload_reapply_keeps_connected_uuid_agents_plate() {
        use feagi_agent::server::{auth::DummyAuth, FeagiAgentHandler};
        use feagi_agent::{AgentCapabilities, AgentDescriptor};
        use feagi_io::AgentID;

        let _guard = set_temp_config(true);
        let mut state = build_test_state();
        let handler = Arc::new(Mutex::new(FeagiAgentHandler::new(Box::new(DummyAuth {}))));
        state.agent_handler = Some(Arc::clone(&handler));

        let owner = uuid_identity();
        let (uuid_session, legacy_session) = (AgentID::new_random(), AgentID::new_random());
        let descriptor = AgentDescriptor::new("neuraville", "plate-agent", 1).unwrap();
        {
            let mut guard = handler.lock().unwrap();
            guard.register_logical_agent_with_identity(
                uuid_session,
                descriptor.clone(),
                vec![AgentCapabilities::SendSensorData],
                owner.clone(),
            );
            guard.set_session_protocol_features(
                uuid_session,
                vec![feagi_agent::command_and_control::agent_registration_message::RegistrationRequest::IO_INDEX_ASSIGNMENT.to_string()],
            );
            guard.set_device_registrations_by_agent(uuid_session, blob_a());
        }
        reconcile_device_registrations_for_agent(&state, &owner, "plate-agent", &blob_a())
            .await
            .expect("first registration accepted");
        let n = area_count(&state).await;
        let before = plates(&state).await;
        assert_eq!(before.len(), 1);

        // A legacy session with the same blob also connected.
        {
            let mut guard = handler.lock().unwrap();
            guard.register_logical_agent(
                legacy_session,
                AgentDescriptor::new("neuraville", "legacy-agent", 1).unwrap(),
                vec![AgentCapabilities::SendSensorData],
            );
            guard.set_device_registrations_by_agent(legacy_session, blob_a());
        }

        feagi_api::common::agent_registration::reapply_device_registrations_for_connected_agents(
            &state,
        )
        .await;

        let after = plates(&state).await;
        assert_eq!(after, before, "plate unchanged after the reload re-apply");
        assert_eq!(after[0].owner_agent_uuid, owner.uuid().unwrap().to_string());
        assert_eq!(area_count(&state).await, n);

        // Identity path proof: when the areas come back unassigned (a reload that dropped the
        // reservation), the re-apply stamps the UUID agent's plate again; the legacy session
        // never stamps one.
        state
            .connectome_service
            .unlock_io_plate(&before[0].plate_id)
            .await
            .unwrap();
        assert!(plates(&state).await.is_empty());
        feagi_api::common::agent_registration::reapply_device_registrations_for_connected_agents(
            &state,
        )
        .await;
        let restored = plates(&state).await;
        assert_eq!(restored.len(), 1);
        assert_eq!(
            restored[0].owner_agent_uuid,
            owner.uuid().unwrap().to_string()
        );
        assert_eq!(restored[0].area_ids.len(), n);
    }

    fn register_session(
        handler: &Arc<Mutex<feagi_agent::server::FeagiAgentHandler>>,
        identity: &AgentIdentityKey,
        name: &str,
        with_feature: bool,
        declared: Value,
    ) -> feagi_io::AgentID {
        use feagi_agent::{AgentCapabilities, AgentDescriptor};
        let session = feagi_io::AgentID::new_random();
        let mut guard = handler.lock().unwrap();
        guard.register_logical_agent_with_identity(
            session,
            AgentDescriptor::new("neuraville", name, 1).unwrap(),
            vec![AgentCapabilities::SendSensorData],
            identity.clone(),
        );
        if with_feature {
            guard.set_session_protocol_features(
                session,
                vec![feagi_agent::command_and_control::agent_registration_message::RegistrationRequest::IO_INDEX_ASSIGNMENT.to_string()],
            );
        }
        guard.set_device_registrations_by_agent(session, declared);
        session
    }

    fn state_with_handler() -> (ApiState, Arc<Mutex<feagi_agent::server::FeagiAgentHandler>>) {
        use feagi_agent::server::{auth::DummyAuth, FeagiAgentHandler};
        let mut state = build_test_state();
        let handler = Arc::new(Mutex::new(FeagiAgentHandler::new(Box::new(DummyAuth {}))));
        state.agent_handler = Some(Arc::clone(&handler));
        (state, handler)
    }

    /// Acceptance a: a session that sent a UUID but did not declare `io_index_assignment` is
    /// reconciled as legacy: no plate, no allocation, refused on another agent's assigned area.
    #[tokio::test]
    async fn io_index_a_uuid_session_without_feature_is_reconciled_as_legacy() {
        let _guard = set_temp_config(true);
        let (state, handler) = state_with_handler();
        let owner = uuid_identity();
        let _owner_session = register_session(&handler, &owner, "owner", true, blob_a());
        reconcile_device_registrations_for_agent(&state, &owner, "owner", &blob_a())
            .await
            .unwrap();
        let before = plates(&state).await;
        let n = area_count(&state).await;

        let old_client = uuid_identity();
        let session = register_session(&handler, &old_client, "old-client", false, blob_a());
        let identity = handler
            .lock()
            .unwrap()
            .reconcile_identity_for_session(session)
            .unwrap();
        assert!(
            matches!(identity, AgentIdentityKey::LegacyDescriptor(_)),
            "{identity:?}"
        );
        let refusal =
            reconcile_device_registrations_for_agent(&state, &identity, "old-client", &blob_a())
                .await
                .expect_err("refused on the owner's assigned area");
        assert!(!refusal.clashes.is_empty());
        assert_eq!(plates(&state).await, before, "no plate for the old client");
        assert_eq!(area_count(&state).await, n, "no allocation");

        // The reload re-apply takes the same path: still no plate, nothing allocated.
        feagi_api::common::agent_registration::reapply_device_registrations_for_connected_agents(
            &state,
        )
        .await;
        assert_eq!(plates(&state).await, before);
        assert_eq!(area_count(&state).await, n);
        assert!(!handler.lock().unwrap().is_session_gated(session));
    }

    /// Acceptance d: stored blobs carry assigned indexes; B's motor ids differ from A's.
    #[tokio::test]
    async fn io_index_d_stored_blobs_carry_assigned_indexes_and_ids_differ() {
        use feagi_api::common::agent_registration::{
            assigned_registrations, derive_motor_cortical_ids_from_device_registrations,
            derive_sensory_cortical_ids_from_device_registrations,
        };
        let _guard = set_temp_config(true);
        let (state, handler) = state_with_handler();
        let (ida, idb) = (uuid_identity(), uuid_identity());
        let sa = register_session(&handler, &ida, "agent-a", true, blob_a());
        let sb = register_session(&handler, &idb, "agent-b", true, blob_a());
        let mut stored = Vec::new();
        for (session, id, label) in [(sa, &ida, "agent-a"), (sb, &idb, "agent-b")] {
            let local = handler
                .lock()
                .unwrap()
                .declared_registrations_for_session(session)
                .unwrap()
                .clone();
            let out = reconcile_device_registrations_for_agent(&state, id, label, &local)
                .await
                .unwrap();
            let (assigned, assignments) = assigned_registrations(&local, &out);
            handler
                .lock()
                .unwrap()
                .record_reconcile_success(session, assigned, &assignments);
            let guard = handler.lock().unwrap();
            stored.push((
                guard
                    .device_registrations_for_session(session)
                    .unwrap()
                    .clone(),
                guard
                    .declared_registrations_for_session(session)
                    .unwrap()
                    .clone(),
                guard.is_session_gated(session),
            ));
        }
        // A kept index 0 (not gated); B got other indexes (gated) and its declared blob is local.
        assert_eq!(stored[0].0, blob_a());
        assert!(!stored[0].2);
        assert_ne!(stored[1].0, blob_a());
        assert_eq!(stored[1].1, blob_a());
        assert!(stored[1].2);
        assert_eq!(
            stored[1].0["input_units_and_encoder_properties"]["Vision"][0][0]
                ["cortical_unit_index"],
            handler_assigned(&state, &idb, "input/Vision/0").await
        );
        // Routing derives each agent's own ids from its stored blob.
        let motor_a = derive_motor_cortical_ids_from_device_registrations(&stored[0].0).unwrap();
        let motor_b = derive_motor_cortical_ids_from_device_registrations(&stored[1].0).unwrap();
        assert!(
            !motor_a.is_empty() && motor_a.is_disjoint(&motor_b),
            "{motor_a:?} {motor_b:?}"
        );
        let sens_a = derive_sensory_cortical_ids_from_device_registrations(&stored[0].0).unwrap();
        let sens_b = derive_sensory_cortical_ids_from_device_registrations(&stored[1].0).unwrap();
        assert!(sens_a.is_disjoint(&sens_b));
    }

    async fn handler_assigned(state: &ApiState, id: &AgentIdentityKey, key: &str) -> u16 {
        let plate = state
            .connectome_service
            .get_io_plate_for_owner(&id.uuid().unwrap().to_string())
            .await
            .unwrap()
            .unwrap();
        plate.index_map[key]
    }

    /// Every field that holds a unit index is rewritten by the same map.
    #[test]
    fn io_index_d_every_cross_reference_field_is_rewritten() {
        use feagi_api::common::agent_registration::{
            feedback_unit_keys, remap_registration_indexes,
        };
        use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
        let blob = json!({
            "input_units_and_encoder_properties": {
                "Servo": [[{"cortical_unit_index": 0, "device_grouping": [
                    {"device_properties": {"motor_servo_group_id": 0, "sensor_tag": "jointpos"}},
                    {"device_properties": {"motor_servo_group_id": 0, "sensor_tag": "jointpos"}}]}, {}]],
                "Vision": [[{"cortical_unit_index": 1, "device_grouping": [{"id": 0}]}, {}]]
            },
            "output_units_and_decoder_properties": {
                "PositionalServo": [[{"cortical_unit_index": 0, "device_grouping": [{"id": 0}]}, {}]],
                "DynamicImageProcessing": [[{"cortical_unit_index": 2, "device_grouping": [{"id": 0}]}, {}]]
            },
            "feedbacks": {"registered_feedbacks": [[
                {"sensor_unit_index": 1, "sensor_channel_index": 0, "motor_unit_index": 2, "motor_channel_index": 0},
                {"VisionWithImageFiltering": {}}
            ]]}
        });
        let map: std::collections::BTreeMap<String, u16> = [
            ("input/Servo/0", 5u16),
            ("input/Vision/1", 6),
            ("output/PositionalServo/0", 7),
            ("output/DynamicImageProcessing/2", 8),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let out = remap_registration_indexes(&blob, &map);
        let i = &out["input_units_and_encoder_properties"];
        let o = &out["output_units_and_decoder_properties"];
        assert_eq!(i["Servo"][0][0]["cortical_unit_index"], 5);
        assert_eq!(i["Vision"][0][0]["cortical_unit_index"], 6);
        assert_eq!(o["PositionalServo"][0][0]["cortical_unit_index"], 7);
        assert_eq!(o["DynamicImageProcessing"][0][0]["cortical_unit_index"], 8);
        for channel in 0..2 {
            assert_eq!(
                i["Servo"][0][0]["device_grouping"][channel]["device_properties"]
                    ["motor_servo_group_id"],
                7
            );
        }
        let fb = &out["feedbacks"]["registered_feedbacks"][0][0];
        assert_eq!(fb["sensor_unit_index"], 6);
        assert_eq!(fb["motor_unit_index"], 8);
        // Unit key strings match the real enums' serde names.
        let name = |v: serde_json::Value| v.as_str().unwrap().to_string();
        assert_eq!(
            name(serde_json::to_value(SensoryCorticalUnit::Servo).unwrap()),
            "Servo"
        );
        assert_eq!(
            name(serde_json::to_value(MotorCorticalUnit::PositionalServo).unwrap()),
            "PositionalServo"
        );
        for (variant, (sensor, motor)) in [
            (
                "SegmentedVisionWithGaze",
                (
                    SensoryCorticalUnit::SegmentedVision,
                    MotorCorticalUnit::Gaze,
                ),
            ),
            (
                "SegmentedVisionWithImageFiltering",
                (
                    SensoryCorticalUnit::SegmentedVision,
                    MotorCorticalUnit::DynamicImageProcessing,
                ),
            ),
            (
                "VisionWithImageFiltering",
                (
                    SensoryCorticalUnit::Vision,
                    MotorCorticalUnit::DynamicImageProcessing,
                ),
            ),
        ] {
            let (sk, mk) = feedback_unit_keys(variant).unwrap();
            assert_eq!(sk, name(serde_json::to_value(sensor).unwrap()));
            assert_eq!(mk, name(serde_json::to_value(motor).unwrap()));
        }
    }

    /// Acceptance e and f: re-registering with the same UUID (reconnect) or a genome reload
    /// sends the LOCAL blob into the allocator and gets the same assignments and digest.
    #[tokio::test]
    async fn io_index_e_f_reconnect_and_reload_use_the_local_blob_and_keep_assignments() {
        use feagi_agent::command_and_control::agent_embodiment_configuration_message::assignment_digest;
        use feagi_api::common::agent_registration::assigned_registrations;
        let _guard = set_temp_config(true);
        let (state, handler) = state_with_handler();
        let (ida, idb) = (uuid_identity(), uuid_identity());
        register_session(&handler, &ida, "agent-a", true, blob_a());
        let first = register_session(&handler, &idb, "agent-b", true, blob_a());
        let mut digests = Vec::new();
        for round in 0..2 {
            // Round 1 is a reconnect: a new session, the agent declares its local blob again.
            let session = if round == 0 {
                first
            } else {
                handler.lock().unwrap().deregister_logical_agent(first);
                register_session(&handler, &idb, "agent-b", true, blob_a())
            };
            let local = handler
                .lock()
                .unwrap()
                .declared_registrations_for_session(session)
                .unwrap()
                .clone();
            assert_eq!(local, blob_a(), "allocator input is the local blob");
            if round == 0 {
                // A is first on the plate list so B is reassigned.
                reconcile_device_registrations_for_agent(&state, &ida, "agent-a", &blob_a())
                    .await
                    .unwrap();
            }
            let out = reconcile_device_registrations_for_agent(&state, &idb, "agent-b", &local)
                .await
                .unwrap();
            let (assigned, assignments) = assigned_registrations(&local, &out);
            digests.push(assignment_digest(&assignments));
            handler
                .lock()
                .unwrap()
                .record_reconcile_success(session, assigned, &assignments);
        }
        assert_eq!(digests[0], digests[1], "same assignments after a reconnect");

        // Genome reload re-applies from local blobs: assignments, plate and stored view stay.
        let session = {
            let guard = handler.lock().unwrap();
            *guard
                .get_all_registered_agents()
                .keys()
                .find(|sid| guard.identity_for_session(**sid) == Some(&idb))
                .unwrap()
        };
        let stored_before = handler
            .lock()
            .unwrap()
            .device_registrations_for_session(session)
            .unwrap()
            .clone();
        let plates_before = plates(&state).await;
        feagi_api::common::agent_registration::reapply_device_registrations_for_connected_agents(
            &state,
        )
        .await;
        {
            let guard = handler.lock().unwrap();
            assert_eq!(
                guard.device_registrations_for_session(session),
                Some(&stored_before)
            );
            assert_eq!(
                guard.declared_registrations_for_session(session),
                Some(&blob_a())
            );
        }
        assert_eq!(plates(&state).await, plates_before);
    }

    #[tokio::test]
    async fn g_h_lock_refuses_changes_even_for_owner_and_unlock_allows_delete() {
        let _guard = set_temp_config(true);
        let state = build_test_state();
        let owner = uuid_identity();
        reconcile_device_registrations_for_agent(&state, &owner, "agent-a", &blob_a())
            .await
            .unwrap();
        let plate = plates(&state).await.remove(0);
        let target = plate.area_ids[0].clone();
        let n = area_count(&state).await;
        let owner_session = owner.uuid().unwrap().to_string();

        let err = delete_cortical_area(
            S(state.clone()),
            J(HashMap::from([("cortical_id".to_string(), target.clone())])),
        )
        .await
        .expect_err("delete refused");
        assert_eq!(err.error_code.as_deref(), Some(IO_AREA_ASSIGNED_CODE));
        let err = delete_multi_cortical_area(S(state.clone()), J(vec![target.clone()]))
            .await
            .expect_err("batch delete refused");
        assert_eq!(err.error_code.as_deref(), Some(IO_AREA_ASSIGNED_CODE));
        let err = put_cortical_area(
            S(state.clone()),
            J(HashMap::from([
                ("cortical_id".to_string(), json!(target)),
                ("group_id".to_string(), json!(5)),
                ("requester_agent_id".to_string(), json!(owner_session)),
            ])),
        )
        .await
        .expect_err("group_id refused");
        assert_eq!(err.error_code.as_deref(), Some(IO_AREA_ASSIGNED_CODE));
        let err = post_move_groups(
            S(state.clone()),
            J(MoveGroupsRequest {
                moves: vec![MoveGroupEntry {
                    cortical_id: target.clone(),
                    group_id: 5,
                }],
                requester_agent_id: Some(owner_session.clone()),
            }),
        )
        .await
        .expect_err("move_groups refused");
        assert_eq!(err.error_code.as_deref(), Some(IO_AREA_ASSIGNED_CODE));
        // h: io_plate_id through the generic update.
        let err = put_cortical_area(
            S(state.clone()),
            J(HashMap::from([
                ("cortical_id".to_string(), json!(target)),
                ("io_plate_id".to_string(), json!("forged")),
            ])),
        )
        .await
        .expect_err("io_plate_id write refused");
        assert_eq!(err.error_code.as_deref(), Some("io_plate_id_not_writable"));
        assert_eq!(area_count(&state).await, n);

        state
            .connectome_service
            .unlock_io_plate(&plate.plate_id)
            .await
            .unwrap();
        let _ = delete_cortical_area(
            S(state.clone()),
            J(HashMap::from([("cortical_id".to_string(), target)])),
        )
        .await
        .expect("delete after unlock");
        assert_eq!(area_count(&state).await, n - 1);
    }

    fn unit_blob(vision: &[u32], rotary: &[u32]) -> Value {
        let unit = |i: &u32| json!([{"cortical_unit_index": i, "frame_change_handling": "Absolute", "device_grouping": [{"id": 0}]}, {}]);
        json!({
            "input_units_and_encoder_properties": {"Vision": vision.iter().map(unit).collect::<Vec<_>>()},
            "output_units_and_decoder_properties": {"RotaryMotor": rotary.iter().map(unit).collect::<Vec<_>>()},
            "feedbacks": {}
        })
    }

    /// GET /v1/connectome/io_plates and POST .../unlock over two owned plates (one connected
    /// session) and three unowned IO areas.
    #[tokio::test]
    async fn io_plates_endpoints_list_and_unlock() {
        use feagi_api::endpoints::connectome::{
            get_io_plates, post_io_plates_unlock, IoPlateUnlockRequest,
        };
        let _guard = set_temp_config(true);
        let (state, handler) = state_with_handler();
        let (id_a, id_b) = (uuid_identity(), uuid_identity());
        let _session_a = register_session(&handler, &id_a, "plate-a", true, blob_a());
        reconcile_device_registrations_for_agent(&state, &id_a, "plate-a", &blob_a())
            .await
            .unwrap();
        // Owner B never connected.
        reconcile_device_registrations_for_agent(&state, &id_b, "plate-b", &blob_a())
            .await
            .unwrap();
        // A legacy agent owns no plate: its three areas (2 IPU, 1 OPU) stay unassigned.
        let legacy = AgentIdentityKey::LegacyDescriptor(
            feagi_agent::AgentDescriptor::new("neuraville", "legacy", 1).unwrap(),
        );
        reconcile_device_registrations_for_agent(
            &state,
            &legacy,
            "legacy",
            &unit_blob(&[7, 8], &[7]),
        )
        .await
        .unwrap();

        let J(listed) = get_io_plates(S(state.clone())).await.unwrap();
        assert_eq!(listed.plates.len(), 2);
        let uuid_a = id_a.uuid().unwrap().to_string();
        let uuid_b = id_b.uuid().unwrap().to_string();
        let plate_a = listed
            .plates
            .iter()
            .find(|p| p.owner_agent_uuid == uuid_a)
            .unwrap();
        let plate_b = listed
            .plates
            .iter()
            .find(|p| p.owner_agent_uuid == uuid_b)
            .unwrap();
        assert!(plate_a.connected);
        assert!(!plate_b.connected);
        // A holds the declared indexes; B declared the same ones and was moved, so only B's
        // areas report a differing local index.
        assert!(plate_a.local_indexes.is_empty());
        assert!(!plate_b.local_indexes.is_empty());
        for (area, local) in &plate_b.local_indexes {
            assert!(
                plate_b.input_area_ids.contains(area) || plate_b.output_area_ids.contains(area)
            );
            assert_eq!(*local, 0);
        }
        assert_eq!(plate_a.input_area_ids.len(), 1);
        assert_eq!(plate_a.output_area_ids.len(), 1);
        assert_eq!(listed.unassigned.input_area_ids.len(), 2);
        assert_eq!(listed.unassigned.output_area_ids.len(), 1);
        let a_areas: Vec<String> = plate_a
            .input_area_ids
            .iter()
            .chain(plate_a.output_area_ids.iter())
            .cloned()
            .collect();

        // Wire one mapping into plate A so unlock has something to remove.
        let other = &listed.unassigned.input_area_ids[0];
        state
            .connectome_service
            .update_cortical_mapping(
                other.clone(),
                plate_a.output_area_ids[0].clone(),
                vec![json!({"morphology_id": "all_to_all"})],
            )
            .await
            // The test brain has no morphology registry, so synapse generation reports an
            // error; the mapping entry itself is stored and is what Unlock removes.
            .ok();

        let J(done) = post_io_plates_unlock(
            S(state.clone()),
            J(IoPlateUnlockRequest {
                owner_agent_uuid: uuid_a.clone(),
            }),
        )
        .await
        .unwrap();
        let mut unlocked = done.unlocked_area_ids.clone();
        unlocked.sort();
        let mut expected = a_areas.clone();
        expected.sort();
        assert_eq!(unlocked, expected);
        println!("removed_mapping_count={}", done.removed_mapping_count);
        assert!(done.removed_mapping_count > 0, "unlock removed no mapping");

        let J(after) = get_io_plates(S(state.clone())).await.unwrap();
        assert_eq!(after.plates.len(), 1);
        assert_eq!(after.plates[0].owner_agent_uuid, uuid_b);
        assert_eq!(after.unassigned.input_area_ids.len(), 3);
        assert_eq!(after.unassigned.output_area_ids.len(), 2);
        for id in &a_areas {
            assert!(
                after.unassigned.input_area_ids.contains(id)
                    || after.unassigned.output_area_ids.contains(id)
            );
        }

        let unknown = post_io_plates_unlock(
            S(state.clone()),
            J(IoPlateUnlockRequest {
                owner_agent_uuid: uuid::Uuid::now_v7().to_string(),
            }),
        )
        .await
        .expect_err("unknown owner");
        assert_eq!(unknown.code, 404);
    }

    /// PUT /v1/connectome/io_plates/move: anchor changes, areas stay with the plate, other plate
    /// untouched, unknown owner is 404.
    #[tokio::test]
    async fn io_plates_move_endpoint_moves_plate() {
        use feagi_api::endpoints::connectome::{
            get_io_plates, put_io_plates_move, IoPlateMoveRequest,
        };
        let _guard = set_temp_config(true);
        let (state, _handler) = state_with_handler();
        let (id_a, id_b) = (uuid_identity(), uuid_identity());
        reconcile_device_registrations_for_agent(&state, &id_a, "plate-a", &blob_a())
            .await
            .unwrap();
        reconcile_device_registrations_for_agent(&state, &id_b, "plate-b", &blob_a())
            .await
            .unwrap();
        let uuid_a = id_a.uuid().unwrap().to_string();
        let uuid_b = id_b.uuid().unwrap().to_string();
        let J(before) = get_io_plates(S(state.clone())).await.unwrap();
        let b_before = before
            .plates
            .iter()
            .find(|p| p.owner_agent_uuid == uuid_b)
            .unwrap()
            .anchor;
        let J(done) = put_io_plates_move(
            S(state.clone()),
            J(IoPlateMoveRequest {
                owner_agent_uuid: uuid_a.clone(),
                anchor: [40, -5, 12],
            }),
        )
        .await
        .unwrap();
        assert_eq!(done.anchor, [40, -5, 12]);
        assert_eq!(done.moved_area_count, 2);
        let J(after) = get_io_plates(S(state.clone())).await.unwrap();
        let a = after
            .plates
            .iter()
            .find(|p| p.owner_agent_uuid == uuid_a)
            .unwrap();
        let b = after
            .plates
            .iter()
            .find(|p| p.owner_agent_uuid == uuid_b)
            .unwrap();
        assert_eq!(a.anchor, [40, -5, 12]);
        assert_eq!(a.input_area_ids.len() + a.output_area_ids.len(), 2);
        assert_eq!(b.anchor, b_before);
        let unknown = put_io_plates_move(
            S(state.clone()),
            J(IoPlateMoveRequest {
                owner_agent_uuid: uuid::Uuid::now_v7().to_string(),
                anchor: [0, 0, 0],
            }),
        )
        .await
        .expect_err("unknown owner");
        assert_eq!(unknown.code, 404);
    }

    /// PUT/GET /v1/connectome/io_plate_scope: set, read back, same scope drops nothing, a
    /// different scope drops the plate, empty scope is refused.
    #[tokio::test]
    async fn io_plate_scope_endpoints_put_and_get() {
        use feagi_api::endpoints::connectome::{
            get_io_plate_scope, get_io_plates, put_io_plate_scope, IoPlateScopeRequest,
        };
        let _guard = set_temp_config(true);
        let (state, handler) = state_with_handler();
        let id_a = uuid_identity();
        let _session_a = register_session(&handler, &id_a, "plate-a", true, blob_a());

        let J(set) = put_io_plate_scope(
            S(state.clone()),
            J(IoPlateScopeRequest {
                scope: "exp-1".to_string(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(set.scope, "exp-1");
        let J(got) = get_io_plate_scope(S(state.clone())).await.unwrap();
        assert_eq!(got.scope.as_deref(), Some("exp-1"));

        reconcile_device_registrations_for_agent(&state, &id_a, "plate-a", &blob_a())
            .await
            .unwrap();
        let J(before) = get_io_plates(S(state.clone())).await.unwrap();
        assert_eq!(before.plates.len(), 1);
        let J(same) = put_io_plate_scope(
            S(state.clone()),
            J(IoPlateScopeRequest {
                scope: "exp-1".to_string(),
            }),
        )
        .await
        .unwrap();
        assert!(same.dropped_plate_ids.is_empty());
        let J(other) = put_io_plate_scope(
            S(state.clone()),
            J(IoPlateScopeRequest {
                scope: "exp-2".to_string(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(other.dropped_plate_ids.len(), 1);
        let J(after) = get_io_plates(S(state.clone())).await.unwrap();
        assert!(after.plates.is_empty());

        let empty = put_io_plate_scope(
            S(state.clone()),
            J(IoPlateScopeRequest {
                scope: "  ".to_string(),
            }),
        )
        .await
        .expect_err("empty scope");
        assert_eq!(empty.code, 400);
    }
}
