// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
 * FEAGI v1 Simulation API
 *
 * Endpoints for simulation control and stimulation
 * Maps to Python: feagi/api/v1/simulation.py
 */

use crate::common::ApiState;
use crate::common::{ApiError, ApiResult, Json, Path, Query, State};
// Removed - using crate::common::State instead
use serde_json::{json, Value};
use std::collections::HashMap;

// ============================================================================
// SIMULATION CONTROL
// ============================================================================

/// Upload a stimulation script for neural activity simulation.
#[utoipa::path(
    post,
    path = "/v1/simulation/upload/string",
    tag = "simulation",
    responses(
        (status = 200, description = "Stimulation script uploaded", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_stimulation_upload(
    State(_state): State<ApiState>,
    Json(request): Json<HashMap<String, Value>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    // Validate stimulation script is provided
    let _script = request
        .get("stimulation_script")
        .ok_or_else(|| ApiError::invalid_input("Missing 'stimulation_script' field"))?;

    // TODO: Upload and apply stimulation script
    tracing::info!(target: "feagi-api", "Stimulation script upload requested");

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Stimulation script uploaded successfully".to_string(),
    )])))
}

/// Reset simulation state to initial conditions.
#[utoipa::path(
    post,
    path = "/v1/simulation/reset",
    tag = "simulation",
    responses(
        (status = 200, description = "Simulation reset", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_reset(
    State(_state): State<ApiState>,
) -> ApiResult<Json<HashMap<String, String>>> {
    // TODO: Reset simulation state

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Simulation reset successfully".to_string(),
    )])))
}

/// Get simulation status including active state and running scripts.
#[utoipa::path(
    get,
    path = "/v1/simulation/status",
    tag = "simulation",
    responses(
        (status = 200, description = "Simulation status", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_status(State(_state): State<ApiState>) -> ApiResult<Json<HashMap<String, Value>>> {
    // TODO: Retrieve simulation status
    let mut response = HashMap::new();
    response.insert("active".to_string(), json!(false));
    response.insert("stimulation_running".to_string(), json!(false));

    Ok(Json(response))
}

/// Get simulation statistics including total stimulations and active scripts.
#[utoipa::path(
    get,
    path = "/v1/simulation/stats",
    tag = "simulation",
    responses(
        (status = 200, description = "Simulation statistics", body = HashMap<String, serde_json::Value>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_stats(State(_state): State<ApiState>) -> ApiResult<Json<HashMap<String, Value>>> {
    // TODO: Retrieve simulation statistics
    let mut response = HashMap::new();
    response.insert("total_stimulations".to_string(), json!(0));
    response.insert("active_scripts".to_string(), json!(0));

    Ok(Json(response))
}

/// Configure simulation parameters and behavior settings.
#[utoipa::path(
    post,
    path = "/v1/simulation/config",
    tag = "simulation",
    responses(
        (status = 200, description = "Simulation configured", body = HashMap<String, String>),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_config(
    State(_state): State<ApiState>,
    Json(_request): Json<HashMap<String, Value>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    // TODO: Apply simulation configuration

    Ok(Json(HashMap::from([(
        "message".to_string(),
        "Simulation configured successfully".to_string(),
    )])))
}

// ============================================================================
// BURST-INDEXED STIMULUS SCHEDULE
// ============================================================================

/// Schedule multi-area force-fire stimulation at burst offsets.
///
/// Contract:
/// - Request: `{ "entries": [ { "burst_offset": u64, "stimulation": { "<cortical id base64>":
///   [[x, y, z], ...], ... } } ] }`. `stimulation` has the shape of `stimulation_payload` in
///   `POST /v1/agent/manual_stimulation`; coordinates must be non-negative.
/// - Offsets resolve to ABSOLUTE burst indexes when the request is accepted: offset 0 is the
///   next burst. Entries fire in the burst loop through the manual-stimulation force-fire path,
///   so all areas of one entry land on the same burst. An entry that is already late fires on
///   the next burst, never earlier.
/// - Optional `"repeat": { "period_bursts": u64 }`: the entries replay every `period_bursts`
///   (entry fires at `offset + k * period_bursts`, k = 0, 1, 2, ...) until the schedule is
///   cancelled with DELETE. `period_bursts` must be greater than the span of the offsets (last
///   minus first `burst_offset`; 400 otherwise, and for 0), so a hold that starts later uses a
///   large `burst_offset` with a small period (offset D, period 1 holds from burst D on). A replay that is already late fires on the next burst and
///   missed slots are skipped, never queued up.
/// - Optional bounded repeat (both need `repeat`, are mutually exclusive, 400 otherwise):
///   `"repeat_until_burst": u64` is the last burst a replay may fire on (ABSOLUTE, INCLUSIVE;
///   must be at least the first entry's absolute burst), `"repeat_bursts": u64` (at least 1)
///   is a window of that many bursts counted from the first entry's burst (converted to
///   `repeat_until_burst` on acceptance: a period-1 single-entry schedule fires exactly that
///   many bursts). The end is enforced in the burst loop, so no burst past it fires, and the
///   schedule is removed once its last burst has been processed.
/// - Optional `"label": string` (1..64 characters after trimming), to cancel or renew a group.
/// - Each entry may carry `"potential": f32` (finite, > 0; default 100.0; 400 otherwise): the
///   membrane potential its forced neurons fire with. A probe that bypasses threshold and
///   refractory; a neuron that already fired naturally in that burst keeps its own potential.
/// - Caps (400 over the cap, naming the config key): active schedules
///   `burst_engine.stimulus_schedule_max_schedules`, voxels per schedule (all entries and
///   areas) `burst_engine.stimulus_schedule_max_voxels_per_schedule`.
/// - Response 200: `{ "schedule_id": u64, "start_burst": u64, "end_burst": u64 | null,
///   "repeat_until_burst": u64 | null, "label": string | null, "applied_potential": f32,
///   "applied_potentials": [f32] }` (`applied_potential` = the first entry's potential;
///   `applied_potentials` = one potential per entry, in request order, 100.0 when that entry
///   gave none). `end_burst` is the last entry of a
///   one-shot schedule, the repeat end of a bounded repeat, null for a repeat until cancelled.
///   `repeat_until_burst` and `label` are ALWAYS present and echo what was accepted, so a
///   client can tell a server that ignored them (key missing) from one that applied them.
///   400 on empty `entries`, unknown cortical area, invalid coordinate, an entry without
///   voxels, an invalid `repeat`, repeat end or label, or an exceeded cap.
/// - `DELETE /v1/simulation/stimulus_schedule/{schedule_id}` cancels the entries not yet fired
///   (`{ "schedule_id", "cancelled": true }`, 404 if not active).
/// - `DELETE /v1/simulation/stimulus_schedule?label=...` cancels every schedule with that
///   label (`{ "label", "cancelled": [ids] }`, empty list when none matched).
/// - `POST /v1/simulation/stimulus_schedule/{schedule_id}/renew` `{ "bursts": u64 }` and
///   `POST /v1/simulation/stimulus_schedule/renew` `{ "label", "bursts" }` move the repeat end
///   of bounded repeating schedules to the current burst plus `bursts`. Response
///   `{ "results": [ { "schedule_id", "renewed", "repeat_until_burst" | "error" } ] }`, one per
///   schedule; a schedule with no repeat end reports `renewed: false` with an error entry
///   instead of failing the call. 404 when no active schedule matches the id or label; 400 for
///   `bursts` 0.
/// - `GET /v1/simulation/stimulus_schedule` returns `{ "schedules": [ { "schedule_id",
///   "start_burst", "end_burst", "repeat_until_burst", "label", "remaining_entries",
///   "next_burst", "repeat" } ] }`. A one-shot schedule is removed once its last entry has
///   fired; a repeating one (`repeat: { "period_bursts" }`, `remaining_entries` = entries per
///   cycle, `next_burst` = next replay) stays until cancelled or past its repeat end.
/// - Schedules are cleared on genome load / connectome reset and when the burst engine stops,
///   and a deleted cortical area's scheduled injections are dropped (a schedule left empty is
///   removed).
#[utoipa::path(
    post,
    path = "/v1/simulation/stimulus_schedule",
    tag = "simulation",
    request_body = crate::v1::StimulusScheduleRequest,
    responses(
        (status = 200, description = "Schedule accepted", body = crate::v1::StimulusScheduleResponse),
        (status = 400, description = "Invalid schedule"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_stimulus_schedule(
    State(state): State<ApiState>,
    Json(request): Json<crate::v1::StimulusScheduleRequest>,
) -> ApiResult<Json<crate::v1::StimulusScheduleResponse>> {
    use feagi_services::traits::runtime_service::{
        StimulusRepeatEnd, StimulusScheduleEntry, StimulusScheduleRequest,
    };

    if request.entries.is_empty() {
        return Err(ApiError::invalid_input("'entries' must not be empty"));
    }
    let repeat_end = match (request.repeat_until_burst, request.repeat_bursts) {
        (None, None) => None,
        (Some(_), Some(_)) => {
            return Err(ApiError::invalid_input(
                "'repeat_until_burst' and 'repeat_bursts' are mutually exclusive",
            ))
        }
        (end, count) => {
            if request.repeat.is_none() {
                return Err(ApiError::invalid_input(
                    "'repeat_until_burst' and 'repeat_bursts' require 'repeat'",
                ));
            }
            match (end, count) {
                (Some(end), _) => Some(StimulusRepeatEnd::UntilBurst(end)),
                (_, Some(0)) => {
                    return Err(ApiError::invalid_input(
                        "'repeat_bursts' must be at least 1",
                    ))
                }
                (_, Some(count)) => Some(StimulusRepeatEnd::ForBursts(count)),
                (None, None) => None,
            }
        }
    };
    let limits = stimulus_schedule_limits()?;
    let mut entries = Vec::with_capacity(request.entries.len());
    let mut applied_potentials = Vec::with_capacity(request.entries.len());
    for (index, entry) in request.entries.into_iter().enumerate() {
        let potential = feagi_services::traits::agent_service::resolve_stimulation_potential(
            entry.potential,
            &format!("entries[{index}].potential"),
        )
        .map_err(ApiError::invalid_input)?;
        applied_potentials.push(potential);
        let mut areas = Vec::with_capacity(entry.stimulation.len());
        for (cortical_id, coordinates) in entry.stimulation {
            if !state
                .connectome_service
                .cortical_area_exists(&cortical_id)
                .await?
            {
                return Err(ApiError::invalid_input(format!(
                    "entries[{index}]: unknown cortical area '{cortical_id}'"
                )));
            }
            let mut voxels = Vec::with_capacity(coordinates.len());
            for coord in coordinates {
                match coord.as_slice() {
                    [x, y, z] if *x >= 0 && *y >= 0 && *z >= 0 => {
                        voxels.push((*x as u32, *y as u32, *z as u32, potential))
                    }
                    _ => {
                        return Err(ApiError::invalid_input(format!(
                            "entries[{index}]: area '{cortical_id}': coordinate {coord:?} must be \
                             non-negative [x, y, z]"
                        )))
                    }
                }
            }
            if !voxels.is_empty() {
                areas.push((cortical_id, voxels));
            }
        }
        if areas.is_empty() {
            return Err(ApiError::invalid_input(format!(
                "entries[{index}]: 'stimulation' has no voxels"
            )));
        }
        entries.push(StimulusScheduleEntry {
            burst_offset: entry.burst_offset,
            areas,
        });
    }

    let repeat_period_bursts = request.repeat.map(|r| r.period_bursts);
    if let Some(period) = repeat_period_bursts {
        // Cycles must not overlap: the period exceeds the span of the offsets (last minus
        // first), so a delayed hold needs only a period of 1 or more.
        let max_offset = entries.iter().map(|e| e.burst_offset).max().unwrap_or(0);
        let min_offset = entries.iter().map(|e| e.burst_offset).min().unwrap_or(0);
        let span = max_offset - min_offset;
        if period == 0 || period <= span {
            return Err(ApiError::invalid_input(format!(
                "'repeat.period_bursts' ({period}) must be greater than the span of the \
                 entries' burst_offset values ({span} = {max_offset} - {min_offset})"
            )));
        }
    }
    let receipt = state
        .runtime_service
        .schedule_stimulus(StimulusScheduleRequest {
            entries,
            repeat_period_bursts,
            repeat_end,
            label: request.label,
            limits,
        })
        .await?;
    Ok(Json(crate::v1::StimulusScheduleResponse {
        schedule_id: receipt.schedule_id,
        start_burst: receipt.start_burst,
        end_burst: receipt.end_burst,
        repeat_until_burst: receipt.repeat_until_burst,
        label: receipt.label,
        // `entries` is rejected when empty, and every accepted entry pushes one potential.
        applied_potential: applied_potentials[0],
        applied_potentials,
    }))
}

/// Caps for new stimulus schedules, read from the central FEAGI configuration.
fn stimulus_schedule_limits(
) -> ApiResult<feagi_services::traits::runtime_service::StimulusScheduleLimits> {
    let config = feagi_config::load_config(None, None).map_err(|e| {
        ApiError::internal(format!(
            "Failed to load FEAGI configuration for stimulus schedule limits: {e}"
        ))
    })?;
    Ok(
        feagi_services::traits::runtime_service::StimulusScheduleLimits {
            max_schedules: config.burst_engine.stimulus_schedule_max_schedules,
            max_voxels_per_schedule: config
                .burst_engine
                .stimulus_schedule_max_voxels_per_schedule,
        },
    )
}

/// Cancel a stimulus schedule; entries not yet fired are dropped.
#[utoipa::path(
    delete,
    path = "/v1/simulation/stimulus_schedule/{schedule_id}",
    tag = "simulation",
    params(("schedule_id" = u64, Path, description = "Schedule id from POST")),
    responses(
        (status = 200, description = "Schedule cancelled", body = HashMap<String, serde_json::Value>),
        (status = 404, description = "Schedule not active"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn delete_stimulus_schedule(
    State(state): State<ApiState>,
    Path(schedule_id): Path<u64>,
) -> ApiResult<Json<HashMap<String, Value>>> {
    if !state
        .runtime_service
        .cancel_stimulus_schedule(schedule_id)
        .await?
    {
        return Err(ApiError::not_found(
            "stimulus_schedule",
            &schedule_id.to_string(),
        ));
    }
    Ok(Json(HashMap::from([
        ("schedule_id".to_string(), json!(schedule_id)),
        ("cancelled".to_string(), json!(true)),
    ])))
}

/// Cancel every stimulus schedule with a label.
#[utoipa::path(
    delete,
    path = "/v1/simulation/stimulus_schedule",
    tag = "simulation",
    params(("label" = String, Query, description = "Label given at POST (trimmed, 1..64 characters)")),
    responses(
        (status = 200, description = "Schedules cancelled (possibly none)", body = crate::v1::StimulusScheduleCancelByLabelResponse),
        (status = 400, description = "Missing or invalid label"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn delete_stimulus_schedules_by_label(
    State(state): State<ApiState>,
    Query(query): Query<crate::v1::StimulusScheduleLabelQuery>,
) -> ApiResult<Json<crate::v1::StimulusScheduleCancelByLabelResponse>> {
    let cancelled = state
        .runtime_service
        .cancel_stimulus_schedules_by_label(&query.label)
        .await?;
    Ok(Json(crate::v1::StimulusScheduleCancelByLabelResponse {
        label: query.label.trim().to_string(),
        cancelled,
    }))
}

/// Map renew outcomes to the response; no match is a 404.
fn renew_response(
    results: Vec<feagi_services::traits::runtime_service::StimulusRenewResult>,
    what: &str,
    key: &str,
) -> ApiResult<Json<crate::v1::StimulusScheduleRenewResponse>> {
    if results.is_empty() {
        return Err(ApiError::not_found(what, key));
    }
    Ok(Json(crate::v1::StimulusScheduleRenewResponse {
        results: results
            .into_iter()
            .map(|r| match r.outcome {
                Ok(end) => crate::v1::StimulusScheduleRenewResult {
                    schedule_id: r.schedule_id,
                    renewed: true,
                    repeat_until_burst: Some(end),
                    error: None,
                },
                Err(error) => crate::v1::StimulusScheduleRenewResult {
                    schedule_id: r.schedule_id,
                    renewed: false,
                    repeat_until_burst: None,
                    error: Some(error),
                },
            })
            .collect(),
    }))
}

/// Renew one bounded repeating stimulus schedule.
#[utoipa::path(
    post,
    path = "/v1/simulation/stimulus_schedule/{schedule_id}/renew",
    tag = "simulation",
    params(("schedule_id" = u64, Path, description = "Schedule id from POST")),
    request_body = crate::v1::StimulusScheduleRenewRequest,
    responses(
        (status = 200, description = "Renew result (an unbounded schedule reports an error entry)", body = crate::v1::StimulusScheduleRenewResponse),
        (status = 400, description = "Invalid bursts"),
        (status = 404, description = "Schedule not active"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_stimulus_schedule_renew(
    State(state): State<ApiState>,
    Path(schedule_id): Path<u64>,
    Json(request): Json<crate::v1::StimulusScheduleRenewRequest>,
) -> ApiResult<Json<crate::v1::StimulusScheduleRenewResponse>> {
    use feagi_services::traits::runtime_service::StimulusRenewTarget;
    let results = state
        .runtime_service
        .renew_stimulus_schedules(StimulusRenewTarget::Id(schedule_id), request.bursts)
        .await?;
    renew_response(results, "stimulus_schedule", &schedule_id.to_string())
}

/// Renew every bounded repeating stimulus schedule with a label.
#[utoipa::path(
    post,
    path = "/v1/simulation/stimulus_schedule/renew",
    tag = "simulation",
    request_body = crate::v1::StimulusScheduleRenewByLabelRequest,
    responses(
        (status = 200, description = "One result per schedule with the label", body = crate::v1::StimulusScheduleRenewResponse),
        (status = 400, description = "Invalid label or bursts"),
        (status = 404, description = "No active schedule has the label"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn post_stimulus_schedule_renew_by_label(
    State(state): State<ApiState>,
    Json(request): Json<crate::v1::StimulusScheduleRenewByLabelRequest>,
) -> ApiResult<Json<crate::v1::StimulusScheduleRenewResponse>> {
    use feagi_services::traits::runtime_service::StimulusRenewTarget;
    let results = state
        .runtime_service
        .renew_stimulus_schedules(
            StimulusRenewTarget::Label(request.label.clone()),
            request.bursts,
        )
        .await?;
    renew_response(results, "stimulus_schedule label", request.label.trim())
}

/// List active stimulus schedules with their remaining entries.
#[utoipa::path(
    get,
    path = "/v1/simulation/stimulus_schedule",
    tag = "simulation",
    responses(
        (status = 200, description = "Active schedules", body = crate::v1::StimulusScheduleListResponse),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn get_stimulus_schedules(
    State(state): State<ApiState>,
) -> ApiResult<Json<crate::v1::StimulusScheduleListResponse>> {
    let schedules = state
        .runtime_service
        .list_stimulus_schedules()
        .await?
        .into_iter()
        .map(|s| crate::v1::StimulusScheduleInfo {
            schedule_id: s.schedule_id,
            start_burst: s.start_burst,
            end_burst: s.end_burst,
            repeat_until_burst: s.repeat_until_burst,
            label: s.label,
            remaining_entries: s.remaining_entries,
            next_burst: s.next_burst,
            repeat: s
                .repeat_period_bursts
                .map(|period_bursts| crate::v1::StimulusScheduleRepeat { period_bursts }),
        })
        .collect();
    Ok(Json(crate::v1::StimulusScheduleListResponse { schedules }))
}
