//! The agent's loop. It never waits and reads no clock: it gets the brain frames and the time, and says what happened.
//! Both ways in of [`super::FeagiAgent`] drive it

use super::{AgentEvent, BurstReport, LostReason, NotConfirmed, UnitState};
use crate::connection::Registered;
use crate::frames::{read_brain_frame, BrainHeader, BrainState, FrameAreas};
use crate::keys::Key;
use crate::motor_gate::{MotorGate, Slot};
use crate::registry::is_newer;
use core::ops::ControlFlow;
use core::time::Duration;
use std::time::Instant;

/// The connection is silent after this many bursts without a brain frame, but not before [`MIN_SILENCE`]
const SILENT_AFTER_BURSTS: u32 = 5;
const MIN_SILENCE: Duration = Duration::from_millis(250);

/// For the first brain frame, as only it says how long a burst takes
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a silent connection is kept, in case the brain was only busy
const KEPT_WHILE_SILENT: Duration = Duration::from_secs(2);

const TIME_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(250);

/// A value that has to arrive is sent again after this many bursts without it being used
const SEND_AGAIN_AFTER_BURSTS: u32 = 5;

pub(super) struct AgentLoop {
    pub(super) units: Vec<UnitState>,
    /// Servos and step motors pass it. Temporary, see [`crate::motor_gate`]
    pub(super) gate: MotorGate<Vec<Slot>>,
    /// Where each unit's areas begin in the gate
    pub(super) motor_slots: Vec<Vec<usize>>,
    pub(super) motor_rate_hz: Option<f32>,
    /// What the gate counts its time from
    pub(super) started: Instant,
    pub(super) frame_buffer: Vec<u8>,
    pub(super) last_sequence: u32,
    /// Without a registration: when to try next, or never
    next_attempt: Option<Instant>,
    pub(super) link: Option<Link>,
}

/// What is known about a registration
pub(super) struct Link {
    pub(super) session: u32,
    pub(super) sensor_key: Key,
    /// The number of the Death area in the frames of this registration
    death_number: Option<u16>,
    last_frame: Instant,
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

impl AgentLoop {
    pub(super) fn new(units: Vec<UnitState>, gate: MotorGate<Vec<Slot>>, motor_slots: Vec<Vec<usize>>, max_frame_bytes: usize, now: Instant) -> Self {
        Self {
            units,
            gate,
            motor_slots,
            motor_rate_hz: None,
            started: now,
            frame_buffer: vec![0; max_frame_bytes],
            last_sequence: 0,
            next_attempt: Some(now),
            link: None,
        }
    }

    pub(super) fn is_registered(&self) -> bool {
        self.link.is_some()
    }

    pub(super) fn is_connected(&self) -> bool {
        matches!(
            self.link,
            Some(Link {
                told: Told::Running | Told::Paused,
                ..
            })
        )
    }

    pub(super) fn attempt_is_due(&self, now: Instant) -> bool {
        self.link.is_none() && self.next_attempt.is_some_and(|at| now >= at)
    }

    /// When there is something to do although no frame came
    pub(super) fn wake_at(&self) -> Option<Instant> {
        match &self.link {
            None => self.next_attempt,
            Some(link) if link.told == Told::Silent => Some(link.last_frame + link.silent_after + KEPT_WHILE_SILENT),
            Some(link) => Some(link.last_frame + link.silent_after),
        }
    }

    pub(super) fn connect_again(&mut self, now: Instant) {
        if self.link.is_none() {
            self.next_attempt.get_or_insert(now);
        }
    }

    pub(super) fn attempt_failed(&mut self, now: Instant) {
        self.next_attempt = Some(now + TIME_BETWEEN_ATTEMPTS);
    }

    pub(super) fn registered(&mut self, registered: Registered, now: Instant) {
        let Registered { sensor_key, registration } = registered;
        self.units.iter_mut().for_each(UnitState::forget_values);
        for (number, area) in registration.areas.iter().enumerate() {
            if let Some(unit) = self.units.get_mut(usize::from(area.unit)) {
                unit.set_area_number(area.area, number as u16);
            }
        }
        self.gate.clear();
        self.link = Some(Link {
            session: registration.session.get(),
            sensor_key,
            death_number: registration.number_of_death_signal(),
            last_frame: now,
            silent_after: FIRST_FRAME_TIMEOUT,
            told: Told::Running,
        });
    }

    /// Takes a brain frame. `Continue` if it isn't one of this registration
    pub(super) fn on_frame(&mut self, payload: &[u8], now: Instant) -> ControlFlow<Option<AgentEvent>> {
        let Some(link) = &mut self.link else {
            return ControlFlow::Continue(());
        };
        match read_brain_frame(payload) {
            Ok((header, areas)) if header.session == link.session => ControlFlow::Break(self.take(header, areas, now)),
            _ => ControlFlow::Continue(()),
        }
    }

    fn take(&mut self, header: BrainHeader, areas: FrameAreas<'_>, now: Instant) -> Option<AgentEvent> {
        let motor_rate_hz = self.motor_rate_hz;
        let link = self.link.as_mut()?;
        link.last_frame = now;
        link.silent_after = silence_of(&header, motor_rate_hz);
        match header.state {
            BrainState::Running => {
                link.told = Told::Running;
                // Areas that didn't fire are not in a frame
                let death_number = link.death_number;
                let is_dead = areas.clone().any(|area| Some(area.number) == death_number);
                self.units.iter_mut().for_each(|unit| unit.read_burst(areas.clone()));
                self.pass_gate();
                Some(AgentEvent::Burst(BurstReport {
                    burst: header.burst,
                    newest_sensor_frame: header.newest_sensor_frame,
                    refused: header.refused,
                    is_dead,
                    burst_period_us: header.microseconds_between_bursts,
                }))
            }
            BrainState::Replaced => Some(self.lose(LostReason::Replaced, now)),
            BrainState::Stopping => Some(self.lose(LostReason::BrainStopping, now)),
            BrainState::AreasChanged => Some(self.lose(LostReason::AreasChanged, now)),
            BrainState::Paused | BrainState::Unknown => {
                let told = core::mem::replace(&mut link.told, Told::Paused);
                self.gate.end_moves();
                (told != Told::Paused).then_some(AgentEvent::Paused)
            }
        }
    }

    /// What time alone does: a connection falls silent, and is given up later
    pub(super) fn on_time(&mut self, now: Instant) -> Option<AgentEvent> {
        let link = self.link.as_mut()?;
        let silence = now.saturating_duration_since(link.last_frame);
        if link.told != Told::Silent && silence >= link.silent_after {
            link.told = Told::Silent;
            self.gate.clear();
            return Some(AgentEvent::Lost(LostReason::Silence));
        }
        if link.told == Told::Silent && silence >= link.silent_after + KEPT_WHILE_SILENT {
            self.disconnect(Some(now));
        }
        None
    }

    /// The network session ended. Said once, also if the silence was told before
    pub(super) fn network_ended(&mut self, now: Instant) -> Option<AgentEvent> {
        let was_told = self.link.as_ref()?.told == Told::Silent;
        let event = self.lose(LostReason::Silence, now);
        (!was_told).then_some(event)
    }

    fn lose(&mut self, reason: LostReason, now: Instant) -> AgentEvent {
        self.disconnect((reason != LostReason::Replaced).then_some(now));
        AgentEvent::Lost(reason)
    }

    pub(super) fn disconnect(&mut self, next_attempt: Option<Instant>) {
        self.gate.clear();
        self.link = None;
        self.next_attempt = next_attempt;
    }
}

fn silence_of(header: &BrainHeader, motor_rate_hz: Option<f32>) -> Duration {
    let between_bursts = Duration::from_micros(u64::from(header.microseconds_between_bursts));
    // With a lower rate, frames are further apart than bursts
    let between_frames = motor_rate_hz.and_then(|rate| Duration::try_from_secs_f32(rate.recip()).ok());
    let between = between_frames.map_or(between_bursts, |between| between.max(between_bursts));
    between.saturating_mul(SILENT_AFTER_BURSTS).max(MIN_SILENCE)
}

/// A sensor value that has to arrive: what the events say about it
pub(super) struct Confirmation {
    /// The newest frame that carried it, as given by `send`
    pub(super) sent: Option<u32>,
    bursts_waited: u32,
}

impl Confirmation {
    pub(super) fn new(sent: Option<u32>) -> Self {
        Self { sent, bursts_waited: 0 }
    }

    /// `Break` once it is known whether it arrived. Otherwise whether it has to be sent again
    pub(super) fn take(&mut self, event: AgentEvent) -> ControlFlow<Result<BurstReport, NotConfirmed>, bool> {
        match event {
            AgentEvent::Burst(report) => {
                if let (Some(sent), Some(used)) = (self.sent, report.newest_sensor_frame) {
                    if used == sent || is_newer(used, sent) {
                        return ControlFlow::Break(Ok(report));
                    }
                }
                self.bursts_waited += 1;
            }
            AgentEvent::Connected => self.bursts_waited = SEND_AGAIN_AFTER_BURSTS,
            AgentEvent::Lost(reason) => return ControlFlow::Break(Err(NotConfirmed::Lost(reason))),
            AgentEvent::Nothing | AgentEvent::NotConnected(_) | AgentEvent::Paused => {}
        }
        let again = self.bursts_waited >= SEND_AGAIN_AFTER_BURSTS;
        if again {
            self.bursts_waited = 0;
        }
        ControlFlow::Continue(again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst(newest_sensor_frame: Option<u32>) -> AgentEvent {
        AgentEvent::Burst(BurstReport {
            burst: 0,
            newest_sensor_frame,
            refused: None,
            is_dead: false,
            burst_period_us: 1000,
        })
    }

    #[test]
    fn a_value_is_sent_again_until_a_burst_used_it() {
        let mut confirmation = Confirmation::new(Some(7));
        for round in 0..2 {
            for _ in 1..SEND_AGAIN_AFTER_BURSTS {
                assert_eq!(confirmation.take(burst(Some(6))), ControlFlow::Continue(false), "round {round}");
            }
            assert_eq!(confirmation.take(burst(None)), ControlFlow::Continue(true), "round {round}");
        }
        assert_eq!(confirmation.take(AgentEvent::Nothing), ControlFlow::Continue(false));
        assert_eq!(confirmation.take(AgentEvent::Connected), ControlFlow::Continue(true));
        assert!(matches!(confirmation.take(burst(Some(8))), ControlFlow::Break(Ok(_))));
        assert_eq!(
            confirmation.take(AgentEvent::Lost(LostReason::Silence)),
            ControlFlow::Break(Err(NotConfirmed::Lost(LostReason::Silence)))
        );
    }
}
