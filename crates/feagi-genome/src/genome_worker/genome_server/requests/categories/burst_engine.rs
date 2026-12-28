//! Burst engine: control, status, timing, Fire Candidate List (FCL), Fire Queue (FQ),
//! fire ledger and sampler configuration of the neural processing loop.
//! Converted from the old `burst_engine` endpoints (reference only).

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::{BTreeMap, HashMap};

/// Action for the burst engine control message.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BurstEngineAction {
    /// Start the burst engine
    Start,
    /// Pause the burst engine
    Pause,
    /// Stop the burst engine
    Stop,
    /// Resume the burst engine (same as start)
    Resume,
}

/// The kinds of the old interface's start, stop and the like. Named here as generated errors would be
pub type CreateControlFeagiRequestMessageError = BurstNotRespondingError;
pub type CreateStartFeagiRequestMessageError = BurstNotRespondingError;
pub type CreateStopFeagiRequestMessageError = BurstNotRespondingError;
pub type CreateHoldFeagiRequestMessageError = BurstNotRespondingError;
pub type CreateResumeFeagiRequestMessageError = BurstNotRespondingError;
/// Errors of letting the bursts run or stand still. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum BurstNotRespondingError {
    #[error("The neural engine did not confirm this, so it is not known whether the brain is running. Make sure the body is stopped, then load the brain again. If that fails, restart FEAGI")]
    ConnectomeNotResponding,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for BurstNotRespondingError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of setting the simulation timestep. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum CreateSimulationTimestepFeagiRequestMessageError {
    #[error("The timestep must be greater than zero and at most 24 hours")]
    InvalidTimestep,
    #[error("The neural engine did not confirm the change, so it is not known whether the FEAGI refresh rate changed. Load the brain again. If that fails, restart FEAGI")]
    ConnectomeNotResponding,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateSimulationTimestepFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of changing the burst engine configuration. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditConfigFeagiRequestMessageError {
    #[error("The FEAGI refresh rate must be above 0 Hz, with at least one refresh every 24 hours")]
    InvalidFrequency,
    #[error("The neural engine did not confirm the change, so it is not known whether the FEAGI refresh rate changed. Load the brain again. If that fails, restart FEAGI")]
    ConnectomeNotResponding,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditConfigFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of the calls that read fires and neuron state. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum FireRecordError {
    #[error("areas must name 1 to 64 cortical areas")]
    InvalidAreas,
    #[error("bursts must be from 1 to 2000")]
    InvalidBursts,
    #[error("window_size must be from 1 to 2000")]
    InvalidWindowSize,
    #[error("fields names a field there is none of. The fields are consecutive_fire_count, consecutive_fire_limit, excitability, homeostat_regulated, homeostatic_leak_current, leak_coefficient, membrane_potential, mp_charge_accumulation, neuron_type, rate_ema, rate_target, refractory_countdown, refractory_period, resting_potential, snooze_period, threshold and threshold_limit")]
    UnknownField,
    #[error("No cortical area has one of the IDs")]
    CorticalAreaNotFound,
    #[error("No cortical area has this index")]
    AreaNotFound,
    #[error("The neural engine did not answer")]
    EngineUnavailable,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for FireRecordError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

pub type ReadFireHistoryFeagiRequestMessageError = FireRecordError;
pub type DeleteFireHistoryFeagiRequestMessageError = FireRecordError;
pub type ReadFireLedgerAreaWindowSizeFeagiRequestMessageError = FireRecordError;
pub type EditFireLedgerAreaWindowSizeFeagiRequestMessageError = FireRecordError;

/// What fired in one area in one burst
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FireHistoryFrame {
    pub burst: u32,
    pub voxels: Vec<[u32; 3]>,
    /// The numbers of the memories that fired, for a memory area
    pub memory_neuron_ids: Vec<u32>,
}

/// The fires of one area, oldest burst first
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FireHistoryArea {
    pub cortical_idx: u32,
    pub name: String,
    /// How many bursts are recorded for the area
    pub window: u32,
    pub frames: Vec<FireHistoryFrame>,
}

define_request_message_category! {
    category_name: "BurstEngine",
    base_path: "v1/burst_engine",
    category_description: "Control and inspect the burst engine (neural processing loop): status, timing, FCL, fire queue, fire ledger and sampler settings",
    read: {
        "FireHistory": {
            path: "fire_history",
            description: "Get what fired in the past bursts in up to 64 areas, and record them from now on. A reply holds as many bursts as fit in 18 kB",
            alloc_only: true,
            payload: {
                areas: String, "Base64 IDs of the areas, separated by commas, at most 64",
                bursts: Option<u32>, "How many of the newest bursts are wanted, 1 to 2000 (default 100)",
                since: Option<u32>, "The first burst wanted. Without it the newest that fit are answered",
                skip: Option<u64>, "Where the burst `since` goes on, as `next_skip` gave. Keep `areas` the same, in the same order, and add what fired to what you have. FEAGI keeps only recent bursts: if an area has no entry for this burst, what you have of it may be incomplete. No entry is not proof that nothing fired",
            },
            response: {
                current_burst: u32, "Bursts since the genome was loaded",
                bursts: u32,
                max_bursts: u32,
                max_areas: u32,
                subscription_ttl_s: u32, "A recording nobody reads for this long is dropped on the next fire history request",
                truncated: bool, "If not all bursts asked for fit in the reply",
                next_since: Option<u32>, "`since` of the next page",
                next_skip: Option<u64>, "`skip` of the next page, if a burst was too large for one page",
                areas: BTreeMap<String, FireHistoryArea>, "By Base64 ID",
            },
            error: ReadFireHistoryFeagiRequestMessageError,
        },
        "FireLedgerAreaWindowSize": {
            path: "fire_ledger/area/:area_id<u32>/window_size",
            path_item_descriptions: {
                area_id: "Cortical area index (cortical_idx)",
            },
            description: "Get how many bursts are recorded for a cortical area",
            alloc_only: true,
            response: {
                window_size: u32, "Bursts recorded, 0 for none",
            },
            error: ReadFireLedgerAreaWindowSizeFeagiRequestMessageError,
        },
        "SimulationTimestep": {
            path: "simulation_timestep",
            description: "Get the current simulation timestep in seconds",
            response: {
                simulation_timestep: f64, "Simulation timestep in seconds (1 / burst frequency)",
            },
        },
        "Stats": {
            path: "stats",
            description: "Get burst engine statistics including burst count and frequency",
            response: {
                burst_count: u64, "Total bursts since the genome was loaded",
                frequency_hz: f64, "Burst frequency in Hz",
                active: bool, "Whether the engine is running",
                paused: bool, "Whether the engine is paused",
                burst_time_average_ms: f64, "Average time a burst took, over the last full second, in milliseconds",
                burst_time_longest_ms: f64, "Longest time a burst took since the genome was loaded, in milliseconds",
                late_burst_count: u64, "Bursts that took longer than the time between two bursts, since the genome was loaded",
                late_by_average_ms: f64, "Average extra time of a late burst since the genome was loaded, in milliseconds",
                late_by_longest_ms: f64, "Longest extra time of a late burst since the genome was loaded, in milliseconds",
                skipped_visualization_count: u64, "Visualization frames that were due but found no free slot, since the genome was loaded",
            },
        },
        "Status": {
            path: "status",
            description: "Get burst engine status including active state, pause state and burst count",
            response: {
                active: bool, "Whether the engine is running",
                paused: bool, "Whether the engine is paused",
                burst_count: u64, "Total bursts since the genome was loaded",
                frequency_hz: f64, "Burst frequency in Hz",
            },
        },
        "BurstCounter": {
            path: "burst_counter",
            description: "Get the total number of bursts executed since the genome was loaded",
            response: {
                burst_count: u64, "Total bursts since the genome was loaded",
            },
        },
        "Config": {
            path: "config",
            description: "Get burst engine configuration including frequency and timing settings",
            response: {
                burst_frequency_hz: f64, "Burst frequency in Hz",
                burst_interval_seconds: f64, "Seconds between bursts",
                target_frequency_hz: f64, "Target burst frequency in Hz",
                is_running: bool, "Whether the engine is running",
                is_paused: bool, "Whether the engine is paused",
            },
        },
        "FrequencyStatus": {
            path: "frequency_status",
            description: "Get current burst frequency measurement status",
            response: {
                target_frequency_hz: f64, "Target burst frequency in Hz",
                actual_frequency_hz: f64, "Measured burst frequency in Hz",
                burst_count: u64, "Total bursts since the genome was loaded",
                is_measuring: bool, "Whether a measurement is in progress",
            },
        },
    },
    create: {
        "SimulationTimestep": {
            path: "simulation_timestep",
            description: "Set the simulation timestep in seconds (converted to burst frequency)",
            alloc_only: true,
            payload: {
                simulation_timestep: f64, "New simulation timestep in seconds",
            },
            response: {
                message: String, "Confirmation message",
            },
            error: CreateSimulationTimestepFeagiRequestMessageError,
        },
        "Control": {
            path: "control",
            description: "Control the burst engine with an action: start, pause, stop or resume",
            alloc_only: true,
            payload: {
                action: BurstEngineAction, "Action to perform",
            },
            response: {
                message: String, "Confirmation message",
            },
            error: BurstNotRespondingError,
        },
        "Start": {
            path: "start",
            description: "Start the bursts. The same as resume",
            alloc_only: true,
            response: {
                message: String, "Confirmation message",
            },
            error: BurstNotRespondingError,
        },
        "Stop": {
            path: "stop",
            description: "Stop the bursts. The same as hold, as the brain stays loaded",
            alloc_only: true,
            response: {
                message: String, "Confirmation message",
            },
            error: BurstNotRespondingError,
        },
        "Hold": {
            path: "hold",
            description: "Pause the burst engine temporarily",
            alloc_only: true,
            response: {
                message: String, "Confirmation message",
            },
            error: BurstNotRespondingError,
        },
        "Resume": {
            path: "resume",
            description: "Resume the burst engine after a pause",
            alloc_only: true,
            response: {
                message: String, "Confirmation message",
            },
            error: BurstNotRespondingError,
        },
    },
    edit: {
        "FireLedgerAreaWindowSize": {
            path: "fire_ledger/area/:area_id<u32>/window_size",
            path_item_descriptions: {
                area_id: "Cortical area index (cortical_idx)",
            },
            description: "Set how many bursts are recorded for a cortical area. The size set can be smaller than asked, if it does not fit",
            alloc_only: true,
            payload: {
                window_size: u32, "Bursts, 1 to 2000",
            },
            response: {
                success: bool,
                cortical_idx: u32,
                window_size: u32, "Bursts recorded now",
            },
            error: EditFireLedgerAreaWindowSizeFeagiRequestMessageError,
        },
        "Config": {
            path: "config",
            description: "Update burst engine configuration; returns the updated configuration",
            payload: {
                burst_frequency_hz: Option<f64>, "New burst frequency in Hz (must be positive)",
            },
            response: {
                burst_frequency_hz: f64, "Burst frequency in Hz",
                burst_interval_seconds: f64, "Seconds between bursts",
                target_frequency_hz: f64, "Target burst frequency in Hz",
                is_running: bool, "Whether the engine is running",
                is_paused: bool, "Whether the engine is paused",
            },
            error: EditConfigFeagiRequestMessageError,
        },
    },
    delete: {
        "FireHistory": {
            path: "fire_history",
            description: "Stop recording what fires in these areas",
            alloc_only: true,
            payload: {
                areas: String, "Base64 IDs of the areas, separated by commas, at most 64",
            },
            response: {
                unsubscribed: u32,
                areas: Vec<String>,
            },
            error: DeleteFireHistoryFeagiRequestMessageError,
        },
    },
}

// NOTES:
// - Bare-value responses wrapped: SimulationTimestep (f64), BurstCounter (u64), FireLedgerDefaultWindowSize/AreaWindowSize (i32).
// - MembranePotentials: old GET returned a bare map (wrapped as `potentials`); old PUT took a bare map body (wrapped as `potentials`).
// - MembranePotentials GET: `neuron_ids` kept as a comma-separated String (old code never parsed it).
// - Edit FireLedgerAreaWindowSize response field `area_id` renamed to `cortical_idx` to avoid clashing with the path param.
// - FireLedgerHistory: old handler always errored (unimplemented); `history` response is an untyped Value.
// - FrequencyHistory `measurements` is Vec<Value>; old code always returned an empty list.
// - FclNeuron/FireQueueNeuron: `cortical_idx`/`membrane_potential_at_fire` only present when found, so Option.
// - Control `action` typed as an enum; old code took a String and rejected unknown actions.
// - Integer widths for counts (usize in old code) mapped to u64; FireQueueAreaDetail coordinate types guessed as u32.
// - Many old handlers were stubs (fcl_reset, fcl_status, measure_frequency, force_connectome_integration, membrane_potentials).
