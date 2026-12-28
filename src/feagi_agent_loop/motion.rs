//! Whether the brain may move the body: only once a person or the program allowed it, once per registration. With the
//! stop timer it is also lost unless the brain keeps showing that it runs and gets what the agent sends
//!
//! No `std`, heap or clock: time is counted from a start the caller picks, so a program that stands still runs out too

use crate::feagi_agent_loop::agent_loop::{silence_of, SLOW_BRAIN_US};
use crate::feagi_agent_loop::frames::{is_newer, max_data_age_ms};
use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;

use crate::feagi_agent_loop::frames::BURSTS_AFTER_PAUSE;

/// How many send times are remembered
const SENT_REMEMBERED: usize = 16;
/// Send times are remembered at least this far apart, so that they reach back far enough at any send rate. Further
/// apart for a slow brain, whose used frames are older
const BETWEEN_REMEMBERED: Duration = Duration::from_millis(50);
/// Up to this stop time the slowest brain and the age limit of data are those of 6 bursts a second
const SHORT_STOP_TIME: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy)]
struct Pause {
    /// If it may show anything: something new was used since the pause before
    counts: bool,
    bursts_left: u8,
    last_burst: Option<u32>,
}

#[derive(Debug)]
pub struct Motion {
    /// The stop timer, if the body turned it on: how long it may go on without its brain
    stop_after: Option<Duration>,
    registered: bool,
    /// A person paused the brain. Only kept without a stop timer, as with one the permission ends
    held: bool,
    /// The brain is too slow for the stop time
    too_slow: bool,
    allowed: bool,
    /// A look found the permission run out. It stays ended, also if a frame that came before is read later
    found_run_out: AtomicBool,
    /// The last look at what arrived
    looked: Option<Duration>,
    /// The permission was given again since [`Self::take_allowed_anew`]
    allowed_anew: bool,
    /// Until when the brain has shown that it runs
    runs_until: Option<Duration>,
    /// Until when what the brain used shows that it gets what is sent
    answers_until: Option<Duration>,
    /// The newest sensor frame the brain used, and if that was since its last own pause ended
    used: Option<u32>,
    used_since_pause: bool,
    /// Sensor frames and when they were sent, the oldest at `oldest`
    sent: [Option<(u32, Duration)>; SENT_REMEMBERED],
    oldest: usize,
    between: Duration,
    /// The brain's own pause, from its first frame until a sensor frame is used again
    pause: Option<Pause>,
}

impl Default for Motion {
    fn default() -> Self {
        Self::new()
    }
}

impl Motion {
    /// Not allowed, and no brain heard of
    pub const fn new() -> Self {
        Self {
            stop_after: None,
            registered: false,
            held: false,
            too_slow: false,
            allowed: false,
            found_run_out: AtomicBool::new(false),
            looked: None,
            allowed_anew: false,
            runs_until: None,
            answers_until: None,
            used: None,
            used_since_pause: false,
            sent: [None; SENT_REMEMBERED],
            oldest: 0,
            between: BETWEEN_REMEMBERED,
            pause: None,
        }
    }

    /// For a new connection, or without one
    pub fn reset(&mut self) {
        *self = Self { stop_after: self.stop_after, ..Self::new() };
    }

    /// For a registration that was accepted, after [`Self::reset`]
    pub fn registered(&mut self) {
        self.registered = true;
    }

    /// Turns the stop timer on: the permission ends `after` this long without the brain. It also ends now
    pub fn stop_without_brain(&mut self, after: Duration) {
        self.stop_after = Some(after);
        self.held = false;
        // What showed with another limit shows nothing
        (self.runs_until, self.answers_until) = (None, None);
        self.block();
    }

    pub fn has_stop_timer(&self) -> bool {
        self.stop_after.is_some()
    }

    /// If the brain is too slow for the stop time, so that it isn't allowed to move the body
    pub fn is_brain_too_slow(&self) -> bool {
        self.too_slow
    }

    /// The time between bursts, as heard. A brain that became too slow for the stop time ends the permission
    pub fn burst_period(&mut self, microseconds: u32) {
        self.too_slow = self.stop_after.is_some_and(|after| {
            if after <= SHORT_STOP_TIME {
                microseconds > SLOW_BRAIN_US
            } else {
                Duration::from_micros(u64::from(microseconds)).saturating_mul(3) > after
            }
        });
        self.allowed &= !self.too_slow;
    }

    /// How long without a burst until the brain counts as silent
    pub fn silent_after(&self, microseconds_between_bursts: u32) -> Duration {
        match self.stop_after {
            Some(after) if !self.too_slow => after,
            _ => silence_of(microseconds_between_bursts),
        }
    }

    /// How long a sensor frame the brain got shows that the path to it holds, from when it was sent. A cut towards the
    /// brain shows only here, so never longer than the silence rule
    pub fn proof_limit(&self, microseconds_between_bursts: u32) -> Duration {
        let age = Duration::from_millis(u64::from(max_data_age_ms(microseconds_between_bursts)));
        match self.stop_after {
            Some(after) if after > SHORT_STOP_TIME => after,
            Some(after) => age.min(after),
            None => age.min(silence_of(microseconds_between_bursts)),
        }
    }

    /// Somebody paused the brain
    pub fn pause(&mut self) {
        match self.stop_after {
            Some(_) => self.block(),
            None => self.held = true,
        }
    }

    /// The brain runs
    pub fn resume(&mut self) {
        self.held = false;
    }

    /// The brain fell silent
    pub fn silent(&mut self) {
        if self.stop_after.is_some() {
            self.block();
        }
    }

    /// Ends the permission
    pub fn block(&mut self) {
        self.allowed = false;
    }

    /// Lets the brain move the body from now on. False, and nothing changes, without a registration, and with a stop timer
    /// while no brain that is fast enough is there to do it
    pub fn allow(&mut self, now: Duration) -> bool {
        if self.stop_after.is_none() {
            self.allowed_anew |= self.registered && !self.allowed;
            self.allowed |= self.registered;
            return self.registered;
        }
        let is_there = self.is_proven(now) && !self.too_slow;
        let found = self.found_run_out.get_mut();
        // A permission that ran out stays ended, also before a look found it
        *found |= self.allowed && !is_there;
        self.allowed &= !*found;
        self.allowed_anew |= is_there && !self.allowed;
        self.allowed |= is_there;
        *found &= !is_there;
        self.looked = Some(now);
        is_there
    }

    /// If the permission was given since this was last asked: what fired before it must not be applied
    pub fn take_allowed_anew(&mut self) -> bool {
        core::mem::take(&mut self.allowed_anew)
    }

    /// Without a stop timer false only before [`Self::allow`] and while somebody paused the brain. With one, once false
    /// because the permission ran out, it stays false until [`Self::allow`]
    pub fn may_move(&self, now: Duration) -> bool {
        if self.stop_after.is_none() {
            return self.allowed && !self.held;
        }
        if self.allowed && !self.is_proven(now) {
            self.found_run_out.store(true, Ordering::Relaxed);
        }
        self.allowed && !self.found_run_out.load(Ordering::Relaxed)
    }

    /// Whether the program didn't look for `this_long` or longer, before [`Self::look`] notes this look
    pub fn not_looked_for(&self, now: Duration, this_long: Duration) -> bool {
        self.looked.is_some_and(|at| now.saturating_sub(at) >= this_long)
    }

    /// What arrived is looked at. A program that didn't look for longer than `lasts`, which is how long a proof lasts,
    /// loses the permission, whatever waits to be read
    pub fn look(&mut self, now: Duration, lasts: Duration) {
        self.allowed &= self.stop_after.is_none() || self.looked.is_none_or(|at| now.saturating_sub(at) <= lasts);
        self.looked = Some(now);
    }

    fn is_proven(&self, now: Duration) -> bool {
        self.runs_until.is_some_and(|until| now < until) && self.answers_until.is_some_and(|until| now < until)
    }

    /// The permission that ran out stays ended, whatever comes now
    fn end_if_run_out(&mut self, now: Duration) {
        if self.stop_after.is_none() {
            return;
        }
        self.allowed &= !*self.found_run_out.get_mut() && self.is_proven(now);
    }

    /// The brain showed a burst, which holds until `until`
    pub fn runs(&mut self, until: Duration, now: Duration) {
        self.end_if_run_out(now);
        self.runs_until = Some(until);
    }

    /// A sensor frame was sent
    pub fn sent(&mut self, sequence: u32, now: Duration) {
        let newest = (self.oldest + SENT_REMEMBERED - 1) % SENT_REMEMBERED;
        if self.sent[newest].is_some_and(|(_, at)| now.saturating_sub(at) < self.between) {
            return;
        }
        self.sent[self.oldest] = Some((sequence, now));
        self.oldest = (self.oldest + 1) % SENT_REMEMBERED;
    }

    /// The brain used the sensor frame `sequence` and those before it, which shows for `limit` from when it was sent that
    /// the brain gets what is sent
    pub fn used(&mut self, sequence: u32, limit: Duration, now: Duration) {
        self.end_if_run_out(now);
        self.used_since_pause |= self.used != Some(sequence);
        self.used = Some(sequence);
        self.pause = None;
        // Half of them reach back over the limit
        self.between = BETWEEN_REMEMBERED.max(limit / (SENT_REMEMBERED as u32 / 2));
        self.answered(sequence, limit);
    }

    fn answered(&mut self, sequence: u32, limit: Duration) {
        // The newest remembered that isn't after it: sent no later than that frame
        let at = self
            .sent
            .iter()
            .flatten()
            .filter(|(sent, _)| !is_newer(*sent, sequence))
            .map(|(_, at)| *at)
            .max();
        if let Some(at) = at {
            self.answers_until = self.answers_until.max(Some(at + limit));
        }
    }

    /// The brain stands still by itself, or just did, and says that the sensor frame `sequence` arrived. That shows for
    /// `limit` from when it was sent that the path to the brain holds, though nothing is used. Frames of bursts, given
    /// with their number, count only a few times. Not two pauses in a row without something new used in between, so
    /// that pauses can't hide that nothing is used
    pub fn received(&mut self, sequence: u32, limit: Duration, burst: Option<u32>, now: Duration) {
        self.end_if_run_out(now);
        let used_since_pause = &mut self.used_since_pause;
        let pause = self.pause.get_or_insert_with(|| Pause {
            counts: core::mem::take(used_since_pause),
            bursts_left: BURSTS_AFTER_PAUSE,
            last_burst: None,
        });
        if let Some(burst) = burst.filter(|burst| pause.last_burst != Some(*burst)) {
            pause.last_burst = Some(burst);
            pause.counts &= pause.bursts_left > 0;
            pause.bursts_left = pause.bursts_left.saturating_sub(1);
        }
        if pause.counts {
            self.answered(sequence, limit);
        }
    }

    /// A sensor frame was refused for its age: what arrived shows nothing any more
    pub fn refused_old(&mut self) {
        if let Some(pause) = &mut self.pause {
            pause.counts = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    /// With the stop timer at its shortest
    fn timed() -> Motion {
        let mut motion = Motion::new();
        motion.stop_without_brain(ms(450));
        motion
    }

    #[test]
    fn only_allowing_gives_the_permission_and_running_out_ends_it() {
        let mut motion = timed();
        assert!(!motion.allow(ms(0)), "no brain yet");
        motion.sent(1, ms(0));
        motion.runs(ms(450), ms(10));
        assert!(!motion.allow(ms(10)), "nothing it got");
        motion.used(1, ms(400), ms(20));
        assert!(!motion.may_move(ms(20)), "not by itself");
        assert!(motion.allow(ms(20)));
        assert!(motion.may_move(ms(399)));
        assert!(!motion.may_move(ms(400)), "what the brain used is too old");
        motion.sent(2, ms(500));
        motion.runs(ms(960), ms(510));
        motion.used(2, ms(400), ms(520));
        assert!(!motion.may_move(ms(520)), "back only when allowed again");
        assert!(motion.allow(ms(520)));
        motion.block();
        motion.runs(ms(1000), ms(530));
        assert!(!motion.may_move(ms(530)));
    }

    /// Allowed, with what was sent at 0 used, and a pause in which FEAGI says that frame 2 arrived
    fn paused_at_200() -> Motion {
        let mut motion = timed();
        motion.sent(1, ms(0));
        motion.runs(ms(550), ms(100));
        motion.used(1, ms(400), ms(100));
        assert!(motion.allow(ms(100)));
        motion.sent(2, ms(100));
        motion.received(2, ms(400), None, ms(300));
        motion
    }

    #[test]
    fn what_arrived_counts_in_a_pause_but_not_twice_without_something_used() {
        let mut motion = paused_at_200();
        assert!(motion.may_move(ms(499)) && !motion.may_move(ms(500)), "from when frame 2 was sent");
        // Nothing is used before the next pause
        motion.used(1, ms(400), ms(320));
        motion.sent(3, ms(350));
        motion.received(3, ms(400), None, ms(400));
        assert!(!motion.may_move(ms(500)));
    }

    #[test]
    fn what_arrived_counts_for_three_bursts_after_a_pause_and_not_once_one_was_refused() {
        let mut motion = paused_at_200();
        for (burst, at) in [(8, 300), (9, 400), (10, 500)] {
            motion.sent(burst, ms(at));
            motion.runs(ms(at + 450), ms(at));
            motion.received(burst, ms(400), Some(burst), ms(at));
        }
        motion.sent(11, ms(600));
        motion.received(11, ms(400), Some(11), ms(600));
        assert!(motion.may_move(ms(899)) && !motion.may_move(ms(900)), "the fourth burst gives nothing");
        let mut motion = paused_at_200();
        motion.refused_old();
        motion.sent(3, ms(350));
        motion.received(3, ms(400), None, ms(400));
        assert!(!motion.may_move(ms(500)));
    }

    #[test]
    fn a_hang_during_a_pause_stops_the_body_by_the_silence_rule() {
        let mut motion = paused_at_200();
        motion.sent(3, ms(400));
        motion.received(3, ms(400), None, ms(450));
        assert!(motion.may_move(ms(549)) && !motion.may_move(ms(550)), "450 ms after the last burst");
    }

    #[test]
    fn what_arrived_does_not_bring_an_ended_permission_back() {
        let mut motion = paused_at_200();
        motion.sent(3, ms(550));
        motion.received(3, ms(400), None, ms(600));
        assert!(!motion.may_move(ms(600)));
    }

    /// FEAGI, the network and an agent that sends every 100 ms, in steps of a millisecond. A pause throws away what
    /// arrives, says so after 100 ms and then every 100 ms, and bursts at once when it ends. Gives how long the body
    /// could move from `cut`, the time from which nothing reaches FEAGI, or if it ever stopped
    fn run(period: u64, motor_every: u64, phase: u64, pause: (u64, u64), cut: u64, late: u64) -> Option<u64> {
        let limit = ms(u64::from(crate::feagi_agent_loop::frames::max_data_age_ms(period as u32 * 1000)).min(450));
        let (mut motion, mut received, mut used) = (timed(), 0, 0);
        let (mut sent, mut since_resume, mut says, mut bursts) = (0, 0, 0, 0u32);
        let mut next_burst = period;
        let (from, to) = (pause.0, pause.0 + pause.1);
        for now in 0..to + 900 {
            if now % 100 == phase {
                sent += 1;
                motion.sent(sent, ms(now));
                if now < cut {
                    received = sent;
                    if !(from..to).contains(&now) {
                        since_resume = sent;
                    }
                }
            }
            if (from..to).contains(&now) {
                // The first of those frames can come late
                let first = from + 100 + late;
                if now == first || (now > first && (now - from) % 100 == 0) {
                    says = 3;
                    if received > 0 {
                        motion.received(received, limit, None, ms(now));
                    }
                }
            } else if now == to || now >= next_burst {
                next_burst = now + period;
                bursts += 1;
                if since_resume > used {
                    (used, says) = (since_resume, 0);
                }
                motion.runs(ms(now + 450), ms(now));
                if says > 0 {
                    motion.received(received, limit, Some(bursts), ms(now));
                    says -= 1;
                } else if used > 0 && bursts as u64 % motor_every == 0 {
                    motion.used(used, limit, ms(now));
                }
            }
            if now == 1000 {
                motion.allow(ms(now));
            }
            if now >= 1000 && !motion.may_move(ms(now)) {
                return Some(now.saturating_sub(cut));
            }
        }
        None
    }

    #[test]
    fn no_healthy_body_stops_in_a_pause_at_any_time() {
        for (period, motor_every) in [(167, 1), (143, 1), (100, 1), (33, 1), (10, 1), (33, 6), (10, 20)] {
            for length in [35, 60, 99, 101, 150, 217, 280] {
                for from in 1500..1800 {
                    for phase in (0..100).step_by(9) {
                        let stopped = run(period, motor_every, phase, (from, length), u64::MAX, 0);
                        assert_eq!(stopped, None, "period {period} motor {motor_every} pause {length} at {from} phase {phase}");
                    }
                }
            }
        }
    }

    /// At 6 bursts a second 27 ms are to spare. A frame lost as a whole stops the body then, which errs to stopping
    #[test]
    fn a_first_pause_frame_that_is_late_by_20_ms_stops_no_body() {
        for period in [167, 143, 100, 33, 10] {
            for from in 1500..1800 {
                for phase in (0..100).step_by(9) {
                    assert_eq!(run(period, 1, phase, (from, 217), u64::MAX, 20), None, "period {period} at {from} phase {phase}");
                }
            }
        }
    }

    #[test]
    fn a_cut_towards_the_brain_stops_the_body_in_time_whenever_a_pause_follows() {
        for period in [167, 143, 100, 33, 10] {
            let mut longest = 0;
            for length in [101, 217, 280] {
                for after in 0..500 {
                    for phase in (0..100).step_by(9) {
                        let cut = 1700;
                        let stopped = run(period, 1, phase, (cut + after, length), cut, 0);
                        longest = longest.max(stopped.expect("it stops"));
                    }
                }
            }
            assert!(longest <= 500, "period {period}: {longest} ms");
        }
    }

    /// At one burst a second, with a frame sent every 100 ms, what was used is a second old
    #[test]
    fn a_slow_brain_is_not_taken_for_a_lost_one() {
        let mut motion = timed();
        for step in 0..100u32 {
            let now = ms(u64::from(step) * 100);
            motion.sent(step, now);
            motion.runs(now + ms(3000), now);
            if step % 10 == 0 && step >= 10 {
                motion.used(step - 10, ms(3000), now);
                motion.allow(now);
            }
            assert!(step < 50 || motion.may_move(now), "at {now:?}");
        }
    }

    #[test]
    fn the_send_times_reach_back_and_wrap_with_the_numbers() {
        let mut motion = timed();
        for step in 0..100u32 {
            motion.sent(u32::MAX.wrapping_add(step), ms(u64::from(step) * 10));
        }
        motion.runs(ms(2000), ms(990));
        // Sent at 750 or just before
        motion.used(u32::MAX.wrapping_add(75), ms(400), ms(990));
        assert!(motion.allow(ms(1109)));
        assert!(!motion.may_move(ms(1151)));
    }
}
