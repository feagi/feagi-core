//! Whether the brain may move the body. It may only after a person or the program allowed it, and only while the brain
//! keeps showing that it runs and that it gets what the agent sends. Every loss ends it for good: only [`Motion::allow`]
//! gives it again. Without `std` and a heap, and it reads no clock: time is counted from a start that the caller picks
//!
//! Whether the body may move at a time is worked out from that time when asked, so a program that stands still runs out
//! of the permission by itself

use crate::frames::is_newer;
use core::time::Duration;

/// How many send times are remembered
const SENT_REMEMBERED: usize = 16;
/// Send times are remembered at least this far apart, so that they reach back far enough at any send rate. Further
/// apart for a slow brain, whose used frames are older
const BETWEEN_REMEMBERED: Duration = Duration::from_millis(50);
/// How long after the start of the brain's own pause the time after it counts from, at most
const PAUSE_GRACE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy)]
pub struct Motion {
    allowed: bool,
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
    /// When the brain's own pause began, while it lasts
    paused_at: Option<Duration>,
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
            allowed: false,
            runs_until: None,
            answers_until: None,
            used: None,
            used_since_pause: false,
            sent: [None; SENT_REMEMBERED],
            oldest: 0,
            between: BETWEEN_REMEMBERED,
            paused_at: None,
        }
    }

    /// For a new connection, or without one
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Ends the permission
    pub fn block(&mut self) {
        self.allowed = false;
    }

    /// Lets the brain move the body from now on. False, and nothing changes, while no brain is there to do it
    pub fn allow(&mut self, now: Duration) -> bool {
        let is_there = self.is_proven(now);
        self.allowed |= is_there;
        is_there
    }

    pub fn may_move(&self, now: Duration) -> bool {
        self.allowed && self.is_proven(now)
    }

    fn is_proven(&self, now: Duration) -> bool {
        self.runs_until.is_some_and(|until| now < until) && self.answers_until.is_some_and(|until| now < until)
    }

    /// The permission that ran out stays ended, whatever comes now
    fn end_if_run_out(&mut self, now: Duration) {
        self.allowed &= self.is_proven(now);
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
        // Half of them reach back over the limit
        self.between = BETWEEN_REMEMBERED.max(limit / (SENT_REMEMBERED as u32 / 2));
        // The newest remembered that isn't after it: sent no later than the frame that was used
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

    /// The brain stands still for a moment by itself, and throws away what arrives. Until it bursts again only
    /// [`Self::runs`] counts, which runs out if the pause is too long
    pub fn paused_by_itself(&mut self, now: Duration) {
        self.paused_at.get_or_insert(now);
        self.end_if_run_out(now);
        if self.allowed {
            self.answers_until = self.answers_until.max(self.runs_until);
        }
    }

    /// The brain bursts again after [`Self::paused_by_itself`]: what is sent now has `limit` to be used, counted from
    /// the start of the pause at the latest, as the network may have broken in it. Not twice in a row without the brain
    /// using anything new, so that pauses can't hide that nothing arrives
    pub fn resumed(&mut self, limit: Duration, now: Duration) {
        let from = self.paused_at.take().map_or(now, |at| now.min(at + PAUSE_GRACE));
        self.end_if_run_out(now);
        if self.allowed && core::mem::take(&mut self.used_since_pause) {
            self.answers_until = self.answers_until.max(Some(from + limit));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn only_allowing_gives_the_permission_and_running_out_ends_it() {
        let mut motion = Motion::new();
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

    /// The longest the body moves on after a cut towards FEAGI: its own pause begins just before what was used gets too
    /// old, and it bursts again just before it would count as silent
    #[test]
    fn a_cut_towards_the_brain_before_its_own_pause_stops_the_body_within_850_ms() {
        let mut motion = Motion::new();
        motion.sent(1, ms(0));
        motion.runs(ms(450), ms(0));
        motion.used(1, ms(400), ms(0));
        assert!(motion.allow(ms(0)));
        // The cut is here: nothing sent from now on arrives
        motion.runs(ms(849), ms(399));
        motion.paused_by_itself(ms(399));
        motion.runs(ms(1298), ms(848));
        motion.used(1, ms(400), ms(848));
        motion.resumed(ms(400), ms(848));
        assert!(motion.may_move(ms(848)));
        assert!(!motion.may_move(ms(849)));
    }

    /// At one burst a second, with a frame sent every 100 ms, what was used is a second old
    #[test]
    fn a_slow_brain_is_not_taken_for_a_lost_one() {
        let mut motion = Motion::new();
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

    /// A pause of 217 ms at 10 bursts a second, with everything sent during it thrown away
    #[test]
    fn an_own_pause_does_not_end_the_permission_but_pauses_cannot_hide_a_lost_path() {
        let mut motion = Motion::new();
        motion.sent(1, ms(0));
        motion.runs(ms(550), ms(100));
        motion.used(1, ms(400), ms(100));
        assert!(motion.allow(ms(100)));
        motion.paused_by_itself(ms(200));
        assert!(motion.may_move(ms(417)), "past the age of what was used");
        motion.runs(ms(867), ms(417));
        motion.used(1, ms(400), ms(417));
        motion.resumed(ms(400), ms(417));
        assert!(motion.may_move(ms(600)), "what was sent again is not used yet");
        // Nothing new is used before the next pause: it gives nothing more
        motion.paused_by_itself(ms(700));
        motion.runs(ms(1300), ms(900));
        motion.resumed(ms(400), ms(900));
        assert!(!motion.may_move(ms(900)));
    }

    #[test]
    fn the_send_times_reach_back_and_wrap_with_the_numbers() {
        let mut motion = Motion::new();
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
