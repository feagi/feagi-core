//! When the bursts of the burst loop come, by the clock of Embassy

use embassy_time::{Duration, Instant, Timer};
use crate::basis::target_frequency::TargetFrequency;

pub(super) struct BurstSchedule {
    when_next_burst: Instant,
}

impl BurstSchedule {
    /// The first burst runs immediately
    pub fn new() -> Self {
        Self {
            when_next_burst: Instant::now(),
        }
    }

    /// One period after the previous burst, so the rate does not drift. If the previous burst ran over, from now instead of
    /// bursting to catch up
    pub fn schedule_next_burst(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = (self.when_next_burst + period(burst_frequency)).max(Instant::now());
    }

    /// One period from now. For after a pause
    pub fn schedule_next_burst_from_now(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = Instant::now() + period(burst_frequency);
    }

    /// Lets other tasks of the same executor run at least once, also if the burst is late
    pub async fn wait_for_next_burst(&self) {
        Timer::at(self.when_next_burst).await;
    }
}

fn period(frequency: TargetFrequency) -> Duration {
    // Can't fail, as a period is at most a day
    Duration::try_from(frequency.duration_between_ticks()).unwrap_or(Duration::MAX)
}
