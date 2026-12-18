// Copyright 2025 Neuraville Inc.
// Licensed under the Apache License, Version 2.0

//! Simulation API DTOs
//!
//! Request/response types for simulation control and stimulation

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::ToSchema;

/// Stimulation script upload request
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulationUploadRequest {
    pub stimulation_script: HashMap<String, serde_json::Value>,
}

/// Simulation control request
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationControlRequest {
    pub config: HashMap<String, serde_json::Value>,
}

/// Simulation status response
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationStatusResponse {
    pub active: bool,
    pub stimulation_running: bool,
}

/// Simulation statistics response
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationStatsResponse {
    pub total_stimulations: u64,
    pub active_scripts: usize,
}

/// Generic success response
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SimulationSuccessResponse {
    pub message: String,
    pub success: bool,
}

/// One burst-indexed stimulation entry of a stimulus schedule.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleEntryRequest {
    /// Burst offset from the next burst (0 = next burst).
    pub burst_offset: u64,
    /// Same payload shape as `POST /v1/agent/manual_stimulation`'s `stimulation_payload`:
    /// cortical area id (base64) -> list of `[x, y, z]` voxel coordinates. Every area of one
    /// entry fires on the same burst.
    pub stimulation: HashMap<String, Vec<Vec<i32>>>,
    /// Membrane potential the entry's forced neurons fire with, one value for the whole entry.
    /// Optional; 100.0 when absent. Must be finite and greater than 0 (400 otherwise).
    ///
    /// This is a probe: it bypasses threshold and refractory period. A neuron that already
    /// fired naturally in that burst keeps its own potential. Mechanisms that read firing
    /// potential (for example MP-driven PSP or graded modulator drivers) see this value.
    /// A server that predates this field ignores it; check `applied_potential` in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub potential: Option<f32>,
}

/// Stimulus schedule request (`POST /v1/simulation/stimulus_schedule`)
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRequest {
    pub entries: Vec<StimulusScheduleEntryRequest>,
    /// Optional: replay the entries every `period_bursts` until cancelled (or until the repeat
    /// end below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<StimulusScheduleRepeat>,
    /// Optional, requires `repeat`: last burst a replay may fire on (ABSOLUTE burst index,
    /// INCLUSIVE). Must be at least the first entry's absolute burst. Mutually exclusive with
    /// `repeat_bursts`. A server that predates this field ignores it; check
    /// `repeat_until_burst` in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_until_burst: Option<u64>,
    /// Optional, requires `repeat`: number of bursts the repeat window lasts, counted from the
    /// first entry's burst (converted to `repeat_until_burst` when accepted, so a period-1
    /// single-entry schedule fires exactly this many bursts). At least 1. Mutually exclusive
    /// with `repeat_until_burst`. A server that predates this field ignores it; check
    /// `repeat_until_burst` in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_bursts: Option<u64>,
    /// Optional label (1..64 characters after trimming) to cancel or renew schedules as a
    /// group. A server that predates this field ignores it; check `label` in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Repeat settings of a stimulus schedule.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRepeat {
    /// Bursts between replays; must be greater than the span of the offsets (last minus first
    /// `burst_offset`), so a delayed hold is one offset with period 1. Entry `i`
    /// fires at `offset_i + k * period_bursts` for k = 0, 1, 2, ...
    pub period_bursts: u64,
}

/// Stimulus schedule receipt: absolute burst indexes of the first and last entry
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleResponse {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on: the last entry of a one-shot schedule, the repeat
    /// end of a bounded repeat, `null` for a repeat that runs until cancelled.
    pub end_burst: Option<u64>,
    /// Echo of the accepted inclusive repeat end (absolute burst); `null` unless the repeat is
    /// bounded. Always present, so a client can tell a server that ignored the request field
    /// (key missing) from one that applied it.
    pub repeat_until_burst: Option<u64>,
    /// Echo of the accepted label; `null` when none. Always present.
    pub label: Option<String>,
    /// Potential applied by the first entry (100.0 when it gave none). Kept for clients that
    /// read one value. Every entry is validated the same way; see `applied_potentials`.
    pub applied_potential: f32,
    /// One applied potential per request entry, in request order (100.0 when that entry gave
    /// none). Always serialized. A response with no such key is a server that predates the
    /// list; `applied_potential` is then the only echo and is the first entry's. Absent on
    /// decode means that older server, not a substitute list.
    #[serde(default)]
    pub applied_potentials: Vec<f32>,
}

/// One active stimulus schedule
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleInfo {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on; `null` for a repeat that runs until cancelled.
    pub end_burst: Option<u64>,
    /// Inclusive repeat end; `null` unless the repeat is bounded. Always present.
    pub repeat_until_burst: Option<u64>,
    /// Label; `null` when none. Always present.
    pub label: Option<String>,
    /// Entries that can still fire (for a repeating schedule: entries per cycle)
    pub remaining_entries: usize,
    /// Absolute burst of the next entry to fire
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_burst: Option<u64>,
    /// Present on a repeating schedule
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<StimulusScheduleRepeat>,
}

/// Active stimulus schedules (`GET /v1/simulation/stimulus_schedule`)
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleListResponse {
    pub schedules: Vec<StimulusScheduleInfo>,
}

/// Query of `DELETE /v1/simulation/stimulus_schedule`
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleLabelQuery {
    /// Label of the schedules to cancel (trimmed, 1..64 characters).
    pub label: String,
}

/// Response of `DELETE /v1/simulation/stimulus_schedule?label=...`
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleCancelByLabelResponse {
    pub label: String,
    /// Ids cancelled, ascending; empty when no schedule had the label.
    pub cancelled: Vec<u64>,
}

/// Body of `POST /v1/simulation/stimulus_schedule/{id}/renew`
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRenewRequest {
    /// Bursts to run from now: the repeat end moves to the current burst plus this (at least 1).
    pub bursts: u64,
}

/// Body of `POST /v1/simulation/stimulus_schedule/renew`
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRenewByLabelRequest {
    /// Label of the schedules to renew (trimmed, 1..64 characters).
    pub label: String,
    /// Bursts to run from now: the repeat end moves to the current burst plus this (at least 1).
    pub bursts: u64,
}

/// Renew outcome of one schedule
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRenewResult {
    pub schedule_id: u64,
    pub renewed: bool,
    /// New inclusive repeat end (absolute burst) when `renewed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_until_burst: Option<u64>,
    /// Why the schedule was not renewed (for example it has no repeat end).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Response of the renew endpoints: one entry per matching schedule.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StimulusScheduleRenewResponse {
    pub results: Vec<StimulusScheduleRenewResult>,
}

#[cfg(test)]
mod stimulus_potential_tests {
    use super::*;

    #[test]
    fn entry_potential_defaults_to_none_and_round_trips() {
        let e: StimulusScheduleEntryRequest =
            serde_json::from_str(r#"{"burst_offset":0,"stimulation":{}}"#).unwrap();
        assert_eq!(e.potential, None);
        let e: StimulusScheduleEntryRequest =
            serde_json::from_str(r#"{"burst_offset":0,"stimulation":{},"potential":0.25}"#)
                .unwrap();
        assert_eq!(e.potential, Some(0.25));
    }

    #[test]
    fn schedule_response_carries_applied_potential() {
        let r = StimulusScheduleResponse {
            schedule_id: 1,
            start_burst: 2,
            end_burst: Some(3),
            repeat_until_burst: None,
            label: None,
            applied_potential: 0.25,
            applied_potentials: vec![0.25, 0.5],
        };
        let value = serde_json::to_value(&r).unwrap();
        assert_eq!(value["applied_potential"], 0.25);
        assert_eq!(value["applied_potentials"], serde_json::json!([0.25, 0.5]));
    }

    #[test]
    fn schedule_response_without_the_list_is_an_older_server() {
        let old = serde_json::json!({
            "schedule_id": 1,
            "start_burst": 2,
            "end_burst": null,
            "repeat_until_burst": null,
            "label": null,
            "applied_potential": 0.25
        });
        let parsed: StimulusScheduleResponse = serde_json::from_value(old).unwrap();
        assert!(parsed.applied_potentials.is_empty());
        assert_eq!(parsed.applied_potential, 0.25);
    }

    #[test]
    fn schedule_response_always_carries_the_echo_keys() {
        let r = StimulusScheduleResponse {
            schedule_id: 1,
            start_burst: 2,
            end_burst: None,
            repeat_until_burst: None,
            label: None,
            applied_potential: 1.0,
            applied_potentials: vec![1.0],
        };
        let v = serde_json::to_value(&r).unwrap();
        assert!(v["repeat_until_burst"].is_null());
        assert!(v.as_object().unwrap().contains_key("repeat_until_burst"));
        assert!(v.as_object().unwrap().contains_key("label"));
    }

    #[test]
    fn request_repeat_end_and_label_default_to_none() {
        let r: StimulusScheduleRequest = serde_json::from_str(r#"{"entries":[]}"#).unwrap();
        assert!(r.repeat_until_burst.is_none() && r.repeat_bursts.is_none() && r.label.is_none());
        let r: StimulusScheduleRequest = serde_json::from_str(
            r#"{"entries":[],"repeat":{"period_bursts":1},"repeat_until_burst":9,"label":"a"}"#,
        )
        .unwrap();
        assert_eq!(r.repeat_until_burst, Some(9));
        assert_eq!(r.label.as_deref(), Some("a"));
    }
}
