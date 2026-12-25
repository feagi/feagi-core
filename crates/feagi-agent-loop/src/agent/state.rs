//! What the computer's agent holds around [`crate::agent_loop::AgentLoop`]: the values of its units, the sensor frames
//! it writes, and the clock. Both ways in of [`super::FeagiAgent`] drive it

use super::{AgentEvent, BurstReport, UnitState};
use crate::frames::AreaSet;
use crate::agent_loop::{AgentLoop, LoopEvent, SensorName, TooOldData};
use crate::connection::Registered;
use crate::frames::{is_newer, max_data_age_ms, FrameError};
use crate::keys::Key;
use crate::motion::Motion;
use crate::motor_gate::{MotorGate, Slot};
use core::ops::ControlFlow;
use core::time::Duration;
use std::time::Instant;

/// A value that has to arrive is sent again after this many bursts without it being used
const SEND_AGAIN_AFTER_BURSTS: u32 = 5;

/// Of how many of the newest sensor frames the sensor with the oldest value is remembered
const FRAMES_REMEMBERED: usize = 32;

pub(super) struct AgentState {
    pub(super) link: AgentLoop<Vec<Slot>>,
    pub(super) motion: Motion,
    pub(super) units: Vec<UnitState>,
    /// Where each unit's areas begin in the gate
    pub(super) motor_slots: Vec<Vec<usize>>,
    /// What the loop's time is counted from
    started: Instant,
    /// Values set before this have no connection to go to
    pub(super) registered_at: Instant,
    pub(super) frame_buffer: Vec<u8>,
    pub(super) last_sequence: u32,
    /// The unit with the oldest new value of each of the last frames, at the frame's number. 0 is no frame
    pub(super) oldest_of_frame: [(u32, u8); FRAMES_REMEMBERED],
    /// Where the sensor frames of the registration go
    pub(super) sensor_key: Option<Key>,
}

impl AgentState {
    pub(super) fn new(units: Vec<UnitState>, gate: MotorGate<Vec<Slot>>, motor_slots: Vec<Vec<usize>>, max_frame_bytes: usize, now: Instant) -> Self {
        Self {
            link: AgentLoop::new(gate, Duration::ZERO),
            motion: Motion::new(),
            units,
            motor_slots,
            started: now,
            registered_at: now,
            frame_buffer: vec![0; max_frame_bytes],
            last_sequence: 0,
            oldest_of_frame: [(0, 0); FRAMES_REMEMBERED],
            sensor_key: None,
        }
    }

    /// The sensor frame `sequence` went out, with `unit` having its oldest new value
    pub(super) fn frame_sent(&mut self, sequence: u32, unit: u8) {
        self.oldest_of_frame[sequence as usize % FRAMES_REMEMBERED] = (sequence, unit);
    }

    /// The unit with the oldest new value of a frame, if the frame is remembered
    pub(super) fn oldest_of(&self, sequence: u32) -> Option<u8> {
        let (of, unit) = self.oldest_of_frame[sequence as usize % FRAMES_REMEMBERED];
        (of == sequence && sequence != 0).then_some(unit)
    }

    /// The one place that turns a program's number for a sensor into words for a person
    pub(super) fn sensor_name(&self, unit: u8) -> Option<SensorName> {
        let kind_of = |unit: &UnitState| match unit {
            UnitState::Sensor { kind, .. } => Some(*kind),
            _ => None,
        };
        let kind = kind_of(self.units.get(usize::from(unit))?)?;
        let of_this_kind = self.units.iter().filter(|unit| kind_of(unit) == Some(kind)).count();
        Some(SensorName { kind, is_one_of_several: of_this_kind > 1 })
    }

    /// What can be said about a frame refused for its age
    pub(super) fn too_old(&self, sequence: u32, burst_period_us: u32) -> Option<TooOldData> {
        let sensor = self.sensor_name(self.oldest_of(sequence)?)?;
        Some(TooOldData {
            sensor,
            limit_ms: max_data_age_ms(burst_period_us),
        })
    }

    /// The loop's time at `now`
    pub(super) fn time(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started)
    }

    pub(super) fn attempt_is_due(&self, now: Instant) -> bool {
        self.link.attempt_is_due(self.time(now))
    }

    /// When there is something to do although no frame came
    pub(super) fn wake_at(&self) -> Option<Instant> {
        self.link.wake_at().map(|at| self.started + at)
    }

    pub(super) fn connect_again(&mut self, now: Instant) {
        self.link.connect_again(self.time(now));
    }

    pub(super) fn attempt_failed(&mut self, now: Instant) {
        self.link.attempt_failed(self.time(now));
    }

    pub(super) fn registered(&mut self, registered: Registered, now: Instant) {
        let Registered { sensor_key, registration } = registered;
        self.units.iter_mut().for_each(UnitState::forget_values);
        let mut movable = AreaSet::default();
        for (number, area) in registration.areas.iter().enumerate() {
            if let Some(unit) = self.units.get_mut(usize::from(area.unit)) {
                unit.set_area_number(area.area, number as u16);
                if unit.is_movable() {
                    movable.insert(number as u16);
                }
            }
        }
        self.sensor_key = Some(sensor_key);
        self.registered_at = now;
        self.link.registered(
            registration.session.get(),
            registration.number_of_death_signal(),
            movable,
            registration.time_ms,
            self.time(now),
            &mut self.motion,
        );
    }

    /// Takes a brain frame. None if it says nothing to the program
    pub(super) fn on_frame(&mut self, payload: &[u8], now: Instant) -> Option<AgentEvent> {
        let now = self.time(now);
        let event = self.link.on_frame(payload, now, &mut self.motion);
        let may_move = self.motion.may_move(now);
        if !may_move {
            self.forget_movable();
        }
        Some(match event? {
            LoopEvent::Burst(mut report, areas) => {
                if let Some((sequence, FrameError::TooOld)) = report.refused {
                    report.too_old = self.too_old(sequence, report.burst_period_us);
                }
                // What can move gets nothing of the brain while it may not
                let is_read = |(_, unit): &(usize, &mut UnitState)| may_move || !unit.is_movable();
                self.units
                    .iter_mut()
                    .enumerate()
                    .filter(is_read)
                    .for_each(|(_, unit)| unit.read_burst(areas.clone()));
                self.pass_gate();
                AgentEvent::Burst(report)
            }
            LoopEvent::Paused => AgentEvent::Paused,
            LoopEvent::Lost(reason) => AgentEvent::Lost(reason),
        })
    }

    pub(super) fn may_move(&self, now: Instant) -> bool {
        self.motion.may_move(self.time(now))
    }

    pub(super) fn has_movable(&self) -> bool {
        self.units.iter().any(UnitState::is_movable)
    }

    /// Back to what a motor holds before its first burst
    fn forget_movable(&mut self) {
        self.units.iter_mut().filter(|unit| unit.is_movable()).for_each(UnitState::forget_values);
        self.link.gate.end_moves();
    }

    /// What time alone does
    pub(super) fn on_time(&mut self, now: Instant) -> Option<AgentEvent> {
        let now = self.time(now);
        self.link.on_time(now, &mut self.motion).map(AgentEvent::Lost)
    }

    /// The network session ended
    pub(super) fn network_ended(&mut self, now: Instant) -> Option<AgentEvent> {
        let now = self.time(now);
        self.link.network_ended(now, &mut self.motion).map(AgentEvent::Lost)
    }

    pub(super) fn disconnect(&mut self, next_attempt: Option<Instant>) {
        let next_attempt = next_attempt.map(|at| self.time(at));
        self.link.disconnect(next_attempt, &mut self.motion);
    }
}

/// How the wait for a sensor value ends
#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    Used(BurstReport),
    /// This frame, or one of the same values before it, was refused for its age
    Refused { sequence: u32, burst_period_us: u32 },
    Lost(super::LostReason),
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
    pub(super) fn take(&mut self, event: AgentEvent) -> ControlFlow<Outcome, bool> {
        match event {
            AgentEvent::Burst(report) => {
                if let (Some(sent), Some((refused, FrameError::TooOld))) = (self.sent, report.refused) {
                    if refused == sent || is_newer(refused, sent) {
                        return ControlFlow::Break(Outcome::Refused {
                            sequence: refused,
                            burst_period_us: report.burst_period_us,
                        });
                    }
                }
                if let (Some(sent), Some(used)) = (self.sent, report.newest_sensor_frame) {
                    if used == sent || is_newer(used, sent) {
                        return ControlFlow::Break(Outcome::Used(report));
                    }
                }
                self.bursts_waited += 1;
            }
            AgentEvent::Connected => self.bursts_waited = SEND_AGAIN_AFTER_BURSTS,
            AgentEvent::Lost(reason) => return ControlFlow::Break(Outcome::Lost(reason)),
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
    use super::super::LostReason;
    use super::*;

    fn burst(newest_sensor_frame: Option<u32>) -> AgentEvent {
        AgentEvent::Burst(BurstReport {
            burst: 0,
            newest_sensor_frame,
            refused: None,
            too_old: None,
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
        assert!(matches!(confirmation.take(burst(Some(8))), ControlFlow::Break(Outcome::Used(_))));
        let mut refused = Confirmation::new(Some(7));
        let report = BurstReport {
            burst: 0,
            newest_sensor_frame: Some(9),
            refused: Some((7, FrameError::TooOld)),
            too_old: None,
            is_dead: false,
            burst_period_us: 1000,
        };
        // A newer frame was used, but not this one
        assert_eq!(refused.take(AgentEvent::Burst(report)), ControlFlow::Break(Outcome::Refused { sequence: 7, burst_period_us: 1000 }));
        assert_eq!(
            confirmation.take(AgentEvent::Lost(LostReason::Silence)),
            ControlFlow::Break(Outcome::Lost(LostReason::Silence))
        );
    }
}
