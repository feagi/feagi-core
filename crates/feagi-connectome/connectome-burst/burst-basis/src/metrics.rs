//! What a burst engine measures about its own bursts. Plain data on `core::time::Duration`, so any engine,
//! on any clock, can fill it in

use core::time::Duration;

/// What a burst engine has measured since its genome was loaded
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BurstEngineMetrics {
    /// Wraps around, so a reader that waits for a burst compares by difference
    pub bursts: u32,
    pub burst_time_longest: Duration,
    /// Bursts that took longer than the time they were given, and by how much
    pub late_bursts: u32,
    pub late_by_total: Duration,
    pub late_by_longest: Duration,
    /// Visualizations that were due, but found no free slot
    pub visualizations_skipped: u32,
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
