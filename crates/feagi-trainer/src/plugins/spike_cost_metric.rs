//! Spike cost metric axis: scores a [`SpikeCostObservation`] of counter deltas collected during a run.

use crate::contracts::common::PluginRef;
use crate::error::TrainerError;
use crate::plugins::MetricResult;

/// Spike telemetry of one window as exact deltas of monotonic counters read at its ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpikeCostObservation {
    /// Total neurons that fired across the whole network during the window
    /// (`end_cumulative_spikes - start_cumulative_spikes`).
    pub spikes_delta: u64,
    /// Number of bursts processed during the window (`end_burst - start_burst`). Must be > 0.
    pub bursts_delta: u64,
    /// Total neuron count of the network under test — the spike-density denominator. Must be > 0.
    pub network_neuron_count: u64,
}

/// Scores spike telemetry into hardware cost metrics; pure, never reads the runtime.
pub trait SpikeCostMetricPack {
    /// Identifies this metric pack (axis provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Aggregate cost metrics; zero bursts or neurons is an error, never a fallback.
    fn evaluate(&self, observation: &SpikeCostObservation) -> Result<MetricResult, TrainerError>;
}
