//! What the CPU engine measures about its own bursts, with its own clock

use burst_basis::metrics::BurstEngineMetrics;
use std::time::{Duration, Instant};

/// Lives in the connectome, as the command handlers only reach the allocator and the connectome data
#[derive(Debug, Default)]
pub struct BurstMeasurements {
    pub(super) metrics: BurstEngineMetrics,
    /// How long a burst may take, once whatever schedules the bursts has said. Without it no burst is late
    time_budget: Option<Duration>,
    /// When the previous burst ended. `None` for the first burst after the schedule started again
    previous_burst_end: Option<Instant>,
}

impl BurstMeasurements {
    /// Finishes the burst that started at `started`. Reads the clock once
    pub(super) fn finish_burst(&mut self, started: Instant) {
        let ended = Instant::now();
        let since_previous = self.previous_burst_end.map(|previous| ended.saturating_duration_since(previous));
        self.metrics.record_burst(ended.saturating_duration_since(started), self.time_budget, since_previous);
        self.previous_burst_end = Some(ended);
    }

    /// Sets how long a burst may take. The schedule starts again, so the time since the previous burst is not
    /// running time
    pub(super) fn set_time_budget(&mut self, time_budget: Duration) {
        self.time_budget = Some(time_budget);
        self.previous_burst_end = None;
    }

    /// For a new genome. The time budget belongs to the schedule, not the genome, so it is kept
    pub(super) fn start_over(&mut self) {
        self.metrics = BurstEngineMetrics::default();
        self.previous_burst_end = None;
    }

    /// Counts a visualization that was due but found no free slot
    pub(super) fn count_visualization_skipped(&mut self) {
        self.metrics.visualizations_skipped = self.metrics.visualizations_skipped.saturating_add(1);
    }

    /// Bursts since the genome was loaded, without one that is running
    pub(super) fn bursts_run(&self) -> u64 {
        self.metrics.bursts
    }

    /// Bursts since the genome was loaded, for what is left to chance. Only goes round after 2^32 bursts, unlike the burst index
    pub(super) fn bursts_for_random(&self) -> u32 {
        self.metrics.bursts as u32
    }
}
