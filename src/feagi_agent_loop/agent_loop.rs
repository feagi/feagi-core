//! The agent's loop without `std` and without a heap. It never waits and reads no clock: it gets the brain frames and
//! the time, and says what happened. Time is counted from a start that the caller picks

use crate::feagi_agent_loop::frames::{is_newer, read_brain_frame, AreaSet, BrainState, FrameAreas, FrameError, SensorNote, MAX_TIME_BETWEEN_BRAIN_FRAMES_MS};
use crate::feagi_agent_loop::motion::Motion;
use crate::feagi_agent_loop::motor_gate::{MotorGate, Slot};
use core::time::Duration;

/// The connection is silent when no burst was shown for this long. Under 0.5 s, so that a body is told to stop in time.
/// Also the shortest stop time a body can choose
pub(in crate::feagi_agent_loop) const SILENCE: Duration = Duration::from_millis(450);
/// A brain slower than this many microseconds between bursts (6 bursts a second) is silent after three bursts instead
pub(in crate::feagi_agent_loop) const SLOW_BRAIN_US: u32 = 166_667;
const SLOW_BRAIN_SILENT_AFTER_BURSTS: u32 = 3;
/// More bursts than this between two frames mean that frames were lost
const MOST_BURSTS_BETWEEN_FRAMES: u32 = 4;

/// Brain frames that came after a gap and are older than this were held back by the link
const HELD_BACK_MS: u32 = 2 * MAX_TIME_BETWEEN_BRAIN_FRAMES_MS;
/// Held frames get younger by more than this as the link gives them. An age that stays is how things are now
const YOUNGER_BY_MS: u32 = 20;

const TIME_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurstReport {
    /// Only tells bursts apart. Wraps around
    pub burst: u32,
    /// The newest sensor frame that was used in this burst or before. None when the brain doesn't say, also for up to
    /// three bursts after a pause of its own
    pub newest_sensor_frame: Option<u32>,
    /// A sensor frame the brain refused since the last report
    pub refused: Option<(u32, FrameError)>,
    /// The Death area fired in this burst, or in an earlier one whose motor values didn't come. Each firing is said once.
    /// Only for an agent with a motor
    pub is_dead: bool,
    /// The time between bursts, as the brain reports it
    pub burst_period_us: u32,
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    /// The brain is gone, stuck, or can't be reached. Said early and once; the next burst says that it is back
    Silence,
    /// No brain frame came for the lease time, or the network ended. The agent connects again by itself, and then needs
    /// a new call to be allowed to move
    RegistrationEnded,
    /// The brain stops
    BrainStopping,
    /// The areas of the brain were replaced. The agent registers again, and is refused if its own are gone
    AreasChanged,
    /// Another agent registered under the same name. This one stays away until it is told to connect again, as
    /// both would replace each other for good otherwise
    Replaced,
}

/// What a brain frame or time alone led to
pub enum LoopEvent<'a> {
    /// A burst ran. Its areas are for the caller to read, and to give to the gate: age by age in the order of
    /// [`FrameAreas::ages`], as they also have what fired in bursts whose frames didn't come. Those that can move are only
    /// there if the brain could move the body when the data frame came, so a direct caller must check `may_move(now)`
    Burst(BurstReport, FrameAreas<'a>),
    /// No bursts run. Given once
    Paused,
    /// No motor values come any more
    Lost(LostReason),
}

/// The state of one agent's link to a brain. `S` holds the slots of the speed gate, one per servo, pointer axis or step motor
pub struct AgentLoop<S> {
    /// Only servos and pointers pass it. Temporary, see [`crate::feagi_agent_loop::motor_gate`]
    pub gate: MotorGate<S>,
    /// Without a registration: when to try next, or never
    next_attempt: Option<Duration>,
    link: Option<Link>,
    motor_rate_hz: Option<f32>,
    /// A registration ends after this long without any brain frame
    lease: Duration,
}

/// What is known about a registration
struct Link {
    session: u32,
    /// The number of the Death area in the frames of this registration
    death_number: Option<u16>,
    /// The burst of the newest Death taken from a frame
    death_burst: Option<u32>,
    /// The areas of motors that can move something
    movable: AreaSet,
    /// When the newest frame was read
    last_read: Duration,
    /// The brain's time of the newest frame that showed a burst
    last_advance_ms: u32,
    /// None until a burst was shown, as only then it is known how long one takes
    silent_after: Option<Duration>,
    held_back: HeldBack,
    told: Told,
    /// Of the newest frame
    brain_time_ms: u32,
    last_burst: Option<u32>,
    /// The newest burst whose motor values came. Nothing that fired in it or before is applied again
    motor_burst: Option<u32>,
    /// After a connect or a pause only what fires in a frame's own burst is applied
    new_only: bool,
    /// Frames were lost or too old since [`AgentLoop::take_gap`] was last asked
    #[cfg(feature = "std")]
    gap: bool,
    /// Of late frames, for the next report: neither is said again
    late_death: bool,
    late_refused: Option<(u32, FrameError)>,
    burst_period_us: u32,
    /// The brain stood still on its own since the last burst
    was_busy: bool,
    /// The current values have to be sent again
    resend_due: bool,
    /// Refusals of this sensor frame and those before it were answered
    answered_up_to: Option<u32>,
}

/// Tells brain frames that the link held back over a gap from those of now, by the brain's clock. The brain sends often enough
/// for that at any burst rate. A link that stays slow for 0.45 s is taken as current
#[derive(Clone, Copy, Default)]
struct HeldBack {
    /// When the newest frame came
    newest: Option<Duration>,
    /// The frame that came soonest after the brain sent it: when, and the brain's time in it
    base: (Duration, u32),
    /// From a gap until a frame is of now: the smallest age seen, and when it got that small
    held: Option<(u32, Duration)>,
}

impl HeldBack {
    /// Of a frame that came at `came` with the brain's time `time_ms`: if a gap came before it, and if it is from then
    fn take(&mut self, came: Duration, time_ms: u32) -> (bool, bool) {
        let Some(newest) = self.newest.replace(came) else {
            self.base = (came, time_ms);
            return (false, false);
        };
        // Cut off on purpose: the clock wraps around
        let since_ms = came.saturating_sub(self.base.0).as_millis() as u32;
        let age = self.base.1.wrapping_add(since_ms).wrapping_sub(time_ms);
        // Ahead of the base is no age
        let age = if age < 1 << 31 { age } else { 0 };
        let is_gap = came.saturating_sub(newest) >= SILENCE;
        if is_gap {
            self.held = Some((age, came));
        }
        if let Some((least, at)) = self.held {
            if age > HELD_BACK_MS {
                if age.saturating_add(YOUNGER_BY_MS) < least {
                    self.held = Some((age, came));
                    return (is_gap, true);
                }
                if came.saturating_sub(at) < SILENCE {
                    return (is_gap, true);
                }
                // The brain's clock stood still, or the link stays this slow
                self.base = (came, time_ms);
            }
            self.held = None;
        }
        // Sooner than the base, but for how far two clocks drift apart
        if age <= since_ms / 1000 {
            self.base = (came, time_ms);
        }
        (is_gap, false)
    }
}

/// What was last said about a connection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Running,
    Paused,
    Silent,
}

impl<S: AsMut<[Slot]> + AsRef<[Slot]>> AgentLoop<S> {
    /// A loop without a registration, with a first attempt due at `now`. `lease` is that of the link to the brain: how
    /// long a registration is kept without any brain frame
    pub fn new(gate: MotorGate<S>, now: Duration, lease: Duration) -> Self {
        Self {
            gate,
            next_attempt: Some(now),
            link: None,
            motor_rate_hz: None,
            lease,
        }
    }

    pub fn lease(&self) -> Duration {
        self.lease
    }

    /// The time between bursts as last heard, 0 before the first frame
    pub fn burst_period_us(&self) -> u32 {
        self.link.as_ref().map_or(0, |link| link.burst_period_us)
    }

    /// How often the agent asked for motor values, if less often than every burst
    pub fn set_motor_rate(&mut self, motor_rate_hz: Option<f32>) {
        self.motor_rate_hz = motor_rate_hz;
    }

    /// If frames were lost or too old since this was last asked: what is shown is from before them
    #[cfg(feature = "std")]
    pub(in crate::feagi_agent_loop) fn take_gap(&mut self) -> bool {
        self.link.as_mut().is_some_and(|link| core::mem::take(&mut link.gap))
    }

    pub fn motor_rate(&self) -> Option<f32> {
        self.motor_rate_hz
    }

    /// The burst heard of last, also from a frame without motor values
    #[cfg(feature = "std")]
    pub(in crate::feagi_agent_loop) fn last_burst(&self) -> Option<u32> {
        self.link.as_ref().and_then(|link| link.last_burst)
    }

    pub fn session(&self) -> Option<u32> {
        self.link.as_ref().map(|link| link.session)
    }

    pub fn is_registered(&self) -> bool {
        self.link.is_some()
    }

    /// The brain's time, as last heard. What a sensor frame echoes for a value set now
    pub fn brain_time_ms(&self) -> Option<u32> {
        self.link.as_ref().map(|link| link.brain_time_ms)
    }

    /// If the current sensor values have to be sent again: the brain refused some for their age, paused, or left bursts
    /// out. Send those that are not too old, and say so with [`Self::resent`]
    pub fn resend_is_due(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.resend_due)
    }

    /// `last_sequence` is the newest sensor frame sent. Refusals up to it lead to no further resend
    pub fn resent(&mut self, last_sequence: u32) {
        if let Some(link) = &mut self.link {
            link.resend_due = false;
            link.answered_up_to = Some(last_sequence);
        }
    }

    pub fn is_connected(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.told != Told::Silent)
    }

    pub fn attempt_is_due(&self, now: Duration) -> bool {
        self.link.is_none() && self.next_attempt.is_some_and(|at| now >= at)
    }

    /// When there is something to do although no frame came
    pub fn wake_at(&self) -> Option<Duration> {
        match &self.link {
            None => self.next_attempt,
            Some(link) => {
                let ends = link.last_read + self.lease;
                let silent = link.silent_after.filter(|_| link.told != Told::Silent).map(|after| link.silent_at(after));
                Some(silent.map_or(ends, |silent| silent.min(ends)))
            }
        }
    }

    pub fn connect_again(&mut self, now: Duration) {
        if self.link.is_none() {
            self.next_attempt.get_or_insert(now);
        }
    }

    pub fn attempt_failed(&mut self, now: Duration) {
        self.next_attempt = Some(now + TIME_BETWEEN_ATTEMPTS);
    }

    /// `brain_time_ms` is the one of the accepted registration
    pub fn registered(
        &mut self,
        session: u32,
        death_number: Option<u16>,
        movable: AreaSet,
        brain_time_ms: u32,
        now: Duration,
        motion: &mut Motion,
    ) {
        motion.reset();
        motion.registered();
        self.gate.clear();
        self.link = Some(Link {
            session,
            death_number,
            death_burst: None,
            movable,
            last_read: now,
            last_advance_ms: brain_time_ms,
            burst_period_us: 0,
            was_busy: false,
            silent_after: None,
            held_back: HeldBack::default(),
            told: Told::Running,
            brain_time_ms,
            last_burst: None,
            motor_burst: None,
            new_only: true,
            #[cfg(feature = "std")]
            gap: false,
            late_death: false,
            late_refused: None,
            resend_due: false,
            answered_up_to: None,
        });
    }

    /// A program that didn't look for [`SILENCE`] or longer may have stood still, so its moves end: call it before the
    /// gate is used. Counted in looks and not in frames read, as a slow brain sends few. A gap of the link is told by
    /// the silence
    pub fn end_moves_if_away(&mut self, now: Duration, motion: &Motion) {
        if motion.not_looked_for(now, SILENCE) {
            self.gate.end_moves(now);
        }
    }

    /// Takes a brain frame. None if it isn't one of this registration, or says nothing new
    /// `motion` is told what the frame proves, and what ends it. While the brain may not move the body, the gate's moves end.
    /// For the permission to move, the frame counts from when it `came`, which is `now` for a caller that reads it at once
    pub fn on_frame<'a>(&mut self, payload: &'a [u8], came: Duration, now: Duration, motion: &mut Motion) -> Option<LoopEvent<'a>> {
        self.end_moves_if_away(now, motion);
        motion.look(now, motion.proof_limit(self.burst_period_us()));
        let event = self.take_frame(payload, came, now, motion);
        if !motion.may_move(came) {
            self.gate.end_moves(now);
        }
        event
    }

    fn take_frame<'a>(&mut self, payload: &'a [u8], came: Duration, now: Duration, motion: &mut Motion) -> Option<LoopEvent<'a>> {
        let link = self.link.as_mut()?;
        let (header, areas) = read_brain_frame(payload).ok().filter(|(header, _)| header.session == link.session)?;
        link.brain_time_ms = header.time_ms;
        link.last_read = now;
        link.burst_period_us = header.microseconds_between_bursts;
        motion.burst_period(header.microseconds_between_bursts);
        // Whatever the stop timer: a longer one tells no silence in this gap
        let (is_after_gap, is_held_back) = link.held_back.take(came, header.time_ms);
        link.new_only |= is_after_gap || is_held_back;
        #[cfg(feature = "std")]
        {
            link.gap |= is_after_gap || is_held_back;
        }
        // A burst is shown by its motor values, or by a number not heard before
        let is_burst = header.has_motor_values || link.last_burst.is_some_and(|last| last != header.burst);
        // A frame of a standing or busy brain repeats the number. One of a person's pause says that the brain is there
        if matches!(header.state, BrainState::Paused | BrainState::Unknown) || (header.state == BrainState::Running && is_burst) {
            link.last_advance_ms = header.time_ms;
            let silent_after = motion.silent_after(header.microseconds_between_bursts);
            link.silent_after = Some(silent_after);
            if header.state == BrainState::Running {
                motion.runs(link.silent_from(came, silent_after), came);
                // A short frame only says that the brain runs: the values a program holds could be old at a low motor rate
                let limit = motion.proof_limit(header.microseconds_between_bursts);
                match header.sensor_note {
                    SensorNote::Used(used) if header.has_motor_values => motion.used(used, limit, came),
                    SensorNote::Received(received) => motion.received(received, limit, Some(header.burst), came),
                    SensorNote::Used(_) | SensorNote::Nothing => {}
                }
            }
        }
        if header.state == BrainState::Running {
            motion.resume();
            if !is_burst {
                link.keep_refusal(header.refused);
                link.last_burst.get_or_insert(header.burst);
                return None;
            }
            let missed = link
                .last_burst
                .is_some_and(|last| header.burst.wrapping_sub(last) > MOST_BURSTS_BETWEEN_FRAMES);
            link.resend_due |= missed || link.was_busy || link.told == Told::Paused;
            link.last_burst = Some(header.burst);
            link.was_busy = false;
            // No motor values: the motor rate left them out, or they may come of old input
            if !header.has_motor_values {
                link.keep_refusal(header.refused);
                return None;
            }
        }
        match header.state {
            BrainState::Running => {
                let refused_old = header.refused.is_some_and(|(sequence, error)| {
                    error == FrameError::TooOld && link.answered_up_to.is_none_or(|answered| is_newer(sequence, answered))
                });
                link.resend_due |= refused_old;
                if header.refused.is_some_and(|(sequence, error)| {
                    error == FrameError::TooOld && matches!(header.sensor_note, SensorNote::Received(noted) if !is_newer(noted, sequence))
                }) {
                    motion.refused_old();
                }
                // A held frame doesn't say that the brain is back
                if !is_held_back {
                    link.told = Told::Running;
                }
                // How many bursts ago values came last. Before the first ones all were missed: FEAGI repeats only what fired
                // since the registration. Not `oldest` below: a pause must not drop a Death
                let missed = link.motor_burst.map_or(u8::MAX, |got| match is_newer(header.burst, got) {
                    true => u8::try_from(header.burst.wrapping_sub(got) - 1).unwrap_or(u8::MAX),
                    false => 0,
                });
                let is_dead = link.take_death(&areas, header.burst, missed);
                // A late or double frame: its values were given before, or newer ones were. Or one of a gap: they are old
                if is_held_back || link.motor_burst.is_some_and(|got| !is_newer(header.burst, got)) {
                    if link.motor_burst != Some(header.burst) {
                        link.late_death |= is_dead;
                        link.keep_refusal(header.refused);
                    }
                    return None;
                }
                let new_only = core::mem::take(&mut link.new_only) | motion.take_allowed_anew();
                // Repeats of the bursts after the newest whose values came
                let oldest = match link.motor_burst.replace(header.burst) {
                    Some(got) if !new_only => u8::try_from(header.burst.wrapping_sub(got) - 1).unwrap_or(u8::MAX),
                    _ => 0,
                };
                // Areas that didn't fire are not in a frame
                let areas = if motion.may_move(came) { areas } else { areas.without(link.movable) };
                let areas = areas.up_to_age(oldest);
                let report = BurstReport {
                    burst: header.burst,
                    newest_sensor_frame: header.sensor_note.used(),
                    refused: header.refused.or(link.late_refused.take()),
                    is_dead: core::mem::take(&mut link.late_death) || is_dead,
                    burst_period_us: header.microseconds_between_bursts,
                };
                Some(LoopEvent::Burst(report, areas))
            }
            BrainState::Replaced => Some(self.lose(LostReason::Replaced, now, motion)),
            BrainState::Stopping => Some(self.lose(LostReason::BrainStopping, now, motion)),
            BrainState::AreasChanged => Some(self.lose(LostReason::AreasChanged, now, motion)),
            // Nothing to say: the brain goes on by itself, and is silent if it doesn't
            BrainState::Busy => {
                link.keep_refusal(header.refused);
                link.was_busy = true;
                link.new_only = true;
                if let SensorNote::Received(received) = header.sensor_note {
                    motion.received(received, motion.proof_limit(header.microseconds_between_bursts), None, came);
                }
                None
            }
            BrainState::Paused | BrainState::Unknown => {
                link.keep_refusal(header.refused);
                // Somebody stopped the brain: that stops the body at once
                motion.pause();
                link.new_only = true;
                let told = core::mem::replace(&mut link.told, Told::Paused);
                (told != Told::Paused).then_some(LoopEvent::Paused)
            }
        }
    }

    /// What time alone does: a connection falls silent, and is given up after the lease time without any brain frame
    pub fn on_time(&mut self, now: Duration, motion: &mut Motion) -> Option<LostReason> {
        self.end_moves_if_away(now, motion);
        motion.look(now, motion.proof_limit(self.burst_period_us()));
        // All that waited was read, so a permission that ran out is over
        if !motion.may_move(now) {
            self.gate.end_moves(now);
        }
        let link = self.link.as_mut()?;
        let is_over = now >= link.last_read + self.lease;
        let is_silent = is_over || link.silent_after.is_some_and(|after| now >= link.silent_at(after));
        let mut said = None;
        if is_silent && link.told != Told::Silent {
            link.told = Told::Silent;
            if motion.has_stop_timer() {
                self.gate.clear();
            } else {
                self.gate.end_moves(now);
            }
            motion.silent();
            said = Some(LostReason::Silence);
        } else if is_silent || link.told == Told::Silent {
            // On every look, or a report made early in the silence would stay good for any time
            self.gate.end_moves(now);
        }
        if is_over {
            self.disconnect(Some(now), motion);
            said = Some(LostReason::RegistrationEnded);
        }
        said
    }

    /// The network session ended, and the registration with it
    pub fn network_ended(&mut self, now: Duration, motion: &mut Motion) -> Option<LostReason> {
        self.link.as_ref()?;
        self.disconnect(Some(now), motion);
        Some(LostReason::RegistrationEnded)
    }

    /// Ends the registration. `next_attempt` is when to try again, or never
    pub fn disconnect(&mut self, next_attempt: Option<Duration>, motion: &mut Motion) {
        motion.reset();
        self.gate.clear();
        self.link = None;
        self.next_attempt = next_attempt;
    }

    fn lose(&mut self, reason: LostReason, now: Duration, motion: &mut Motion) -> LoopEvent<'static> {
        self.disconnect((reason != LostReason::Replaced).then_some(now), motion);
        LoopEvent::Lost(reason)
    }
}

impl Link {
    /// For the next report. FEAGI repeats a refusal for age by itself
    fn keep_refusal(&mut self, refused: Option<(u32, FrameError)>) {
        self.late_refused = refused.filter(|(_, error)| *error != FrameError::TooOld).or(self.late_refused);
    }

    /// If the frame of `burst` has a Death of at most `oldest` bursts ago that is newer than the last one taken
    fn take_death(&mut self, areas: &FrameAreas<'_>, burst: u32, oldest: u8) -> bool {
        let deaths = areas.clone().up_to_age(oldest).filter(|area| Some(area.number) == self.death_number);
        let Some(age) = deaths.map(|area| area.age).min() else {
            return false;
        };
        let fired_in = burst.wrapping_sub(u32::from(age));
        if self.death_burst.is_some_and(|taken| !is_newer(fired_in, taken)) {
            return false;
        }
        self.death_burst = Some(fired_in);
        true
    }

    /// When `after` has passed since the newest burst that was shown. Its age is what the brain's clock said at the newest
    /// frame read, and the time since then: a frame read late doesn't look new
    fn silent_at(&self, after: Duration) -> Duration {
        self.silent_from(self.last_read, after)
    }

    /// As [`Self::silent_at`], with the age counted from `read`
    fn silent_from(&self, read: Duration, after: Duration) -> Duration {
        let at_read = self.brain_time_ms.wrapping_sub(self.last_advance_ms);
        // Ahead of the newest frame, as after a frame out of order
        let at_read = if at_read < 1 << 31 { at_read } else { 0 };
        read + after.saturating_sub(Duration::from_millis(u64::from(at_read)))
    }
}

/// How long without a burst until a connection counts as silent, and a body has to stop
pub fn silence_of(microseconds_between_bursts: u32) -> Duration {
    if microseconds_between_bursts <= SLOW_BRAIN_US {
        SILENCE
    } else {
        Duration::from_micros(u64::from(microseconds_between_bursts)).saturating_mul(SLOW_BRAIN_SILENT_AFTER_BURSTS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_agent_loop::frames::{BrainHeader, FrameWriter, SensorNote};
    use crate::feagi_agent_loop::motor_gate::Command;

    const START: Duration = Duration::from_secs(10);
    const LEASE: Duration = Duration::from_secs(10);

    /// With the stop timer at its shortest
    fn timed() -> Motion {
        let mut motion = Motion::new();
        motion.stop_without_brain(SILENCE);
        motion
    }

    fn frame(buffer: &mut [u8], state: BrainState) -> &[u8] {
        let header = BrainHeader {
            state,
            session: 7,
            burst: 1,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        FrameWriter::new_brain(buffer, header).expect("the header fits").finish()
    }

    /// With slots on the stack, as on a chip
    fn registered() -> AgentLoop<[Slot; 2]> {
        let mut agent = AgentLoop::new(MotorGate::new([Slot::new(), Slot::new()]), START, LEASE);
        assert!(agent.attempt_is_due(START));
        agent.registered(7, None, AreaSet::default(), 0, START, &mut Motion::new());
        agent
    }

    #[test]
    fn a_brain_that_falls_silent_is_lost_once_and_later_given_up() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        assert!(matches!(
            agent.on_frame(frame(&mut buffer, BrainState::Running), START, START, &mut Motion::new()),
            Some(LoopEvent::Burst(..))
        ));
        let silent = START + SILENCE;
        assert_eq!(agent.wake_at(), Some(silent));
        assert_eq!(agent.on_time(silent - Duration::from_millis(1), &mut Motion::new()), None);
        assert_eq!(agent.on_time(silent, &mut Motion::new()), Some(LostReason::Silence));
        assert_eq!(agent.on_time(silent, &mut Motion::new()), None);
        assert!(agent.is_registered() && !agent.is_connected());
        let over = START + LEASE;
        assert_eq!(agent.on_time(over - Duration::from_millis(1), &mut Motion::new()), None);
        assert!(agent.is_registered());
        assert_eq!(agent.on_time(over, &mut Motion::new()), Some(LostReason::RegistrationEnded));
        assert!(!agent.is_registered() && agent.attempt_is_due(over));
        assert_eq!(agent.on_time(over, &mut Motion::new()), None);
    }

    /// The burst loop hangs while the rest of FEAGI runs: its short frames go on, with the same burst number
    #[test]
    fn a_body_stops_within_half_a_second_of_a_hung_burst_loop() {
        for rate in [6, 10, 30, 100] {
            let mut agent = registered();
            let mut motion = timed();
            let period = Duration::from_micros(1_000_000 / rate);
            let send = |burst, has_motor_values, now: Duration| {
                let mut buffer = [0; 64];
                let header = BrainHeader {
                    state: BrainState::Running,
                    session: 7,
                    burst,
                    sensor_note: SensorNote::Used(burst),
                    refused: None,
                    microseconds_between_bursts: period.as_micros() as u32,
                    has_motor_values,
                    time_ms: (now - START).as_millis() as u32,
                };
                FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
                buffer
            };
            let mut frozen = START;
            for burst in 1..=20 {
                frozen = START + period * burst;
                motion.sent(burst, frozen - period);
                agent.on_frame(&send(burst, true, frozen)[..32], frozen, frozen, &mut motion);
                motion.allow(frozen);
            }
            assert!(motion.may_move(frozen), "at {rate} Hz");
            let mut now = frozen;
            while motion.may_move(now) {
                now += Duration::from_millis(1);
                if (now - frozen).as_millis() % 100 == 0 {
                    motion.sent(21, now);
                    agent.on_frame(&send(20, false, now)[..32], now, now, &mut motion);
                }
                agent.on_time(now, &mut motion);
            }
            assert!(now - frozen <= Duration::from_millis(500), "at {rate} Hz: {:?}", now - frozen);
        }
    }

    #[test]
    fn areas_that_can_move_are_lent_only_while_the_brain_may_move_the_body() {
        let mut agent = AgentLoop::new(MotorGate::new([Slot::new(), Slot::new()]), START, LEASE);
        let mut motion = timed();
        let mut movable = AreaSet::default();
        movable.insert(1);
        assert!(agent.attempt_is_due(START));
        agent.registered(7, None, movable, 0, START, &mut motion);
        motion.sent(1, START);
        let mut lent = |motion: &mut Motion, burst| {
            let mut buffer = [0; 64];
            let header = BrainHeader {
                state: BrainState::Running,
                session: 7,
                burst,
                sensor_note: SensorNote::Used(1),
                refused: None,
                microseconds_between_bursts: 10_000,
                has_motor_values: true,
                time_ms: 0,
            };
            let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("the header fits");
            for area in [0, 1] {
                writer.start_area(area).expect("room");
                writer.write_voxel(0, 1.0).expect("room");
            }
            let length = writer.finish().len();
            let Some(LoopEvent::Burst(_, areas)) = agent.on_frame(&buffer[..length], START, START, motion) else {
                panic!("a burst");
            };
            areas.map(|area| area.number).sum::<u16>()
        };
        assert_eq!(lent(&mut motion, 1), 0, "only area 0 before it is allowed");
        assert!(motion.allow(START));
        assert_eq!(lent(&mut motion, 2), 1);
        motion.block();
        assert_eq!(lent(&mut motion, 3), 0);
    }

    #[test]
    fn a_command_from_before_the_permission_ran_out_moves_nothing() {
        let mut agent = registered();
        let mut motion = timed();
        let mut buffer = [0; 64];
        // A frame of a burst that used what was just sent
        let mut frame = |agent: &mut AgentLoop<[Slot; 2]>, motion: &mut Motion, burst: u32, now: Duration| {
            motion.sent(burst, now);
            let header = BrainHeader {
                state: BrainState::Running,
                session: 7,
                burst,
                sensor_note: SensorNote::Used(burst),
                refused: None,
                microseconds_between_bursts: 10_000,
                has_motor_values: true,
                time_ms: (now - START).as_millis() as u32,
            };
            let bytes = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
            agent.on_frame(bytes, now, now, motion);
        };
        frame(&mut agent, &mut motion, 1, START);
        assert!(motion.allow(START));
        agent.gate.set_start_position(0, 0.5).expect("a position");
        agent.gate.add(0, Command::Absolute(1.0));
        assert!(agent.gate.read(0, START).is_some());
        let later = START + Duration::from_secs(1);
        assert!(!motion.may_move(later));
        frame(&mut agent, &mut motion, 2, later);
        assert!(motion.allow(later));
        frame(&mut agent, &mut motion, 3, later);
        assert_eq!(agent.gate.read(0, later), None);
        agent.gate.add(0, Command::Absolute(1.0));
        assert!(agent.gate.read(0, later).is_some_and(|value| value > 0.5));
    }

    /// Reads at `now` the frame of a burst that came at `came` and used what was sent then
    fn read(agent: &mut AgentLoop<[Slot; 2]>, motion: &mut Motion, burst: u32, came: u64, now: u64) {
        let at = |milliseconds| START + Duration::from_millis(milliseconds);
        let mut buffer = [0; 64];
        motion.sent(burst, at(came));
        let header = BrainHeader {
            state: BrainState::Running,
            session: 7,
            burst,
            sensor_note: SensorNote::Used(burst),
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: came as u32,
        };
        let bytes = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
        agent.on_frame(bytes, at(came), at(now), motion);
    }

    /// Allowed at 0 ms, with the servo on its way
    fn moving() -> (AgentLoop<[Slot; 2]>, Motion) {
        let (mut agent, mut motion) = (registered(), timed());
        read(&mut agent, &mut motion, 1, 0, 0);
        assert!(motion.allow(START));
        agent.gate.set_start_position(0, 0.5).expect("a position");
        agent.gate.add(0, Command::Absolute(1.0));
        (agent, motion)
    }

    #[test]
    fn a_frame_counts_from_when_it_came() {
        let (mut agent, mut motion) = moving();
        read(&mut agent, &mut motion, 2, 200, 200);
        // The proof holds until 600 ms. The next frame came in time, and is read after it
        agent.on_time(START + Duration::from_millis(500), &mut motion);
        read(&mut agent, &mut motion, 3, 400, 610);
        assert!(motion.may_move(START + Duration::from_millis(610)));
        assert!(!motion.may_move(START + Duration::from_millis(800)), "no longer than from when it came");
    }

    #[test]
    fn what_a_look_found_run_out_stays_ended() {
        let (mut agent, mut motion) = moving();
        assert!(!motion.may_move(START + Duration::from_millis(400)));
        read(&mut agent, &mut motion, 2, 300, 401);
        assert!(!motion.may_move(START + Duration::from_millis(401)));
        assert_eq!(agent.gate.read(0, START + Duration::from_millis(401)), None, "the old move ended");
        assert!(motion.allow(START + Duration::from_millis(402)));
        assert!(motion.may_move(START + Duration::from_millis(402)));
    }

    #[test]
    fn asking_to_allow_a_permission_that_ran_out_ends_it() {
        let (mut agent, mut motion) = moving();
        assert!(!motion.allow(START + Duration::from_millis(400)));
        // Came just before, and read after
        read(&mut agent, &mut motion, 2, 390, 401);
        assert!(!motion.may_move(START + Duration::from_millis(401)));
    }

    #[test]
    fn not_looking_for_longer_than_a_proof_lasts_loses_it() {
        let (mut agent, mut motion) = moving();
        for (burst, came) in [(2, 200), (3, 400), (4, 600)] {
            read(&mut agent, &mut motion, burst, came, 610);
        }
        assert!(!motion.may_move(START + Duration::from_millis(610)));
    }

    #[test]
    fn waiting_frames_do_not_bridge_a_gap() {
        let (mut agent, mut motion) = moving();
        read(&mut agent, &mut motion, 2, 200, 200);
        // Nothing came between 200 ms and 650 ms, though the program looked
        agent.on_time(START + Duration::from_millis(400), &mut motion);
        read(&mut agent, &mut motion, 3, 650, 700);
        assert!(!motion.may_move(START + Duration::from_millis(700)));
        assert!(motion.allow(START + Duration::from_millis(700)));
        assert_eq!(agent.gate.read(0, START + Duration::from_millis(700)), None);
    }

    #[test]
    fn frames_without_motor_values_give_the_time_and_do_not_show_that_bursts_run() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        let header = BrainHeader {
            state: BrainState::Running,
            session: 7,
            burst: 1,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: false,
            time_ms: 450,
        };
        let short = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
        agent.on_frame(frame(&mut [0; 64], BrainState::Running), START, START, &mut Motion::new());
        assert!(agent.on_frame(short, START + SILENCE, START + SILENCE, &mut Motion::new()).is_none());
        assert_eq!(agent.brain_time_ms(), Some(450));
        assert_eq!(agent.on_time(START + SILENCE, &mut Motion::new()), Some(LostReason::Silence));
    }

    #[test]
    fn a_body_stops_when_all_that_is_sent_arrives_too_late() {
        let mut agent = registered();
        let mut motion = timed();
        let mut now = START;
        let mut stopped_at = None;
        // 30 Hz. The first ten frames are used, every later one is refused for its age
        for burst in 1..=60u32 {
            now = START + Duration::from_millis(u64::from(burst) * 33);
            motion.sent(burst, now);
            let mut buffer = [0; 64];
            let header = BrainHeader {
                state: BrainState::Running,
                session: 7,
                burst,
                sensor_note: SensorNote::Used(burst.min(10)),
                refused: (burst > 10).then_some((burst, FrameError::TooOld)),
                microseconds_between_bursts: 33_000,
                has_motor_values: true,
                time_ms: (now - START).as_millis() as u32,
            };
            let bytes = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
            agent.on_frame(bytes, now, now, &mut motion);
            motion.allow(now);
            if burst <= 10 {
                assert!(motion.may_move(now));
            } else if !motion.may_move(now) {
                stopped_at.get_or_insert(burst);
            }
        }
        let tenth = START + Duration::from_millis(330);
        let stopped = START + Duration::from_millis(u64::from(stopped_at.expect("stopped")) * 33);
        assert!(stopped - tenth <= Duration::from_millis(450));
        assert!(!motion.may_move(now));
    }

    #[test]
    fn a_late_frame_passes_on_its_death_and_refusal_with_the_next_one() {
        let mut agent = registered();
        agent.link.as_mut().expect("registered").death_number = Some(0);
        let mut report = |burst, refused, dead: bool| {
            let mut buffer = [0; 64];
            let header = BrainHeader {
                state: BrainState::Running,
                session: 7,
                burst,
                sensor_note: SensorNote::Nothing,
                refused,
                microseconds_between_bursts: 33_000,
                has_motor_values: true,
                time_ms: burst,
            };
            let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("the header fits");
            if dead {
                writer.start_area(0).expect("room");
                writer.write_voxel(0, 1.0).expect("room");
            }
            match agent.on_frame(writer.finish(), START, START, &mut Motion::new()) {
                Some(LoopEvent::Burst(report, _)) => Some((report.is_dead, report.refused)),
                _ => None,
            }
        };
        let refused = Some((3, FrameError::WrongVersion));
        assert_eq!(report(6, None, false), Some((false, None)));
        assert_eq!(report(5, refused, true), None);
        assert_eq!(report(7, None, false), Some((true, refused)));
        assert_eq!(report(8, None, false), Some((false, None)));
    }

    /// Registered with the Death area as number 0, after the values of burst 6
    fn mortal() -> AgentLoop<[Slot; 2]> {
        let mut agent = registered();
        agent.link.as_mut().expect("registered").death_number = Some(0);
        assert_eq!(hears(&mut agent, BrainState::Running, 6, None), Some(false));
        agent
    }

    fn death_frame(buffer: &mut [u8], state: BrainState, burst: u32, death_age: Option<u8>) -> &[u8] {
        let header = BrainHeader {
            state,
            session: 7,
            burst,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 33_000,
            has_motor_values: true,
            time_ms: burst,
        };
        let mut writer = FrameWriter::new_brain(buffer, header).expect("the header fits");
        if let Some(age) = death_age {
            writer.start_repeated_area(0, age).expect("room");
        }
        writer.finish()
    }

    /// If the report of this frame says that the body died
    fn hears(agent: &mut AgentLoop<[Slot; 2]>, state: BrainState, burst: u32, death_age: Option<u8>) -> Option<bool> {
        let mut buffer = [0; 64];
        match agent.on_frame(death_frame(&mut buffer, state, burst, death_age), START, START, &mut Motion::new()) {
            Some(LoopEvent::Burst(report, _)) => Some(report.is_dead),
            _ => None,
        }
    }

    const RUNNING: BrainState = BrainState::Running;

    #[test]
    fn a_death_whose_frame_is_lost_is_heard_from_a_repeat_once() {
        // The frame of burst 7 never comes
        let mut agent = mortal();
        assert_eq!(hears(&mut agent, RUNNING, 8, Some(1)), Some(true));
        assert_eq!(hears(&mut agent, RUNNING, 9, Some(2)), Some(false));
        // Nor do the next ones, and the repeat of what was said counts for nothing
        assert_eq!(hears(&mut agent, RUNNING, 14, Some(7)), Some(false));

        // The very first frame after the registration is lost too
        let mut agent = registered();
        agent.link.as_mut().expect("registered").death_number = Some(0);
        assert_eq!(hears(&mut agent, RUNNING, 8, Some(1)), Some(true));
    }

    #[test]
    fn a_death_that_arrived_counts_once_and_the_next_one_again() {
        let mut agent = mortal();
        assert_eq!(hears(&mut agent, RUNNING, 7, Some(0)), Some(true));
        assert_eq!(hears(&mut agent, RUNNING, 8, Some(1)), Some(false));
        assert_eq!(hears(&mut agent, RUNNING, 10, Some(3)), Some(false), "9 was lost, the death was not");
        // A second one in the same window, whose frame is lost
        assert_eq!(hears(&mut agent, RUNNING, 12, Some(1)), Some(true));
        assert_eq!(hears(&mut agent, RUNNING, 13, Some(2)), Some(false));
        // Two that were both lost are one report
        assert_eq!(hears(&mut agent, RUNNING, 17, Some(2)), Some(true));
        assert_eq!(hears(&mut agent, RUNNING, 18, Some(3)), Some(false));
    }

    #[test]
    fn a_late_frame_of_a_death_already_heard_from_a_repeat_adds_nothing() {
        let mut agent = mortal();
        assert_eq!(hears(&mut agent, RUNNING, 8, Some(1)), Some(true));
        assert_eq!(hears(&mut agent, RUNNING, 7, Some(0)), None);
        assert_eq!(hears(&mut agent, RUNNING, 9, None), Some(false));
    }

    #[test]
    fn a_pause_does_not_drop_a_repeated_death() {
        let mut agent = mortal();
        assert_eq!(hears(&mut agent, BrainState::Paused, 7, None), None);
        assert_eq!(hears(&mut agent, RUNNING, 9, Some(2)), Some(true));
    }

    #[test]
    fn a_repeat_counts_only_within_the_bursts_that_were_missed() {
        let mut agent = mortal();
        // Of burst 6 or before, whose values came
        assert_eq!(hears(&mut agent, RUNNING, 8, Some(2)), Some(false));
        assert_eq!(hears(&mut agent, RUNNING, 10, Some(1)), Some(true));
    }

    #[test]
    fn a_refusal_for_age_asks_for_one_resend() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        let header = BrainHeader {
            state: BrainState::Running,
            session: 7,
            burst: 1,
            sensor_note: SensorNote::Nothing,
            refused: Some((3, FrameError::TooOld)),
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let refused = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
        agent.on_frame(refused, START, START, &mut Motion::new());
        assert!(agent.resend_is_due());
        agent.resent(4);
        // The brain repeats it until a newer value comes
        agent.on_frame(refused, START, START, &mut Motion::new());
        assert!(!agent.resend_is_due());
    }

    #[test]
    fn a_pause_is_said_once_and_a_replaced_agent_stays_away() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        assert!(matches!(
            agent.on_frame(frame(&mut buffer, BrainState::Paused), START, START, &mut Motion::new()),
            Some(LoopEvent::Paused)
        ));
        assert!(agent
            .on_frame(frame(&mut buffer, BrainState::Paused), START, START, &mut Motion::new())
            .is_none());
        let replaced = agent.on_frame(frame(&mut buffer, BrainState::Replaced), START, START, &mut Motion::new());
        assert!(matches!(replaced, Some(LoopEvent::Lost(LostReason::Replaced))));
        assert_eq!(agent.wake_at(), None);
    }

    #[test]
    fn a_refusal_in_a_frame_that_gives_no_burst_is_said_with_the_next_one() {
        let refused = Some((3, FrameError::WrongVersion));
        for (state, has_motor_values) in [(BrainState::Running, false), (BrainState::Busy, false), (BrainState::Paused, true)] {
            let mut agent = registered();
            let mut read = |state, burst, has_motor_values, refused| {
                let mut buffer = [0; 64];
                let header = BrainHeader {
                    state,
                    session: 7,
                    burst,
                    sensor_note: SensorNote::Nothing,
                    refused,
                    microseconds_between_bursts: 10_000,
                    has_motor_values,
                    time_ms: burst,
                };
                let bytes = FrameWriter::new_brain(&mut buffer, header).expect("the header fits").finish();
                match agent.on_frame(bytes, START, START, &mut Motion::new()) {
                    Some(LoopEvent::Burst(report, _)) => Some(report.refused),
                    _ => None,
                }
            };
            assert_eq!(read(BrainState::Running, 1, true, None), Some(None));
            assert_eq!(read(state, 2, has_motor_values, refused), None, "{state:?}");
            assert_eq!(read(BrainState::Running, 3, true, None), Some(refused), "{state:?}");
            assert_eq!(read(BrainState::Running, 4, true, None), Some(None), "{state:?}");
        }
    }
}
