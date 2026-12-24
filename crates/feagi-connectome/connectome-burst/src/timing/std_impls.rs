//! Time implementations that require STD
use feagi_basis::target_frequency::TargetFrequency;
use std::time::{Duration, Instant};



/// The burst loop's schedule
pub(crate) struct NPUTimings {
    when_next_burst: Instant,
    when_next_visualization: Instant,
    waiter: BurstWaiter,
}

impl NPUTimings {

    /// The first burst runs immediately and sends visualization
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            when_next_burst: now,
            when_next_visualization: now,
            waiter: BurstWaiter::new(),
        }
    }

    /// Schedules the next burst one period after the previous one, so the rate does not drift. If
    /// the previous tick ran over, schedules from now instead of bursting to catch up
    pub fn schedule_next_burst(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = (
            self.when_next_burst
                + burst_frequency.duration_between_ticks()).max(Instant::now());
    }

    /// Schedules the next burst one period from now. For after a pause, where catching up makes
    /// doesnt sense
    pub fn schedule_next_burst_from_now(&mut self, burst_frequency: TargetFrequency) {
        self.when_next_burst = Instant::now() + burst_frequency.duration_between_ticks();
    }

    /// Returns true if visualization is due, and if so schedules the next one the same way as
    /// bursts. Only checked once per burst, so it never runs faster than the burst rate
    pub fn take_visualization_due(&mut self, visualization_frequency: TargetFrequency) -> bool {
        let now = Instant::now();
        if now < self.when_next_visualization {
            return false;
        }
        self.when_next_visualization = (self.when_next_visualization + visualization_frequency.duration_between_ticks()).max(now);
        true
    }

    /// Waits until the scheduled burst
    pub async fn wait_for_next_burst(&self) {
        self.waiter.wait_until(self.when_next_burst).await;
    }

}

// TODO use Futures to delay instead, we dont want to std sleep in async (even though currently its fine)

// Each system has its own wait, as their timers differ. The worker has its own thread, so every wait blocks
// that thread. Windows chooses its wait when the worker starts, the other systems when compiling
#[cfg(windows)]
use windows_wait::BurstWaiter;
#[cfg(not(windows))]
use sleep_halves_wait::BurstWaiter;

/// How long before a tick the sleeping stops and the spinning starts, where the wait sleeps in halves. The
/// last sleep still has half of this left when it should wake, so it can wake 1 ms late without missing the tick
const SPIN_MARGIN: Duration = Duration::from_millis(2);

/// Waits until `deadline` by sleeping half of the remaining time with `sleep`, again and again, until
/// `SPIN_MARGIN` before it, then spinning the rest. An OS wakes a thread late, and later the longer it sleeps
/// (macOS up to a quarter of the time, measured), so a single long sleep would need a long and costly spin after it
fn sleep_halves_then_spin<Sleep: FnMut(Duration)>(deadline: Instant, mut sleep: Sleep) {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining <= SPIN_MARGIN {
            break;
        }
        sleep(remaining / 2);
    }
    while Instant::now() < deadline {
        core::hint::spin_loop();
    }
}

/// macOS and Linux wake a sleeping thread close to on time, so the OS sleep is used directly
#[cfg(not(windows))]
mod sleep_halves_wait {
    use std::time::Instant;

    /// Waits for the bursts of one worker
    pub(crate) struct BurstWaiter;

    impl BurstWaiter {
        pub(crate) fn new() -> Self {
            Self
        }

        /// Waits until `deadline`, sleeping in halves with the OS sleep, then spinning
        pub(crate) async fn wait_until(&self, deadline: Instant) {
            super::sleep_halves_then_spin(deadline, std::thread::sleep);
        }
    }
}

/// Windows sleeps in coarse steps unless the timer asks for high resolution, which Windows 10 offers from
/// version 1803 on. Where that timer can be made, the wait sleeps in halves on it. Where it cannot, it falls
/// back to sleeping until 18 ms before the tick and spinning the rest.
///
/// Microsoft states no accuracy for either: the flag is meant for "time-critical situations when short
/// expiration delays on the order of a few milliseconds are unacceptable", and the accuracy of a timer "depends
/// on the capability of your hardware".
/// <https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createwaitabletimerexw>,
/// <https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimer>
#[cfg(windows)]
mod windows_wait {
    use core::ffi::c_void;
    use core::ptr;
    use std::time::{Duration, Instant};

    /// Waits for the bursts of one worker
    pub(crate) struct BurstWaiter {
        /// None where the high resolution timer could not be made
        timer: Option<HighResolutionTimer>,
    }

    impl BurstWaiter {
        pub(crate) fn new() -> Self {
            Self { timer: HighResolutionTimer::new() }
        }

        /// Waits until `deadline`, on the high resolution timer if there is one
        pub(crate) async fn wait_until(&self, deadline: Instant) {
            match &self.timer {
                Some(timer) => super::sleep_halves_then_spin(deadline, |duration| timer.sleep(duration)),
                None => wait_until_spinning_last_18_ms(deadline),
            }
        }
    }

    // TODO spin_sleep may also work

    /// How long before a tick `wait_until` stops sleeping and starts spinning. Uses normal
    /// OS sleep but swaps to hot-spin when the timing gets close
    const SPIN_MARGIN: Duration = Duration::from_millis(18); // cursory search shows windows cannot sleep shorter than this

    /// Waits until `deadline` by sleeping until `SPIN_MARGIN` before it, then spinning the rest. The
    /// worker has its own thread, so this blocks that thread
    fn wait_until_spinning_last_18_ms(deadline: Instant) {
        if let Some(sleep_for) = deadline
            .checked_duration_since(Instant::now())
            .and_then(|remaining| remaining.checked_sub(SPIN_MARGIN))
        {
            std::thread::sleep(sleep_for);
        }
        while Instant::now() < deadline {
            core::hint::spin_loop();
        }
    }

    // From the Windows headers (synchapi.h, winnt.h, winbase.h, winerror.h)
    const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
    const TIMER_MODIFY_STATE: u32 = 0x0000_0002;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateWaitableTimerExW(attributes: *const c_void, name: *const u16, flags: u32, desired_access: u32) -> *mut c_void;
        fn SetWaitableTimer(timer: *mut c_void, due_time: *const i64, period: i32, completion_routine: *const c_void, completion_argument: *const c_void, resume: i32) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    /// A one-shot, unnamed high resolution waitable timer, owned by one thread
    struct HighResolutionTimer {
        handle: *mut c_void,
    }

    impl HighResolutionTimer {
        /// None where Windows cannot make one, as before Windows 10 1803
        fn new() -> Option<Self> {
            // SAFETY: no attributes and no name are allowed, and the flags and access rights are documented values
            let handle = unsafe {
                CreateWaitableTimerExW(ptr::null(), ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_MODIFY_STATE | SYNCHRONIZE)
            };
            if handle.is_null() {
                None
            } else {
                Some(Self { handle })
            }
        }

        /// Sleeps for about `duration`. Falls back to the OS sleep if the timer fails
        fn sleep(&self, duration: Duration) {
            // Negative is relative, in steps of 100 ns
            let due_time: i64 = -((duration.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
            // SAFETY: the handle is a live timer with TIMER_MODIFY_STATE and SYNCHRONIZE, due_time outlives the
            // call, and no completion routine is given
            let waited = unsafe {
                SetWaitableTimer(self.handle, &due_time, 0, ptr::null(), ptr::null(), 0) != 0
                    && WaitForSingleObject(self.handle, INFINITE) == WAIT_OBJECT_0
            };
            if !waited {
                std::thread::sleep(duration);
            }
        }
    }

    impl Drop for HighResolutionTimer {
        fn drop(&mut self) {
            // SAFETY: the handle is owned by this timer and closed only here
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(test)]
mod wait_timing_report {
    //! Measures the wait between bursts on the system it runs on. Reports and never fails on the numbers, as
    //! they depend on the machine. Ignored by default; CI runs it with
    //! `cargo test -p connectome-burst --features std --lib burst_wait_timing_report -- --ignored --nocapture`.
    //! When `GITHUB_STEP_SUMMARY` is set, the table is added to the run's summary as well
    use super::NPUTimings;
    use feagi_basis::target_frequency::TargetFrequency;
    use std::io::Write;
    use std::task::{Context, Poll, Waker};
    use std::time::{Duration, Instant};

    const RATES_HZ: [f64; 3] = [30.0, 60.0, 100.0];

    #[test]
    #[ignore = "measures for several seconds; run on purpose"]
    fn burst_wait_timing_report() {
        let seconds: f64 = std::env::var("WAIT_TIMING_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(5.0);
        let mut table = format!(
            "### Wait between bursts on {} ({} s per rate)\n\n| Rate | Bursts | Late, median | Late, 99% | Late, worst | CPU of the waiting thread |\n|---|---|---|---|---|---|\n",
            std::env::consts::OS, seconds
        );
        for hz in RATES_HZ {
            table.push_str(&measure_rate(hz, Duration::from_secs_f64(seconds)));
        }
        println!("{table}");
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            let mut file = std::fs::OpenOptions::new().append(true).create(true).open(path).expect("open the step summary");
            writeln!(file, "{table}").expect("write the step summary");
        }
    }

    /// Runs the burst loop's schedule and wait with empty bursts for `length`, returning one table row
    fn measure_rate(hz: f64, length: Duration) -> String {
        let frequency = TargetFrequency::new_from_frequency(hz).expect("a valid rate");
        let mut timings = NPUTimings::new();
        let mut lateness: Vec<Duration> = Vec::new();
        let cpu_start = thread_cpu_time();
        let start = Instant::now();
        while start.elapsed() < length {
            timings.schedule_next_burst(frequency);
            run_now(timings.wait_for_next_burst());
            lateness.push(Instant::now().saturating_duration_since(timings.when_next_burst));
        }
        let wall = start.elapsed();
        let cpu = match (cpu_start, thread_cpu_time()) {
            (Some(before), Some(after)) => format!("{:.1}% of a core", 100.0 * (after - before).as_secs_f64() / wall.as_secs_f64()),
            _ => "not measured on this system".to_string(),
        };
        lateness.sort();
        let at = |fraction: f64| lateness[((lateness.len() - 1) as f64 * fraction).round() as usize];
        format!(
            "| {hz} Hz | {} | {} | {} | {} | {cpu} |\n",
            lateness.len(),
            micros(at(0.5)),
            micros(at(0.99)),
            micros(at(1.0))
        )
    }

    fn micros(duration: Duration) -> String {
        format!("{:.1} µs", duration.as_secs_f64() * 1e6)
    }

    /// The wait never returns Pending, as it blocks its thread, so one poll finishes it
    fn run_now<F: core::future::Future<Output = ()>>(future: F) {
        let mut future = std::pin::pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(future.as_mut().poll(&mut context), Poll::Ready(())), "the wait did not finish in one poll");
    }

    /// CPU time used by this thread so far
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn thread_cpu_time() -> Option<Duration> {
        #[repr(C)]
        struct Timespec {
            seconds: i64,
            nanoseconds: i64,
        }
        extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        #[cfg(target_os = "linux")]
        const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
        #[cfg(target_os = "macos")]
        const CLOCK_THREAD_CPUTIME_ID: i32 = 16;
        let mut time = Timespec { seconds: 0, nanoseconds: 0 };
        // SAFETY: time is a valid timespec for a 64 bit target, which the clock fills in
        let result = unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut time) };
        (result == 0).then(|| Duration::new(time.seconds as u64, time.nanoseconds as u32))
    }

    /// CPU time used by this thread so far
    #[cfg(windows)]
    fn thread_cpu_time() -> Option<Duration> {
        use core::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut c_void;
            fn GetThreadTimes(thread: *mut c_void, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        let (mut creation, mut exit, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: the pseudo handle of the current thread is always valid, and each FILETIME is 64 bits
        let result = unsafe { GetThreadTimes(GetCurrentThread(), &mut creation, &mut exit, &mut kernel, &mut user) };
        // In steps of 100 ns
        (result != 0).then(|| Duration::from_nanos((kernel + user) * 100))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    fn thread_cpu_time() -> Option<Duration> {
        None
    }
}
