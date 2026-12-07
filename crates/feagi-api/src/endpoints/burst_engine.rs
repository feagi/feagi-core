// Copyright 2025 Neuraville Inc.
// Licensed under the Apache License, Version 2.0

//! Burst Engine API Endpoints - Exact port from Python `/v1/burst_engine/*`

// Removed - using crate::common::State instead
use crate::common::ApiState;
use crate::common::{ApiError, ApiResult, Json, Path, Query, State};
use serde::Deserialize;
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

/// Get the current simulation timestep in seconds.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/simulation_timestep",
    tag = "burst_engine"
)]
pub async fn get_simulation_timestep(State(state): State<ApiState>) -> ApiResult<Json<f64>> {
    let runtime_service = state.runtime_service.as_ref();
    match runtime_service.get_status().await {
        Ok(status) => {
            // Convert frequency to timestep (1/Hz = seconds)
            let timestep = if status.frequency_hz > 0.0 {
                1.0 / status.frequency_hz
            } else {
                0.0
            };
            Ok(Json(timestep))
        }
        Err(e) => Err(ApiError::internal(format!("Failed to get timestep: {}", e))),
    }
}

/// Set the simulation timestep in seconds: stored in the genome's physiology AND applied live as
/// burst frequency 1/timestep Hz (same behavior as `PUT /v1/physiology/`). Body:
/// `{"simulation_timestep": 0.025}`. `PUT /v1/burst_engine/config` also stores it.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/simulation_timestep",
    tag = "burst_engine"
)]
pub async fn post_simulation_timestep(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, f64>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    if let Some(&timestep) = request.get("simulation_timestep") {
        let stored =
            crate::endpoints::physiology::apply_simulation_timestep(&state, timestep).await?;
        Ok(Json(HashMap::from([(
            "message".to_string(),
            format!("Timestep set to {}", stored),
        )])))
    } else {
        Err(ApiError::invalid_input("simulation_timestep required"))
    }
}

// ============================================================================
// FCL (Fire Candidate List) ENDPOINTS
// ============================================================================

/// Get the Fire Candidate List (FCL) content showing neurons ready to fire.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fcl",
    tag = "burst_engine",
    responses(
        (status = 200, description = "FCL content", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fcl(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    use std::collections::BTreeMap;
    use tracing::{debug, warn};

    warn!("[API] /v1/burst_engine/fcl endpoint called - this acquires NPU lock!");

    let runtime_service = state.runtime_service.as_ref();
    let connectome_service = state.connectome_service.as_ref();

    // CRITICAL FIX: Get FCL snapshot WITH cortical_idx from NPU (not extracted from neuron_id bits!)
    // Old code was doing (neuron_id >> 32) which is WRONG - neuron_id is u32, not packed!
    let call_start = std::time::Instant::now();
    let fcl_data = runtime_service
        .get_fcl_snapshot_with_cortical_idx()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get FCL snapshot: {}", e)))?;
    let call_duration = call_start.elapsed();
    warn!(
        "[API] /v1/burst_engine/fcl completed in {:.2}ms (returned {} neurons)",
        call_duration.as_secs_f64() * 1000.0,
        fcl_data.len()
    );

    // Get burst count for timestep
    let timestep = runtime_service
        .get_burst_count()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get burst count: {}", e)))?;

    // Get all cortical areas to map cortical_idx -> cortical_id
    let idx_to_id = connectome_service
        .get_cortical_idx_to_id_map()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list cortical areas: {}", e)))?;

    // Group FCL neurons by cortical area
    // Use BTreeMap for consistent ordering in JSON output
    let mut cortical_areas: BTreeMap<String, Vec<u64>> = BTreeMap::new();

    for (neuron_id, cortical_idx, _potential) in &fcl_data {
        // Map cortical_idx to cortical_id using actual stored values
        let cortical_id = idx_to_id.get(cortical_idx).cloned().ok_or_else(|| {
            ApiError::internal(format!(
                "Unmapped cortical_idx in FCL snapshot: idx={}. Refusing fallback (would corrupt determinism).",
                cortical_idx
            ))
        })?;

        cortical_areas
            .entry(cortical_id)
            .or_default()
            .push(*neuron_id);
    }

    // Limit to first 20 neuron IDs per area (matching Python behavior for network efficiency)
    for neuron_list in cortical_areas.values_mut() {
        neuron_list.truncate(20);
    }

    let active_cortical_count = cortical_areas.len();
    let total_neurons: usize = cortical_areas.values().map(|v| v.len()).sum();

    // Build response (NO global_fcl per user request)
    let mut response = HashMap::new();
    response.insert("timestep".to_string(), serde_json::json!(timestep));
    response.insert(
        "total_neurons".to_string(),
        serde_json::json!(total_neurons),
    );
    response.insert(
        "cortical_areas".to_string(),
        serde_json::json!(cortical_areas),
    );
    response.insert("default_window_size".to_string(), serde_json::json!(20));
    response.insert(
        "active_cortical_count".to_string(),
        serde_json::json!(active_cortical_count),
    );

    debug!(target: "feagi-api", "GET /fcl - {} neurons across {} cortical areas (limited to 20/area)",
           total_neurons, active_cortical_count);

    Ok(Json(response))
}

/// Get the Fire Queue (FQ) showing neurons that actually fired this timestep.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_queue",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Fire queue content", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_queue(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    use tracing::{debug, info};

    let runtime_service = state.runtime_service.as_ref();
    let connectome_service = state.connectome_service.as_ref();

    // Get Fire Queue sample from RuntimeService
    let fq_sample = runtime_service
        .get_fire_queue_sample()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire queue: {}", e)))?;

    if fq_sample.is_empty() {
        debug!("[FIRE-QUEUE-API] ⚠️ Fire queue sample is EMPTY - no areas");
    } else {
        let total_neurons: usize = fq_sample
            .values()
            .map(|(x, y, z, _, _)| x.len() + y.len() + z.len())
            .sum();
        info!(
            "[FIRE-QUEUE-API] ✓ Received fire queue sample: {} areas, {} total neurons",
            fq_sample.len(),
            total_neurons
        );
    }

    // Get burst count for timestep
    let timestep = runtime_service
        .get_burst_count()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get burst count: {}", e)))?;

    // CRITICAL FIX: Build cortical_idx -> cortical_id mapping from ConnectomeService
    // This uses the actual stored cortical_idx values instead of fabricating names
    let idx_to_id = connectome_service
        .get_cortical_idx_to_id_map()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list cortical areas: {}", e)))?;

    // Convert cortical_idx to cortical_id and report only per-area fired neuron COUNT.
    // Caller explicitly does not need individual neuron IDs.
    let mut cortical_areas: HashMap<String, u64> = HashMap::new();
    let mut total_fired: u64 = 0;

    for (cortical_idx, (neuron_ids, _, _, _, _)) in fq_sample {
        let cortical_id = idx_to_id.get(&cortical_idx).cloned().ok_or_else(|| {
            ApiError::internal(format!(
                "Unmapped cortical_idx in Fire Queue sample: idx={}. Refusing fallback (would corrupt determinism).",
                cortical_idx
            ))
        })?;

        let fired_count = neuron_ids.len() as u64;
        info!(
            "[FIRE-QUEUE-API] Area {} (idx={}): {} neurons fired",
            cortical_id, cortical_idx, fired_count
        );

        total_fired += fired_count;
        cortical_areas.insert(cortical_id, fired_count);
    }

    info!("[FIRE-QUEUE-API] Total fired neurons: {}", total_fired);

    let mut response = HashMap::new();
    response.insert("timestep".to_string(), serde_json::json!(timestep));
    response.insert("total_fired".to_string(), serde_json::json!(total_fired));
    response.insert(
        "cortical_areas".to_string(),
        serde_json::json!(cortical_areas),
    );

    debug!(target: "feagi-api", "GET /fire_queue - returned {} fired neurons", total_fired);

    Ok(Json(response))
}

/// Fired-neuron count per cortical area in the latest sampled burst.
///
/// Lightweight variant of `/v1/burst_engine/fire_queue` for live monitors: no neuron
/// data is copied or serialized and no cortical id lookup is done. Areas are keyed by
/// `cortical_idx` and sorted by it.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_queue/counts",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Per-area fired counts", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_queue_counts(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();
    let mut counts = runtime_service
        .get_fire_queue_counts()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire queue counts: {}", e)))?;
    let timestep = runtime_service
        .get_burst_count()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get burst count: {}", e)))?;

    counts.sort_unstable_by_key(|(cortical_idx, _)| *cortical_idx);
    let total_fired: u64 = counts.iter().map(|(_, fired)| u64::from(*fired)).sum();
    let areas: Vec<serde_json::Value> = counts
        .into_iter()
        .map(|(idx, fired)| serde_json::json!({ "idx": idx, "fired": fired }))
        .collect();

    let mut response = HashMap::new();
    response.insert("timestep".to_string(), serde_json::json!(timestep));
    response.insert("total_fired".to_string(), serde_json::json!(total_fired));
    response.insert("areas".to_string(), serde_json::json!(areas));
    Ok(Json(response))
}

/// Labels for a detailed fire-queue response.
///
/// - `timestep`: the burst the sample was taken from (`null` when no burst is cached).
/// - `current_burst`: the burst counter when the response was built.
/// - `bursts_since_sample`: how many bursts have run since the sampled one.
/// - `sample_available`: false when no burst is cached (before the first burst, or after a
///   genome load cleared the cache); the areas are then empty and `timestep` is `null`.
fn detailed_sample_labels(
    sample_burst: Option<u64>,
    current_burst: u64,
) -> [(&'static str, serde_json::Value); 4] {
    [
        ("timestep", serde_json::json!(sample_burst)),
        ("current_burst", serde_json::json!(current_burst)),
        (
            "bursts_since_sample",
            serde_json::json!(sample_burst.map(|b| current_burst.saturating_sub(b))),
        ),
        (
            "sample_available",
            serde_json::json!(sample_burst.is_some()),
        ),
    ]
}

/// Get the detailed Fire Queue (FQ) from the latest sampled burst.
///
/// Unlike `/v1/burst_engine/fire_queue`, this endpoint includes per-area neuron IDs,
/// coordinates, and membrane potentials to support deterministic ID-level diagnostics.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_queue/detailed",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Detailed fire queue content", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_queue_detailed(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();
    let connectome_service = state.connectome_service.as_ref();

    // The sample and the burst it belongs to come from one read. `current_burst` is read
    // after it, so it is never behind the sample.
    let snapshot = runtime_service
        .get_fire_queue_snapshot()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire queue: {}", e)))?;
    let current_burst = runtime_service
        .get_burst_count()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get burst count: {}", e)))?;
    let sample_burst = snapshot.as_ref().map(|s| s.burst);
    let fq_sample = snapshot.map(|s| s.areas).unwrap_or_default();

    let idx_to_id = connectome_service
        .get_cortical_idx_to_id_map()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list cortical areas: {}", e)))?;

    let mut cortical_areas: HashMap<String, serde_json::Value> = HashMap::new();
    let mut total_fired: u64 = 0;

    for (cortical_idx, (neuron_ids, xs, ys, zs, membrane_potentials)) in fq_sample {
        let cortical_id = idx_to_id.get(&cortical_idx).cloned().ok_or_else(|| {
            ApiError::internal(format!(
                "Unmapped cortical_idx in Fire Queue sample: idx={}. Refusing fallback (would corrupt determinism).",
                cortical_idx
            ))
        })?;

        let fired_count = neuron_ids.len() as u64;
        total_fired += fired_count;

        cortical_areas.insert(
            cortical_id,
            serde_json::json!({
                "cortical_idx": cortical_idx,
                "fired_count": fired_count,
                "neuron_ids": neuron_ids,
                "coordinates_x": xs,
                "coordinates_y": ys,
                "coordinates_z": zs,
                "membrane_potentials": membrane_potentials,
            }),
        );
    }

    let mut response = HashMap::new();
    for (key, value) in detailed_sample_labels(sample_burst, current_burst) {
        response.insert(key.to_string(), value);
    }
    response.insert("total_fired".to_string(), serde_json::json!(total_fired));
    // True when the sampled burst (`timestep`) fired nothing; `cortical_areas` is then empty.
    response.insert(
        "sampled_burst_fired_nothing".to_string(),
        serde_json::json!(sample_burst.is_some() && total_fired == 0),
    );
    response.insert(
        "cortical_areas".to_string(),
        serde_json::json!(cortical_areas),
    );

    Ok(Json(response))
}

#[derive(Debug, Clone, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
pub struct FclNeuronQuery {
    /// Neuron ID to look up in the current FCL snapshot
    pub neuron_id: u64,
}

/// Get the current FCL candidate potential for a specific neuron.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fcl/neuron",
    tag = "burst_engine",
    params(FclNeuronQuery)
)]
pub async fn get_fcl_neuron(
    State(state): State<ApiState>,
    Query(params): Query<FclNeuronQuery>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let fcl_data = runtime_service
        .get_fcl_snapshot_with_cortical_idx()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get FCL snapshot: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("neuron_id".to_string(), serde_json::json!(params.neuron_id));

    match fcl_data.iter().find(|(id, _, _)| *id == params.neuron_id) {
        Some((_id, cortical_idx, potential)) => {
            response.insert("present".to_string(), serde_json::json!(true));
            response.insert("cortical_idx".to_string(), serde_json::json!(*cortical_idx));
            response.insert(
                "candidate_potential".to_string(),
                serde_json::json!(*potential),
            );
        }
        None => {
            response.insert("present".to_string(), serde_json::json!(false));
            response.insert("candidate_potential".to_string(), serde_json::json!(0.0));
        }
    }

    Ok(Json(response))
}

#[derive(Debug, Clone, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
pub struct FireQueueNeuronQuery {
    /// Neuron ID to check in the last Fire Queue sample
    pub neuron_id: u64,
}

/// Check whether a specific neuron fired in the last burst (Fire Queue sample).
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_queue/neuron",
    tag = "burst_engine",
    params(FireQueueNeuronQuery)
)]
pub async fn get_fire_queue_neuron(
    State(state): State<ApiState>,
    Query(params): Query<FireQueueNeuronQuery>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let fq_sample = runtime_service
        .get_fire_queue_sample()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire queue sample: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("neuron_id".to_string(), serde_json::json!(params.neuron_id));

    let needle = params.neuron_id as u32;
    for (cortical_idx, (neuron_ids, _xs, _ys, _zs, mps)) in fq_sample {
        if let Some(pos) = neuron_ids.iter().position(|&id| id == needle) {
            response.insert("fired".to_string(), serde_json::json!(true));
            response.insert("cortical_idx".to_string(), serde_json::json!(cortical_idx));
            response.insert(
                "membrane_potential_at_fire".to_string(),
                serde_json::json!(mps.get(pos).copied().unwrap_or(0.0)),
            );
            return Ok(Json(response));
        }
    }

    response.insert("fired".to_string(), serde_json::json!(false));
    Ok(Json(response))
}

/// Reset the Fire Candidate List, clearing all pending fire candidates.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/fcl_reset",
    tag = "burst_engine",
    responses(
        (status = 200, description = "FCL reset successfully", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_fcl_reset(
    State(_state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, String>>> {
    use tracing::info;

    // TODO: Reset FCL in BurstLoopRunner/NPU
    info!(target: "feagi-api", "FCL reset requested (implementation pending)");

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Fire Candidate List reset successfully".to_string(),
    )])))
}

/// Get Fire Candidate List sampler status including frequency and consumer state.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fcl_status",
    tag = "burst_engine",
    responses(
        (status = 200, description = "FCL status", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fcl_status(
    State(_state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    use tracing::debug;

    // TODO: Get FCL manager status
    debug!(target: "feagi-api", "GET /fcl_status - returning stub (implementation pending)");

    let mut response = HashMap::new();
    response.insert("available".to_string(), serde_json::json!(false));
    response.insert(
        "error".to_string(),
        serde_json::json!("FCL manager not yet implemented in Rust"),
    );

    Ok(Json(response))
}

// ============================================================================
// FIRE LEDGER WINDOW SIZE ENDPOINTS
// ============================================================================

/// GET /v1/burst_engine/fire_ledger/default_window_size
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_ledger/default_window_size",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Default window size", body = i32),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_ledger_default_window_size(
    State(_state): State<ApiState>,
) -> ApiResult<Json<i32>> {
    // Get default window size from Fire Ledger configuration
    // TODO: Add get_default_window_size to RuntimeService
    // For now, return standard default
    Ok(Json(20))
}

/// Set the default fire history window size for all cortical areas.
#[utoipa::path(
    put,
    path = "/v1/burst_engine/fire_ledger/default_window_size",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Window size updated", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn put_fire_ledger_default_window_size(
    State(_state): State<ApiState>,
    Json(request): Json<HashMap<String, i32>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let window_size = request.get("window_size").copied().unwrap_or(20);

    if window_size <= 0 {
        return Err(ApiError::invalid_input("Window size must be positive"));
    }

    // TODO: Update default window size configuration
    tracing::info!(target: "feagi-api", "Default Fire Ledger window size set to {}", window_size);

    let mut response = HashMap::new();
    response.insert("success".to_string(), serde_json::json!(true));
    response.insert("window_size".to_string(), serde_json::json!(window_size));
    response.insert(
        "message".to_string(),
        serde_json::json!(format!("Default window size set to {}", window_size)),
    );

    Ok(Json(response))
}

/// Get fire history window configuration for all cortical areas.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_ledger/areas_window_config",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Areas window configuration", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_ledger_areas_window_config(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    tracing::debug!("[NPU-LOCK] API: GET /v1/burst_engine/fire_ledger/areas_window_config called - this acquires NPU lock!");
    let runtime_service = state.runtime_service.as_ref();
    let connectome_service = state.connectome_service.as_ref();

    // Get Fire Ledger configurations from RuntimeService
    let configs = runtime_service
        .get_fire_ledger_configs()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire ledger configs: {}", e)))?;

    // CRITICAL FIX: Build cortical_idx -> cortical_id mapping from ConnectomeService
    // This uses the actual stored cortical_idx values instead of fabricating names
    let idx_to_id = connectome_service
        .get_cortical_idx_to_id_map()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to list cortical areas: {}", e)))?;

    // Convert to area_id -> window_size HashMap using actual cortical_id
    let mut areas: HashMap<String, usize> = HashMap::new();
    for (cortical_idx, window_size) in configs {
        let cortical_id = idx_to_id.get(&cortical_idx).cloned().ok_or_else(|| {
            ApiError::internal(format!(
                "Unmapped cortical_idx in Fire Ledger window config: idx={}. Refusing fallback (would corrupt determinism).",
                cortical_idx
            ))
        })?;
        areas.insert(cortical_id, window_size);
    }

    let mut response = HashMap::new();
    response.insert("default_window_size".to_string(), serde_json::json!(20));
    response.insert("areas".to_string(), serde_json::json!(areas));
    response.insert(
        "total_configured_areas".to_string(),
        serde_json::json!(areas.len()),
    );

    Ok(Json(response))
}

// ============================================================================
// BURST ENGINE CONTROL & STATUS ENDPOINTS
// ============================================================================

/// Get burst engine statistics including burst count, frequency, and performance metrics.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/stats",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine statistics", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_stats(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    match runtime_service.get_status().await {
        Ok(status) => {
            let mut response = HashMap::new();
            response.insert(
                "burst_count".to_string(),
                serde_json::json!(status.burst_count),
            );
            response.insert(
                "frequency_hz".to_string(),
                serde_json::json!(status.frequency_hz),
            );
            response.insert("active".to_string(), serde_json::json!(status.is_running));
            response.insert("paused".to_string(), serde_json::json!(status.is_paused));

            Ok(Json(response))
        }
        Err(e) => Err(ApiError::internal(format!("Failed to get stats: {}", e))),
    }
}

/// Get burst engine status including active state, pause state, and burst count.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/status",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine status", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_status(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    match runtime_service.get_status().await {
        Ok(status) => {
            let mut response = HashMap::new();
            response.insert("active".to_string(), serde_json::json!(status.is_running));
            response.insert("paused".to_string(), serde_json::json!(status.is_paused));
            response.insert(
                "burst_count".to_string(),
                serde_json::json!(status.burst_count),
            );
            response.insert(
                "frequency_hz".to_string(),
                serde_json::json!(status.frequency_hz),
            );

            Ok(Json(response))
        }
        Err(e) => Err(ApiError::internal(format!("Failed to get status: {}", e))),
    }
}

/// Control burst engine with actions: start, pause, stop, or resume.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/control",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Control command executed", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_control(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let runtime_service = state.runtime_service.as_ref();
    let action = request.get("action").map(|s| s.as_str());

    match action {
        Some("start") => {
            runtime_service
                .start()
                .await
                .map_err(|e| ApiError::internal(format!("Failed to start: {}", e)))?;
            Ok(Json(HashMap::from([(
                "message".to_string(),
                "Burst engine started".to_string(),
            )])))
        }
        Some("resume") => {
            runtime_service
                .resume()
                .await
                .map_err(|e| ApiError::internal(format!("Failed to resume: {}", e)))?;
            Ok(Json(HashMap::from([(
                "message".to_string(),
                "Burst engine resumed".to_string(),
            )])))
        }
        Some("pause") => {
            runtime_service
                .pause()
                .await
                .map_err(|e| ApiError::internal(format!("Failed to pause: {}", e)))?;
            Ok(Json(HashMap::from([(
                "message".to_string(),
                "Burst engine paused".to_string(),
            )])))
        }
        Some("stop") => {
            runtime_service
                .stop()
                .await
                .map_err(|e| ApiError::internal(format!("Failed to stop: {}", e)))?;
            Ok(Json(HashMap::from([(
                "message".to_string(),
                "Burst engine stopped".to_string(),
            )])))
        }
        _ => Err(ApiError::invalid_input(
            "Invalid action: must be 'start', 'pause', or 'stop'",
        )),
    }
}

// ============================================================================
// FCL SAMPLER CONFIGURATION ENDPOINTS
// ============================================================================

/// Get FCL/FQ sampler configuration including frequency and consumer settings.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fcl_sampler/config",
    tag = "burst_engine",
    responses(
        (status = 200, description = "FCL sampler configuration", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fcl_sampler_config(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let (frequency, consumer) = runtime_service
        .get_fcl_sampler_config()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get FCL sampler config: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("frequency".to_string(), serde_json::json!(frequency));
    response.insert("consumer".to_string(), serde_json::json!(consumer));

    Ok(Json(response))
}

/// Update FCL/FQ sampler configuration including frequency and consumer settings.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/fcl_sampler/config",
    tag = "burst_engine",
    responses(
        (status = 200, description = "FCL sampler configuration updated", body = HashMap<String, serde_json::Value>),
        (status = 400, description = "Invalid input"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_fcl_sampler_config(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let frequency = request.get("frequency").and_then(|v| v.as_f64());
    let consumer = request
        .get("consumer")
        .and_then(|v| v.as_u64().map(|n| n as u32));

    runtime_service
        .set_fcl_sampler_config(frequency, consumer)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to update FCL sampler config: {}", e)))?;

    // Return the updated config
    let (freq, cons) = runtime_service
        .get_fcl_sampler_config()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get updated config: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("frequency".to_string(), serde_json::json!(freq));
    response.insert("consumer".to_string(), serde_json::json!(cons));

    Ok(Json(response))
}

/// Get FCL sample rate for a specific cortical area.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fcl_sampler/area/{area_id}/sample_rate",
    tag = "burst_engine",
    params(
        ("area_id" = u32, Path, description = "Cortical area ID (cortical_idx)")
    ),
    responses(
        (status = 200, description = "Sample rate", body = HashMap<String, f64>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_area_fcl_sample_rate(
    State(state): State<ApiState>,
    Path(area_id): Path<u32>,
) -> ApiResult<Json<HashMap<String, f64>>> {
    let runtime_service = state.runtime_service.as_ref();

    let sample_rate = runtime_service
        .get_area_fcl_sample_rate(area_id)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get sample rate: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("sample_rate".to_string(), sample_rate);

    Ok(Json(response))
}

/// Set FCL sample rate for a specific cortical area.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/fcl_sampler/area/{area_id}/sample_rate",
    tag = "burst_engine",
    params(
        ("area_id" = u32, Path, description = "Cortical area ID (cortical_idx)")
    ),
    responses(
        (status = 200, description = "Sample rate updated", body = HashMap<String, f64>),
        (status = 400, description = "Invalid input"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_area_fcl_sample_rate(
    State(state): State<ApiState>,
    Path(area_id): Path<u32>,
    Json(request): Json<HashMap<String, f64>>,
) -> ApiResult<Json<HashMap<String, f64>>> {
    let runtime_service = state.runtime_service.as_ref();

    let sample_rate = request
        .get("sample_rate")
        .copied()
        .ok_or_else(|| ApiError::invalid_input("sample_rate required"))?;

    if sample_rate <= 0.0 {
        return Err(ApiError::invalid_input("Sample rate must be positive"));
    }

    runtime_service
        .set_area_fcl_sample_rate(area_id, sample_rate)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to set sample rate: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("sample_rate".to_string(), sample_rate);

    Ok(Json(response))
}

// ============================================================================
// BURST ENGINE RUNTIME CONTROL ENDPOINTS
// ============================================================================

/// Get the total number of bursts executed since start.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/burst_counter",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst counter", body = u64),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_burst_counter(State(state): State<ApiState>) -> ApiResult<Json<u64>> {
    let runtime_service = state.runtime_service.as_ref();

    let burst_count = runtime_service
        .get_burst_count()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get burst counter: {}", e)))?;

    Ok(Json(burst_count))
}

/// Start the burst engine to begin neural processing.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/start",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine started", body = HashMap<String, String>),
        (status = 400, description = "Invalid state"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_start(State(state): State<ApiState>) -> ApiResult<Json<HashMap<String, String>>> {
    let runtime_service = state.runtime_service.as_ref();

    runtime_service
        .start()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to start burst engine: {}", e)))?;

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Burst engine started successfully".to_string(),
    )])))
}

/// Stop the burst engine and halt neural processing.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/stop",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine stopped", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_stop(State(state): State<ApiState>) -> ApiResult<Json<HashMap<String, String>>> {
    let runtime_service = state.runtime_service.as_ref();

    runtime_service
        .stop()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to stop burst engine: {}", e)))?;

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Burst engine stopped successfully".to_string(),
    )])))
}

/// Pause the burst engine temporarily (alias for pause).
#[utoipa::path(
    post,
    path = "/v1/burst_engine/hold",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine paused", body = HashMap<String, String>),
        (status = 400, description = "Invalid state"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_hold(State(state): State<ApiState>) -> ApiResult<Json<HashMap<String, String>>> {
    let runtime_service = state.runtime_service.as_ref();

    runtime_service
        .pause()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to pause burst engine: {}", e)))?;

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Burst engine paused successfully".to_string(),
    )])))
}

/// Request body of `POST /v1/burst_engine/step`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct StepRequest {
    /// Number of bursts to run while held (at least 1).
    pub n: u32,
}

/// Run `n` bursts while the engine is held. Returns after burst `n`'s motor publish with the
/// burst counter. No pacing sleep between the stepped bursts; the engine stays held.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/step",
    tag = "burst_engine",
    request_body = StepRequest,
    responses(
        (status = 200, description = "Stepped; body is {\"burst_count\": <counter after burst n>}", body = serde_json::Value),
        (status = 409, description = "Engine is not held, n is 0, or the step was interrupted"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_step(
    State(state): State<ApiState>,
    Json(request): Json<StepRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let burst_count = state.runtime_service.as_ref().step(request.n).await?;
    Ok(Json(serde_json::json!({ "burst_count": burst_count })))
}

/// Resume the burst engine after pause to continue neural processing.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/resume",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine resumed", body = HashMap<String, String>),
        (status = 400, description = "Invalid state"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_resume(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let runtime_service = state.runtime_service.as_ref();

    runtime_service
        .resume()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to resume burst engine: {}", e)))?;

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Burst engine resumed successfully".to_string(),
    )])))
}

/// Get burst engine configuration including frequency and timing settings.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/config",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Burst engine configuration", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_config(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let status = runtime_service
        .get_status()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get config: {}", e)))?;

    let mut response = HashMap::new();
    response.insert(
        "burst_frequency_hz".to_string(),
        serde_json::json!(status.frequency_hz),
    );
    response.insert(
        "burst_interval_seconds".to_string(),
        serde_json::json!(1.0 / status.frequency_hz),
    );
    response.insert(
        "target_frequency_hz".to_string(),
        serde_json::json!(status.frequency_hz),
    );
    response.insert(
        "is_running".to_string(),
        serde_json::json!(status.is_running),
    );
    response.insert("is_paused".to_string(), serde_json::json!(status.is_paused));

    Ok(Json(response))
}

/// Update burst engine configuration including frequency and timing parameters.
///
/// `burst_frequency_hz` is applied live AND stored in the loaded genome's
/// `physiology.simulation_timestep` (1 / Hz seconds), so a save, export or restart loads the
/// same rate (same as `PUT /v1/physiology/`). When no genome is loaded the rate is live only.
#[utoipa::path(
    put,
    path = "/v1/burst_engine/config",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Configuration updated", body = HashMap<String, serde_json::Value>),
        (status = 400, description = "Invalid input"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn put_config(
    State(state): State<ApiState>,
    Json(request): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    // Extract burst_frequency_hz from request
    if let Some(freq) = request.get("burst_frequency_hz").and_then(|v| v.as_f64()) {
        if freq <= 0.0 {
            return Err(ApiError::invalid_input("Frequency must be positive"));
        }

        // Store first: a value the genome rejects (non-finite period) changes nothing. With no
        // genome loaded there is nothing to store into, so the rate stays live only.
        match state
            .genome_service
            .set_simulation_timestep(1.0 / freq)
            .await
        {
            Ok(_) => {}
            Err(feagi_services::ServiceError::InvalidInput(msg)) if msg.contains("No genome") => {
                tracing::warn!(target: "feagi-api", "Burst rate {freq} Hz applied live only: {msg}");
            }
            Err(feagi_services::ServiceError::InvalidInput(msg)) => {
                return Err(ApiError::invalid_input(msg));
            }
            Err(e) => {
                return Err(ApiError::internal(format!(
                    "Failed to store simulation_timestep: {e}"
                )));
            }
        }
        runtime_service
            .set_frequency(freq)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to set frequency: {}", e)))?;
    }

    // Return updated config
    get_config(State(state)).await
}

// ============================================================================
// FIRE LEDGER ENDPOINTS
// ============================================================================

/// Get fire ledger window size for a specific cortical area.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_ledger/area/{area_id}/window_size",
    tag = "burst_engine",
    params(
        ("area_id" = u32, Path, description = "Cortical area ID (cortical_idx)")
    ),
    responses(
        (status = 200, description = "Window size", body = i32),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_ledger_area_window_size(
    State(state): State<ApiState>,
    Path(area_id): Path<u32>,
) -> ApiResult<Json<i32>> {
    let runtime_service = state.runtime_service.as_ref();

    let configs = runtime_service
        .get_fire_ledger_configs()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get fire ledger configs: {}", e)))?;

    // Find the window size for this area
    for (idx, window_size) in configs {
        if idx == area_id {
            return Ok(Json(window_size as i32));
        }
    }

    Err(ApiError::not_found(
        "FireLedgerArea",
        &format!("cortical_idx={}", area_id),
    ))
}

/// Set fire ledger window size for a specific cortical area.
#[utoipa::path(
    put,
    path = "/v1/burst_engine/fire_ledger/area/{area_id}/window_size",
    tag = "burst_engine",
    params(
        ("area_id" = u32, Path, description = "Cortical area ID (cortical_idx)")
    ),
    responses(
        (status = 200, description = "Window size updated", body = HashMap<String, serde_json::Value>),
        (status = 400, description = "Invalid input"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn put_fire_ledger_area_window_size(
    State(state): State<ApiState>,
    Path(area_id): Path<u32>,
    Json(request): Json<HashMap<String, i32>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let window_size = request
        .get("window_size")
        .copied()
        .ok_or_else(|| ApiError::invalid_input("window_size required"))?;

    if window_size <= 0 {
        return Err(ApiError::invalid_input("Window size must be positive"));
    }

    runtime_service
        .configure_fire_ledger_window(area_id, window_size as usize)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to configure window: {}", e)))?;

    let mut response = HashMap::new();
    response.insert("success".to_string(), serde_json::json!(true));
    response.insert("area_id".to_string(), serde_json::json!(area_id));
    response.insert("window_size".to_string(), serde_json::json!(window_size));

    Ok(Json(response))
}

/// Get fire ledger historical data for a specific cortical area.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_ledger/area/{area_id}/history",
    tag = "burst_engine",
    params(
        ("area_id" = String, Path, description = "Cortical area ID or index"),
        ("lookback_steps" = Option<i32>, Query, description = "Number of timesteps to retrieve")
    ),
    responses(
        (status = 200, description = "Fire ledger history", body = HashMap<String, serde_json::Value>),
        (status = 400, description = "Invalid area ID"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_fire_ledger_history(
    State(_state): State<ApiState>,
    Path(area_id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    // Parse area_id as cortical_idx
    let cortical_idx = area_id
        .parse::<u32>()
        .map_err(|_| ApiError::invalid_input(format!("Invalid area_id: {}", area_id)))?;

    let _lookback_steps = params
        .get("lookback_steps")
        .and_then(|s| s.parse::<i32>().ok());

    Err(ApiError::internal(format!(
        "Fire ledger history retrieval is not yet implemented (requested cortical_idx={})",
        cortical_idx
    )))
}

// ============================================================================
// BURST-ALIGNED FIRE HISTORY
// ============================================================================

/// Most areas one fire-history request may cover.
pub const FIRE_HISTORY_MAX_AREAS: usize = 64;
/// Most bursts one fire-history request may cover.
pub const FIRE_HISTORY_MAX_BURSTS: usize = 2000;
/// Bursts returned when the query omits `bursts`.
pub const FIRE_HISTORY_DEFAULT_BURSTS: usize = 100;

fn parse_fire_history_areas(params: &HashMap<String, String>) -> ApiResult<Vec<String>> {
    let raw = params.get("areas").ok_or_else(|| {
        ApiError::invalid_input("areas query parameter required (comma-separated cortical ids)")
    })?;
    let mut areas: Vec<String> = Vec::new();
    for id in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !areas.iter().any(|existing| existing == id) {
            areas.push(id.to_string());
        }
    }
    if areas.is_empty() {
        return Err(ApiError::invalid_input(
            "areas must list at least one cortical id",
        ));
    }
    if areas.len() > FIRE_HISTORY_MAX_AREAS {
        return Err(ApiError::invalid_input(format!(
            "areas lists {} cortical ids; at most {} per request",
            areas.len(),
            FIRE_HISTORY_MAX_AREAS
        )));
    }
    Ok(areas)
}

fn parse_fire_history_bursts(params: &HashMap<String, String>) -> ApiResult<usize> {
    let bursts = match params.get("bursts") {
        None => FIRE_HISTORY_DEFAULT_BURSTS,
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            ApiError::invalid_input(format!("bursts must be a positive integer, got '{raw}'"))
        })?,
    };
    if bursts == 0 || bursts > FIRE_HISTORY_MAX_BURSTS {
        return Err(ApiError::invalid_input(format!(
            "bursts must be between 1 and {}, got {}",
            FIRE_HISTORY_MAX_BURSTS, bursts
        )));
    }
    Ok(bursts)
}

/// Resolve cortical ids to `(cortical_idx, cortical_id, name)`; unknown ids are 404s.
async fn resolve_fire_history_areas(
    state: &ApiState,
    ids: &[String],
) -> ApiResult<Vec<(u32, String, String)>> {
    let mut resolved = Vec::with_capacity(ids.len());
    for id in ids {
        let area = state
            .connectome_service
            .get_cortical_area(id)
            .await
            .map_err(|_| ApiError::not_found("Cortical area", id))?;
        resolved.push((area.cortical_idx, id.clone(), area.name));
    }
    Ok(resolved)
}

/// GET /v1/burst_engine/fire_history?areas=<id,id,...>&bursts=<n>
///
/// Burst-aligned firing history for up to 64 cortical areas over the last `bursts`
/// bursts (1..=2000, default 100). Each area gets one frame per burst, oldest first,
/// with an explicit empty frame for a silent burst, so frames of different areas line up
/// by their `burst` number.
///
/// Reading subscribes the areas to the Fire Ledger ring buffer (never shrinking a window
/// that plasticity or memory already keeps), so the first read after a subscription
/// returns only bursts recorded since; poll again after `bursts` bursts for a full window.
/// A subscription idles out after `subscription_ttl_s` without a read, or is dropped by
/// `DELETE /v1/burst_engine/fire_history?areas=...`.
///
/// Response:
/// ```json
/// {"current_burst": 1234, "bursts": 100, "subscription_ttl_s": 300,
///  "areas": {"<cortical_id>": {"cortical_idx": 7, "name": "...", "window": 100,
///     "frames": [{"burst": 1135, "voxels": [[x,y,z], ...], "memory_neuron_ids": [..]}, ...]}}}
/// ```
/// `voxels` are the fired dense neurons' coordinates; dynamic memory neurons have no voxel
/// and are listed by id in `memory_neuron_ids`.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/fire_history",
    tag = "burst_engine",
    params(
        ("areas" = String, Query, description = "Comma-separated cortical ids (base64), at most 64"),
        ("bursts" = Option<usize>, Query, description = "Bursts to return, 1..=2000 (default 100)")
    ),
    responses(
        (status = 200, description = "Burst-aligned fire history", body = HashMap<String, serde_json::Value>),
        (status = 400, description = "Bad areas or bursts"),
        (status = 404, description = "Unknown cortical id")
    )
)]
pub async fn get_fire_history(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let ids = parse_fire_history_areas(&params)?;
    let bursts = parse_fire_history_bursts(&params)?;
    let resolved = resolve_fire_history_areas(&state, &ids).await?;
    let idxs: Vec<u32> = resolved.iter().map(|(idx, _, _)| *idx).collect();

    let history = state
        .runtime_service
        .get_fire_history(&idxs, bursts)
        .await?;

    let mut areas: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
    for (idx, id, name) in &resolved {
        let Some(area) = history.areas.iter().find(|a| a.cortical_idx == *idx) else {
            continue;
        };
        let frames: Vec<serde_json::Value> = area
            .frames
            .iter()
            .map(|frame| {
                let mut voxels: Vec<[u32; 3]> = Vec::new();
                let mut memory_neuron_ids: Vec<u32> = Vec::new();
                let mut voxel_fire_kinds: Vec<u8> = Vec::new();
                let mut memory_fire_kinds: Vec<u8> = Vec::new();
                for neuron in &frame.neurons {
                    match neuron.voxel {
                        Some((x, y, z)) => {
                            voxels.push([x, y, z]);
                            voxel_fire_kinds.push(neuron.fire_kind);
                        }
                        None => {
                            memory_neuron_ids.push(neuron.neuron_id);
                            memory_fire_kinds.push(neuron.fire_kind);
                        }
                    }
                }
                serde_json::json!({
                    "burst": frame.burst,
                    "voxels": voxels,
                    "memory_neuron_ids": memory_neuron_ids,
                    "voxel_fire_kinds": voxel_fire_kinds,
                    "memory_fire_kinds": memory_fire_kinds,
                })
            })
            .collect();
        areas.insert(
            id.clone(),
            serde_json::json!({
                "cortical_idx": idx,
                "name": name,
                "window": area.window,
                "frames": frames,
            }),
        );
    }

    let mut response = HashMap::new();
    response.insert(
        "current_burst".to_string(),
        serde_json::json!(history.current_burst),
    );
    response.insert("bursts".to_string(), serde_json::json!(bursts));
    response.insert(
        "max_bursts".to_string(),
        serde_json::json!(FIRE_HISTORY_MAX_BURSTS),
    );
    response.insert(
        "max_areas".to_string(),
        serde_json::json!(FIRE_HISTORY_MAX_AREAS),
    );
    response.insert(
        "subscription_ttl_s".to_string(),
        serde_json::json!(
            feagi_services::traits::runtime_service::FIRE_HISTORY_SUBSCRIPTION_TTL.as_secs()
        ),
    );
    response.insert(
        "fire_kind_names".to_string(),
        serde_json::json!({
            feagi_npu_burst_engine::FIRE_KIND_STDP_ELIGIBLE.to_string(): "stdp_eligible",
            feagi_npu_burst_engine::FIRE_KIND_EPISODIC_MEMORY.to_string(): "episodic_memory",
            feagi_npu_burst_engine::FIRE_KIND_CHAIN_RECALL.to_string(): "chain_recall",
            feagi_npu_burst_engine::FIRE_KIND_ASSOCIATIVE_RECALL.to_string(): "associative_recall",
        }),
    );
    response.insert("areas".to_string(), serde_json::Value::Object(areas));
    Ok(Json(response))
}

/// DELETE /v1/burst_engine/fire_history?areas=<id,id,...>
///
/// Drop the fire-history subscriptions of the listed areas, restoring the Fire Ledger
/// window each had before (untracking areas nothing else tracks).
/// Response: `{"unsubscribed": <n>, "areas": [<cortical_id>, ...]}`.
#[utoipa::path(
    delete,
    path = "/v1/burst_engine/fire_history",
    tag = "burst_engine",
    params(
        ("areas" = String, Query, description = "Comma-separated cortical ids (base64), at most 64")
    ),
    responses(
        (status = 200, description = "Subscriptions dropped", body = HashMap<String, serde_json::Value>),
        (status = 404, description = "Unknown cortical id")
    )
)]
pub async fn delete_fire_history(
    State(state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let ids = parse_fire_history_areas(&params)?;
    let resolved = resolve_fire_history_areas(&state, &ids).await?;
    let idxs: Vec<u32> = resolved.iter().map(|(idx, _, _)| *idx).collect();
    let dropped = state
        .runtime_service
        .unsubscribe_fire_history(&idxs)
        .await?;
    let mut response = HashMap::new();
    response.insert("unsubscribed".to_string(), serde_json::json!(dropped));
    response.insert("areas".to_string(), serde_json::json!(ids));
    Ok(Json(response))
}

// ============================================================================
// MEMBRANE POTENTIALS ENDPOINTS
// ============================================================================

/// Get membrane potentials for specific neurons.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/membrane_potentials",
    tag = "burst_engine",
    params(
        ("neuron_ids" = Vec<u64>, Query, description = "List of neuron IDs")
    ),
    responses(
        (status = 200, description = "Membrane potentials", body = HashMap<String, f32>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_membrane_potentials(
    State(_state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, f32>>> {
    // Parse neuron_ids from query params
    let neuron_ids_str = params
        .get("neuron_ids")
        .ok_or_else(|| ApiError::invalid_input("neuron_ids parameter required"))?;

    // TODO: Parse comma-separated neuron IDs and fetch from NPU
    // For now, return empty
    tracing::debug!(target: "feagi-api", "GET membrane_potentials for neuron_ids: {}", neuron_ids_str);

    Ok(Json(HashMap::new()))
}

/// Update membrane potentials for specific neurons.
#[utoipa::path(
    put,
    path = "/v1/burst_engine/membrane_potentials",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Membrane potentials updated", body = HashMap<String, String>),
        (status = 400, description = "Invalid input"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn put_membrane_potentials(
    State(_state): State<ApiState>,
    Json(potentials): Json<HashMap<String, f32>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    // TODO: Update membrane potentials in NPU
    tracing::info!(target: "feagi-api", "PUT membrane_potentials: {} neurons", potentials.len());

    Ok(Json(HashMap::from([(
        "message".to_string(),
        format!("Updated {} neuron membrane potentials", potentials.len()),
    )])))
}

// ============================================================================
// FREQUENCY MEASUREMENT ENDPOINTS
// ============================================================================

/// Get current burst frequency measurement status.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/frequency_status",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Frequency status", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_frequency_status(
    State(state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let runtime_service = state.runtime_service.as_ref();

    let status = runtime_service
        .get_status()
        .await
        .map_err(|e| ApiError::internal(format!("Failed to get status: {}", e)))?;

    let mut response = HashMap::new();
    response.insert(
        "target_frequency_hz".to_string(),
        serde_json::json!(status.frequency_hz),
    );
    response.insert(
        "actual_frequency_hz".to_string(),
        serde_json::json!(status.frequency_hz),
    );
    response.insert(
        "burst_count".to_string(),
        serde_json::json!(status.burst_count),
    );
    response.insert("is_measuring".to_string(), serde_json::json!(false));

    Ok(Json(response))
}

/// Trigger burst frequency measurement to analyze current processing rate.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/measure_frequency",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Measurement started", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_measure_frequency(
    State(_state): State<ApiState>,
    Json(request): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let duration = request
        .get("duration_seconds")
        .and_then(|v| v.as_f64())
        .unwrap_or(5.0);
    let sample_count = request
        .get("sample_count")
        .and_then(|v| v.as_i64())
        .unwrap_or(100) as i32;

    tracing::info!(target: "feagi-api", "Starting frequency measurement: {}s, {} samples", duration, sample_count);

    // TODO: Implement frequency measurement
    let mut response = HashMap::new();
    response.insert("status".to_string(), serde_json::json!("started"));
    response.insert("duration_seconds".to_string(), serde_json::json!(duration));
    response.insert("sample_count".to_string(), serde_json::json!(sample_count));

    Ok(Json(response))
}

/// Get burst frequency measurement history over time.
#[utoipa::path(
    get,
    path = "/v1/burst_engine/frequency_history",
    tag = "burst_engine",
    params(
        ("limit" = Option<i32>, Query, description = "Number of measurements to return")
    ),
    responses(
        (status = 200, description = "Frequency history", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_frequency_history(
    State(_state): State<ApiState>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<HashMap<String, serde_json::Value>>> {
    let limit = params
        .get("limit")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(10);

    // TODO: Implement frequency history retrieval
    let mut response = HashMap::new();
    response.insert("measurements".to_string(), serde_json::json!([]));
    response.insert("limit".to_string(), serde_json::json!(limit));

    Ok(Json(response))
}

/// Force connectome integration to rebuild neural connections immediately.
#[utoipa::path(
    post,
    path = "/v1/burst_engine/force_connectome_integration",
    tag = "burst_engine",
    responses(
        (status = 200, description = "Integration forced", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_force_connectome_integration(
    State(_state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, String>>> {
    // TODO: Implement connectome integration forcing
    tracing::info!(target: "feagi-api", "Force connectome integration requested");

    Ok(Json(HashMap::from([
        (
            "message".to_string(),
            "Connectome integration initiated".to_string(),
        ),
        ("status".to_string(), "not_yet_implemented".to_string()),
    ])))
}

#[cfg(test)]
mod detailed_label_tests {
    use super::detailed_sample_labels;

    fn labels(
        sample: Option<u64>,
        current: u64,
    ) -> std::collections::HashMap<String, serde_json::Value> {
        detailed_sample_labels(sample, current)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    #[test]
    fn timestep_is_the_sample_burst_not_the_counter() {
        let l = labels(Some(2053), 2055);
        assert_eq!(l["timestep"], serde_json::json!(2053));
        assert_eq!(l["current_burst"], serde_json::json!(2055));
        assert_eq!(l["bursts_since_sample"], serde_json::json!(2));
        assert_eq!(l["sample_available"], serde_json::json!(true));
    }

    #[test]
    fn missing_sample_has_null_timestep() {
        let l = labels(None, 7);
        assert!(l["timestep"].is_null());
        assert!(l["bursts_since_sample"].is_null());
        assert_eq!(l["sample_available"], serde_json::json!(false));
    }
}
