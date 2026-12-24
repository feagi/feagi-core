//! What the CPU engine measures about its own bursts, with its own clock

use burst_basis::metrics::{BurstEngineMetrics, BurstWindow};
use std::time::{Duration, Instant};

/// How much running time a window holds before the next one starts
const WINDOW_RUNNING_TIME: Duration = Duration::from_secs(1);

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
    /// Finishes the burst that started at `started` and counts it. Reads the clock once
    pub(super) fn finish_burst(&mut self, started: Instant) {
        let ended = Instant::now();
        let since_previous = self.previous_burst_end.map(|previous| ended.saturating_duration_since(previous));
        let bursts = self.metrics.bursts.saturating_add(1);
        record_burst(
            &mut self.metrics,
            bursts,
            ended.saturating_duration_since(started),
            self.time_budget,
            since_previous,
        );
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
}

/// Adds a burst to the metrics. `bursts_run` counts the bursts since the genome was loaded, this one included. Without a
/// time budget, no burst is late. `since_previous` is the time since the previous burst ended, or `None` for the first burst after the schedule
/// started again
fn record_burst(
    metrics: &mut BurstEngineMetrics,
    bursts_run: u64,
    burst_time: Duration,
    time_budget: Option<Duration>,
    since_previous: Option<Duration>,
) {
    metrics.bursts = bursts_run;
    metrics.burst_time_longest = metrics.burst_time_longest.max(burst_time);

    if let Some(late_by) = time_budget
        .and_then(|budget| burst_time.checked_sub(budget))
        .filter(|late_by| !late_by.is_zero())
    {
        metrics.late_bursts = metrics.late_bursts.saturating_add(1);
        metrics.late_by_total = metrics.late_by_total.saturating_add(late_by);
        metrics.late_by_longest = metrics.late_by_longest.max(late_by);
    }

    let window = &mut metrics.current_second;
    window.bursts = window.bursts.saturating_add(1);
    window.burst_time = window.burst_time.saturating_add(burst_time);
    window.running_time = window.running_time.saturating_add(since_previous.unwrap_or(burst_time));
    if window.running_time >= WINDOW_RUNNING_TIME {
        metrics.last_second = Some(*window);
        *window = BurstWindow::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: Duration = Duration::from_millis(10);

    fn millis(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// The next burst of the count
    fn record(metrics: &mut BurstEngineMetrics, burst_time: Duration, time_budget: Option<Duration>, since_previous: Option<Duration>) {
        record_burst(metrics, metrics.bursts + 1, burst_time, time_budget, since_previous);
    }

    /// Records `burst_times` as an engine at `BUDGET` would, where the next burst starts when the budget is up, or
    /// when the late one ends
    fn record_all(metrics: &mut BurstEngineMetrics, burst_times: impl IntoIterator<Item = Duration>) {
        for (index, burst_time) in burst_times.into_iter().enumerate() {
            record(metrics, burst_time, Some(BUDGET), (index > 0).then(|| burst_time.max(BUDGET)));
        }
    }

    /// 100 bursts take `late_time` against a budget of 10 ms, with `normal_between` normal ones of 4 ms after each
    fn pattern(late_time: Duration, normal_between: usize) -> impl Iterator<Item = Duration> {
        (0..100).flat_map(move |_| core::iter::once(late_time).chain(core::iter::repeat_n(millis(4), normal_between)))
    }

    #[test]
    fn record_burst_counts_100_late_bursts_in_all_three_patterns() {
        // 15 ms each, in a row
        let mut metrics = BurstEngineMetrics::default();
        record_all(&mut metrics, pattern(millis(15), 0));
        assert_eq!((metrics.bursts, metrics.late_bursts), (100, 100));
        assert_eq!((metrics.late_by_total, metrics.late_by_longest), (millis(500), millis(5)));
        assert_eq!(metrics.burst_time_longest, millis(15));

        // 15 ms each, with 9 normal bursts between
        let mut metrics = BurstEngineMetrics::default();
        record_all(&mut metrics, pattern(millis(15), 9));
        assert_eq!((metrics.bursts, metrics.late_bursts), (1000, 100));
        assert_eq!((metrics.late_by_total, metrics.late_by_longest), (millis(500), millis(5)));

        // 25 ms each, with 9 normal bursts between
        let mut metrics = BurstEngineMetrics::default();
        record_all(&mut metrics, pattern(millis(25), 9));
        assert_eq!((metrics.bursts, metrics.late_bursts), (1000, 100));
        assert_eq!((metrics.late_by_total, metrics.late_by_longest), (millis(1500), millis(15)));
        assert_eq!(metrics.burst_time_longest, millis(25));
    }

    #[test]
    fn a_burst_taking_exactly_its_budget_is_not_late() {
        let mut metrics = BurstEngineMetrics::default();
        record(&mut metrics, BUDGET, Some(BUDGET), None);
        assert_eq!((metrics.bursts, metrics.late_bursts, metrics.late_by_total), (1, 0, Duration::ZERO));
    }

    #[test]
    fn without_a_time_budget_no_burst_is_late() {
        let mut metrics = BurstEngineMetrics::default();
        record(&mut metrics, Duration::from_secs(60), None, None);
        assert_eq!((metrics.bursts, metrics.late_bursts, metrics.late_by_longest), (1, 0, Duration::ZERO));
        assert_eq!(metrics.burst_time_longest, Duration::from_secs(60));
    }

    /// 100 Hz asked, and each burst takes 25 ms against a budget of 10 ms, back to back. The measured rate is what
    /// the engine manages, 40 Hz
    #[test]
    fn a_slow_engine_measures_the_rate_it_manages() {
        let mut metrics = BurstEngineMetrics::default();
        record_all(&mut metrics, core::iter::repeat_n(millis(25), 100));
        assert_eq!(metrics.late_bursts, 100);

        let window = metrics.last_second.expect("a full second has passed");
        assert_eq!(
            (window.bursts, window.burst_time, window.running_time),
            (40, Duration::from_secs(1), Duration::from_secs(1))
        );
        // 100 bursts, the first one without anything before it, take 2.5 s: two full seconds and a half
        assert_eq!((metrics.current_second.bursts, metrics.current_second.running_time), (20, millis(500)));
        let rate = f64::from(window.bursts) / window.running_time.as_secs_f64();
        assert!((rate - 40.0).abs() < 1e-9, "{rate}");
    }

    /// A pause is the schedule starting again, which is `None` since the previous burst
    #[test]
    fn a_pause_is_not_counted_as_running_time() {
        let mut metrics = BurstEngineMetrics::default();
        record(&mut metrics, millis(4), Some(BUDGET), None);
        for _ in 0..9 {
            record(&mut metrics, millis(4), Some(BUDGET), Some(BUDGET));
        }
        assert_eq!(metrics.current_second.running_time, millis(4 + 90));

        // Paused for as long as it took, then started again
        record(&mut metrics, millis(4), Some(BUDGET), None);
        assert_eq!(
            (metrics.current_second.bursts, metrics.current_second.running_time),
            (11, millis(4 + 90 + 4))
        );
        assert_eq!(metrics.last_second, None);
    }

    #[test]
    fn windows_hold_a_second_of_running_time() {
        let mut metrics = BurstEngineMetrics::default();
        // 99 bursts of 10 ms are 990 ms: not yet
        for _ in 0..99 {
            record(&mut metrics, millis(1), Some(BUDGET), Some(BUDGET));
        }
        assert_eq!(metrics.last_second, None);
        assert_eq!(
            metrics.current_second,
            BurstWindow {
                bursts: 99,
                burst_time: millis(99),
                running_time: millis(990)
            }
        );

        // The 100th reaches a second, which becomes the last one, and a new one starts
        record(&mut metrics, millis(1), Some(BUDGET), Some(BUDGET));
        assert_eq!(
            metrics.last_second,
            Some(BurstWindow {
                bursts: 100,
                burst_time: millis(100),
                running_time: Duration::from_secs(1)
            })
        );
        assert_eq!(metrics.current_second, BurstWindow::default());

        // The counts since the genome was loaded go on
        record(&mut metrics, millis(1), Some(BUDGET), Some(BUDGET));
        assert_eq!(metrics.bursts, 101);
        assert_eq!(metrics.current_second.bursts, 1);

        // One burst that alone fills a second takes a window of its own
        let mut metrics = BurstEngineMetrics::default();
        record(&mut metrics, Duration::from_secs(3), None, None);
        assert_eq!(metrics.last_second.map(|window| window.running_time), Some(Duration::from_secs(3)));
    }
}
