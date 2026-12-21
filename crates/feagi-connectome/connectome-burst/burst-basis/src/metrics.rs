//! What a burst engine measures about its own bursts. Plain data on `core::time::Duration`, so any engine,
//! on any clock, can fill it in

use core::time::Duration;

/// How much running time a window holds before the next one starts
const WINDOW_RUNNING_TIME: Duration = Duration::from_secs(1);

/// What a burst engine has measured since its genome was loaded
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BurstEngineMetrics {
    pub bursts: u64,
    pub burst_time_longest: Duration,
    /// Bursts that took longer than the time they were given, and by how much
    pub late_bursts: u64,
    pub late_by_total: Duration,
    pub late_by_longest: Duration,
    /// Visualizations that were due, but found no free slot
    pub visualizations_skipped: u64,
    /// How many times a learned mapping first refused a new link for lack of room, which is when it is found to be full. It counts events, so it never goes down, also not when a mapping is
    /// removed. Worked out when the metrics are asked for, not in a burst
    pub learned_mappings_filled: u32,
    /// The last full second, or `None` until there was one
    pub last_second: Option<BurstWindow>,
    /// What has been measured since then
    pub current_second: BurstWindow,
}

/// The bursts of one stretch of running time
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BurstWindow {
    pub bursts: u32,
    pub burst_time: Duration,
    pub running_time: Duration,
}

impl BurstEngineMetrics {
    /// For engines to call after each burst. Takes durations, so it fits any clock. Without a time budget,
    /// no burst is late. `since_previous` is the time since the previous burst ended, or `None` for the first
    /// burst after the schedule started again
    pub fn record_burst(&mut self, burst_time: Duration, time_budget: Option<Duration>, since_previous: Option<Duration>) {
        self.bursts = self.bursts.saturating_add(1);
        self.burst_time_longest = self.burst_time_longest.max(burst_time);

        if let Some(late_by) = time_budget.and_then(|budget| burst_time.checked_sub(budget)).filter(|late_by| !late_by.is_zero()) {
            self.late_bursts = self.late_bursts.saturating_add(1);
            self.late_by_total = self.late_by_total.saturating_add(late_by);
            self.late_by_longest = self.late_by_longest.max(late_by);
        }

        let window = &mut self.current_second;
        window.bursts = window.bursts.saturating_add(1);
        window.burst_time = window.burst_time.saturating_add(burst_time);
        window.running_time = window.running_time.saturating_add(since_previous.unwrap_or(burst_time));
        if window.running_time >= WINDOW_RUNNING_TIME {
            self.last_second = Some(*window);
            *window = BurstWindow::default();
        }
    }
}
