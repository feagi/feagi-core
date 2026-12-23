//! Time with the clock and timers of Embassy, which each chip has its own driver for

use embassy_time::{Duration, Instant, Timer};
use feagi_basis::target_frequency::TargetFrequency;

/// The burst loop's schedule, by the same rules as the one with STD. In whole microseconds
pub(crate) struct EmbassyNPUTimings {
    when_next_burst: Instant,
    when_next_visualization: Instant,
}

impl EmbassyNPUTimings {
    /// The first burst runs immediately and sends visualization
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            when_next_burst: now,
            when_next_visualization: now,
        }
    }

    /// Schedules the next burst one period after the previous one, so the rate does not drift. If the previous tick ran over,
    /// schedules from now instead of bursting to catch up
    pub fn schedule_next_burst(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = (self.when_next_burst + period(burst_frequency)).max(Instant::now());
    }

    /// Schedules the next burst one period from now. For after a pause
    pub fn schedule_next_burst_from_now(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = Instant::now() + period(burst_frequency);
    }

    /// Returns true if visualization is due, and if so schedules the next one the same way as bursts
    pub fn take_visualization_due(&mut self, visualization_frequency: TargetFrequency) -> bool {
        let now = Instant::now();
        if now < self.when_next_visualization {
            return false;
        }
        self.when_next_visualization = (self.when_next_visualization + period(visualization_frequency)).max(now);
        true
    }

    /// Waits until the scheduled burst. Lets other tasks of the same executor run at least once, also if the burst is late
    pub async fn wait_for_next_burst(&self) {
        Timer::at(self.when_next_burst).await;
    }
}

fn period(frequency: TargetFrequency) -> Duration {
    // Can't fail, as a period is at most a day
    Duration::try_from(frequency.duration_between_ticks()).unwrap_or(Duration::MAX)
}
