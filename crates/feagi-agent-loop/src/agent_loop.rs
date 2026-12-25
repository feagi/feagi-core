//! The agent's loop without `std` and without a heap. It never waits and reads no clock: it gets the brain frames and
//! the time, and says what happened. Time is counted from a start that the caller picks

use crate::frames::{BrainHeader, BrainState, FrameAreas, FrameError, read_brain_frame};
use crate::motor_gate::{MotorGate, Slot};
use core::time::Duration;

/// The connection is silent after this many bursts without a brain frame, but not before [`MIN_SILENCE`]
const SILENT_AFTER_BURSTS: u32 = 5;
const MIN_SILENCE: Duration = Duration::from_millis(250);

/// For the first brain frame, as only it says how long a burst takes
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a silent connection is kept, in case the brain was only busy
const KEPT_WHILE_SILENT: Duration = Duration::from_secs(2);

const TIME_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurstReport {
    /// Only tells bursts apart. Wraps around
    pub burst: u32,
    /// The newest sensor frame that was used in this burst or before
    pub newest_sensor_frame: Option<u32>,
    /// A sensor frame the brain refused since the last report
    pub refused: Option<(u32, FrameError)>,
    /// The Death area fired in this burst. Only for an agent with a motor
    pub is_dead: bool,
    /// The time between bursts, as the brain reports it
    pub burst_period_us: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    /// The brain is gone, stuck, or can't be reached
    Silence,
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
    /// A burst ran. Its areas are for the caller to read, and to give to the gate
    Burst(BurstReport, FrameAreas<'a>),
    /// No bursts run. Given once
    Paused,
    /// No motor values come any more
    Lost(LostReason),
}

/// The state of one agent's link to a brain. `S` holds the slots of the speed gate, one per servo or step motor
pub struct AgentLoop<S> {
    /// Servos and step motors pass it. Temporary, see [`crate::motor_gate`]
    pub gate: MotorGate<S>,
    /// Without a registration: when to try next, or never
    next_attempt: Option<Duration>,
    link: Option<Link>,
    motor_rate_hz: Option<f32>,
}

/// What is known about a registration
struct Link {
    session: u32,
    /// The number of the Death area in the frames of this registration
    death_number: Option<u16>,
    last_frame: Duration,
    silent_after: Duration,
    told: Told,
}

/// What was last said about a connection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Running,
    Paused,
    Silent,
}

impl<S: AsMut<[Slot]> + AsRef<[Slot]>> AgentLoop<S> {
    /// A loop without a registration, with a first attempt due at `now`
    pub fn new(gate: MotorGate<S>, now: Duration) -> Self {
        Self {
            gate,
            next_attempt: Some(now),
            link: None,
            motor_rate_hz: None,
        }
    }

    /// How often the agent asked for motor values, if less often than every burst
    pub fn set_motor_rate(&mut self, motor_rate_hz: Option<f32>) {
        self.motor_rate_hz = motor_rate_hz;
    }

    pub fn motor_rate(&self) -> Option<f32> {
        self.motor_rate_hz
    }

    pub fn session(&self) -> Option<u32> {
        self.link.as_ref().map(|link| link.session)
    }

    pub fn is_registered(&self) -> bool {
        self.link.is_some()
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
            Some(link) if link.told == Told::Silent => Some(link.last_frame + link.silent_after + KEPT_WHILE_SILENT),
            Some(link) => Some(link.last_frame + link.silent_after),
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

    pub fn registered(&mut self, session: u32, death_number: Option<u16>, now: Duration) {
        self.gate.clear();
        self.link = Some(Link {
            session,
            death_number,
            last_frame: now,
            silent_after: FIRST_FRAME_TIMEOUT,
            told: Told::Running,
        });
    }

    /// Takes a brain frame. None if it isn't one of this registration, or says nothing new
    pub fn on_frame<'a>(&mut self, payload: &'a [u8], now: Duration) -> Option<LoopEvent<'a>> {
        let link = self.link.as_mut()?;
        let (header, areas) = read_brain_frame(payload).ok().filter(|(header, _)| header.session == link.session)?;
        link.last_frame = now;
        link.silent_after = silence_of(&header, self.motor_rate_hz);
        match header.state {
            BrainState::Running => {
                link.told = Told::Running;
                // Areas that didn't fire are not in a frame
                let death_number = link.death_number;
                let is_dead = areas.clone().any(|area| Some(area.number) == death_number);
                let report = BurstReport {
                    burst: header.burst,
                    newest_sensor_frame: header.newest_sensor_frame,
                    refused: header.refused,
                    is_dead,
                    burst_period_us: header.microseconds_between_bursts,
                };
                Some(LoopEvent::Burst(report, areas))
            }
            BrainState::Replaced => Some(self.lose(LostReason::Replaced, now)),
            BrainState::Stopping => Some(self.lose(LostReason::BrainStopping, now)),
            BrainState::AreasChanged => Some(self.lose(LostReason::AreasChanged, now)),
            BrainState::Paused | BrainState::Unknown => {
                let told = core::mem::replace(&mut link.told, Told::Paused);
                self.gate.end_moves();
                (told != Told::Paused).then_some(LoopEvent::Paused)
            }
        }
    }

    /// What time alone does: a connection falls silent, and is given up later
    pub fn on_time(&mut self, now: Duration) -> Option<LostReason> {
        let link = self.link.as_mut()?;
        let silence = now.saturating_sub(link.last_frame);
        if link.told != Told::Silent && silence >= link.silent_after {
            link.told = Told::Silent;
            self.gate.clear();
            return Some(LostReason::Silence);
        }
        if link.told == Told::Silent && silence >= link.silent_after + KEPT_WHILE_SILENT {
            self.disconnect(Some(now));
        }
        None
    }

    /// The network session ended. Said once, also if the silence was told before
    pub fn network_ended(&mut self, now: Duration) -> Option<LostReason> {
        let was_told = self.link.as_ref()?.told == Told::Silent;
        self.lose(LostReason::Silence, now);
        (!was_told).then_some(LostReason::Silence)
    }

    /// Ends the registration. `next_attempt` is when to try again, or never
    pub fn disconnect(&mut self, next_attempt: Option<Duration>) {
        self.gate.clear();
        self.link = None;
        self.next_attempt = next_attempt;
    }

    fn lose(&mut self, reason: LostReason, now: Duration) -> LoopEvent<'static> {
        self.disconnect((reason != LostReason::Replaced).then_some(now));
        LoopEvent::Lost(reason)
    }
}

fn silence_of(header: &BrainHeader, motor_rate_hz: Option<f32>) -> Duration {
    let between_bursts = Duration::from_micros(u64::from(header.microseconds_between_bursts));
    // With a lower rate, frames are further apart than bursts
    let between_frames = motor_rate_hz.and_then(|rate| Duration::try_from_secs_f32(rate.recip()).ok());
    let between = between_frames.map_or(between_bursts, |between| between.max(between_bursts));
    between.saturating_mul(SILENT_AFTER_BURSTS).max(MIN_SILENCE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::FrameWriter;

    const START: Duration = Duration::from_secs(10);

    fn frame(buffer: &mut [u8], state: BrainState) -> &[u8] {
        let header = BrainHeader {
            state,
            session: 7,
            burst: 1,
            newest_sensor_frame: None,
            refused: None,
            microseconds_between_bursts: 10_000,
        };
        FrameWriter::new_brain(buffer, header).expect("the header fits").finish()
    }

    /// With slots on the stack, as on a chip
    fn registered() -> AgentLoop<[Slot; 2]> {
        let mut agent = AgentLoop::new(MotorGate::new([Slot::new(), Slot::new()]), START);
        assert!(agent.attempt_is_due(START));
        agent.registered(7, None, START);
        agent
    }

    #[test]
    fn a_brain_that_falls_silent_is_lost_once_and_later_given_up() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        assert!(matches!(
            agent.on_frame(frame(&mut buffer, BrainState::Running), START),
            Some(LoopEvent::Burst(..))
        ));
        let silent = START + MIN_SILENCE;
        assert_eq!(agent.wake_at(), Some(silent));
        assert_eq!(agent.on_time(silent - Duration::from_millis(1)), None);
        assert_eq!(agent.on_time(silent), Some(LostReason::Silence));
        assert_eq!(agent.on_time(silent), None);
        assert!(agent.is_registered() && !agent.is_connected());
        assert_eq!(agent.on_time(silent + KEPT_WHILE_SILENT), None);
        assert!(!agent.is_registered() && agent.attempt_is_due(silent + KEPT_WHILE_SILENT));
    }

    #[test]
    fn a_pause_is_said_once_and_a_replaced_agent_stays_away() {
        let mut agent = registered();
        let mut buffer = [0; 64];
        assert!(matches!(
            agent.on_frame(frame(&mut buffer, BrainState::Paused), START),
            Some(LoopEvent::Paused)
        ));
        assert!(agent.on_frame(frame(&mut buffer, BrainState::Paused), START).is_none());
        let replaced = agent.on_frame(frame(&mut buffer, BrainState::Replaced), START);
        assert!(matches!(replaced, Some(LoopEvent::Lost(LostReason::Replaced))));
        assert_eq!(agent.wake_at(), None);
    }
}
