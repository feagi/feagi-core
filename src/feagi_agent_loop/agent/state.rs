//! What the computer's agent holds around [`crate::feagi_agent_loop::agent_loop::AgentLoop`]: the values of its units, the sensor frames
//! it writes, and the clock. Both ways in of [`super::FeagiAgent`] drive it

use crate::feagi_interop::transport::zenoh::zenoh_std::zenoh_configuration_builder::transport::ZenohLinkTx;
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::ZenohSample;
use crate::feagi_io_units::GivenName;
use super::ordered::{OrderedMotors, OrderedQueue};
use super::{AgentEvent, BurstReport, SensorName, TooOldData, UnitState};
use crate::feagi_agent_loop::frames::read_brain_frame;
use crate::feagi_agent_loop::frames::AreaSet;
use crate::feagi_agent_loop::agent_loop::{AgentLoop, LoopEvent, SILENCE};
use crate::feagi_agent_loop::connection::Registered;
use crate::feagi_agent_loop::frames::{is_newer, max_data_age_ms, FrameError};
use crate::feagi_agent_loop::keys::Key;
use crate::feagi_agent_loop::motion::Motion;
use crate::feagi_agent_loop::motor_gate::{MotorGate, Slot};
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
    /// Set for an agent whose motor values are only shown and move nothing: if a burst came that may be shown
    pub(super) shown: Option<bool>,
    /// Where each unit's areas begin in the gate
    pub(super) motor_slots: Vec<Vec<usize>>,
    /// Of the registration in force
    pub(super) motor_rate_hz: Option<f32>,
    /// When the last frame with motor values of this registration came
    motor_frame_came: Option<Duration>,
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
    /// Where the brain writes to this agent. None before the first registration
    pub(super) brain_keys: Option<[Key; 2]>,
    /// None unless the program asked for the values of every burst
    pub(super) ordered: Option<OrderedQueue>,
}

impl AgentState {
    pub(super) fn new(units: Vec<UnitState>, gate: MotorGate<Vec<Slot>>, motor_slots: Vec<Vec<usize>>, max_frame_bytes: usize, now: Instant) -> Self {
        Self {
            // The network settings don't change the lease, so it is that of every link
            link: AgentLoop::new(gate, Duration::ZERO, Duration::from_millis(ZenohLinkTx::default().lease)),
            motion: Motion::new(),
            units,
            shown: None,
            motor_slots,
            motor_rate_hz: None,
            motor_frame_came: None,
            started: now,
            registered_at: now,
            frame_buffer: vec![0; max_frame_bytes],
            last_sequence: 0,
            oldest_of_frame: [(0, 0); FRAMES_REMEMBERED],
            sensor_key: None,
            brain_keys: None,
            ordered: None,
        }
    }

    /// From here on the motor values are only shown
    pub(super) fn show_only(&mut self) {
        self.shown = Some(false);
    }

    /// What is only shown is older than what was missed, so none of it is kept
    fn end_showing(&mut self) {
        if self.shows_only() {
            self.units.iter_mut().for_each(UnitState::forget_values);
            self.shown = Some(false);
        }
    }

    fn shows_only(&self) -> bool {
        self.shown.is_some()
    }

    /// If the unit can move something and the permission to move guards it
    pub(super) fn needs_permission(&self, unit: &UnitState) -> bool {
        !self.shows_only() && unit.is_movable()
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

    /// The names of a new registration. Frames of an earlier one with other names can't be named any more
    pub(super) fn set_names(&mut self, names: Vec<Option<GivenName>>) {
        for (unit, new) in self.units.iter_mut().zip(names) {
            if let UnitState::Sensor { name, .. } = unit {
                if *name != new {
                    *name = new;
                    self.oldest_of_frame = [(0, 0); FRAMES_REMEMBERED];
                }
            }
        }
    }

    /// How far one full push moves each servo, by unit
    pub(super) fn set_steps(&mut self, steps: &[f32]) {
        for (unit, step) in self.units.iter_mut().zip(steps) {
            if let UnitState::Servo { layout, .. } = unit {
                *layout = layout.with_step(*step).expect("a described step is above 0 and at most 1");
            }
        }
    }

    /// The one place that turns a program's number for a sensor into words for a person
    pub(super) fn sensor_name(&self, unit: u8) -> Option<SensorName> {
        let kind_of = |unit: &UnitState| match unit {
            UnitState::Sensor { kind, .. } => Some(*kind),
            _ => None,
        };
        let UnitState::Sensor { kind, name, .. } = self.units.get(usize::from(unit))? else { return None };
        let kind = *kind;
        let of_this_kind = self.units.iter().filter(|unit| kind_of(unit) == Some(kind)).count();
        Some(SensorName { kind, name: name.clone(), is_one_of_several: of_this_kind > 1 })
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
        let Registered { sensor_key, brain_keys, registration } = registered;
        self.units.iter_mut().for_each(UnitState::forget_values);
        self.shown = self.shown.map(|_| false);
        if let Some(queue) = &mut self.ordered {
            queue.clear();
        }
        let shows_only = self.shows_only();
        let mut movable = AreaSet::default();
        for (number, area) in registration.areas.iter().enumerate() {
            if let Some(unit) = self.units.get_mut(usize::from(area.unit)) {
                unit.set_area_number(area.area, number as u16);
                if unit.is_movable() && !shows_only {
                    movable.insert(number as u16);
                }
            }
        }
        self.sensor_key = Some(sensor_key);
        self.brain_keys = Some(brain_keys);
        self.registered_at = now;
        self.motor_rate_hz = self.link.motor_rate();
        self.motor_frame_came = None;
        self.link.registered(
            registration.session.get(),
            registration.number_of_death_signal(),
            movable,
            registration.time_ms,
            self.time(now),
            &mut self.motion,
        );
    }

    /// A brain frame as it waited since the network gave it
    pub(super) fn on_sample(&mut self, sample: &ZenohSample, now: Instant) -> Option<AgentEvent> {
        let from_brain = self.brain_keys.iter().flatten().any(|key| sample.key == key.as_str());
        from_brain.then(|| self.on_frame(&sample.payload, sample.came, now)).flatten()
    }

    /// Takes a brain frame, which counts from when it `came`. None if it says nothing to the program
    pub(super) fn on_frame(&mut self, payload: &[u8], came: Instant, now: Instant) -> Option<AgentEvent> {
        let (came, now) = (self.time(came), self.time(now));
        let heard = self.link.last_burst();
        let event = self.link.on_frame(payload, came, now, &mut self.motion);
        // With a motor rate in force, a frame without values says which burst the brain is at: that one isn't lost.
        // Before the first snapshot the burst may be the one kept from before the agent registered
        if let (Some(queue), Some(burst), Some(_)) = (&mut self.ordered, self.link.last_burst(), self.motor_rate_hz) {
            let has_no_values = read_brain_frame(payload).is_ok_and(|(header, _)| !header.has_motor_values);
            if heard != Some(burst) && queue.has_started() && has_no_values {
                queue.hear(burst);
            }
        }
        let may_move = self.motion.may_move(came);
        if self.link.take_gap() {
            // A release may be among the values that were dropped
            self.units.iter_mut().for_each(UnitState::release_notes);
            self.end_showing();
        }
        let shows_only = self.shows_only();
        if !may_move {
            self.forget_movable();
        }
        let said = event.map(|event| match event {
            LoopEvent::Burst(report, areas) => {
                // What can move gets nothing of the brain while it may not
                let is_read = |(_, unit): &(usize, &mut UnitState)| may_move || shows_only || !unit.is_movable();
                // What waited unread this long is too old to act on
                let waited = now.saturating_sub(came) >= SILENCE;
                if waited {
                    self.units.iter_mut().for_each(UnitState::release_notes);
                    self.end_showing();
                } else {
                    self.shown = self.shown.map(|_| true);
                }
                // Burst by burst, so that every command passes the gate in the order it fired in
                for (pass, age) in areas.ages().enumerate().filter(|_| !waited) {
                    let of_burst = areas.clone().of_age(age);
                    let before = Duration::from_micros(u64::from(report.burst_period_us)).saturating_mul(u32::from(age));
                    // The newest burst period may not be that of the older bursts. All of them ran after the last frame
                    let at = came.saturating_sub(before);
                    let at = self.motor_frame_came.map_or(at, |last| at.max(last));
                    self.units
                        .iter_mut()
                        .enumerate()
                        .filter(is_read)
                        .for_each(|(_, unit)| unit.read_burst(of_burst.clone(), pass == 0, at));
                    // Else what is kept is of an older burst
                    if may_move {
                        self.pass_gate();
                    }
                }
                self.motor_frame_came = Some(came);
                if let Some(queue) = &mut self.ordered {
                    if waited {
                        queue.skip(report.burst);
                    } else {
                        queue.push(report, &self.units, came);
                    }
                }
                AgentEvent::Burst(report)
            }
            LoopEvent::Paused => {
                if let Some(queue) = &mut self.ordered {
                    queue.interrupt(OrderedMotors::Paused);
                }
                self.silence();
                self.units.iter_mut().for_each(UnitState::reset_controls);
                AgentEvent::Paused
            }
            LoopEvent::Lost(reason) => self.lost(reason),
        });
        // Also after a frame that says nothing to the program, and after the repeats of this one
        self.stop_rotary_motors(now);
        said
    }

    pub(super) fn may_move(&self, now: Instant) -> bool {
        self.motion.may_move(self.time(now))
    }

    pub(super) fn has_movable(&self) -> bool {
        self.units.iter().any(|unit| self.needs_permission(unit))
    }

    fn silence(&mut self) {
        // What is only shown ends with a pause and with a lost brain
        self.units.iter_mut().for_each(UnitState::silence);
        self.end_showing();
    }

    fn lost(&mut self, reason: super::LostReason) -> AgentEvent {
        if let Some(queue) = &mut self.ordered {
            queue.interrupt(OrderedMotors::Lost(reason));
        }
        self.silence();
        self.units.iter_mut().for_each(UnitState::release_pedal);
        AgentEvent::Lost(reason)
    }

    /// Back to what a motor holds before its first burst. Servos keep their speed: a program can take none as full speed
    fn forget_movable(&mut self) {
        let shows_only = self.shows_only();
        for unit in self.units.iter_mut().filter(|unit| !shows_only && unit.is_movable()) {
            if let UnitState::Servo { fired, changed, .. } = unit {
                fired.fill(false);
                changed.fill(false);
            } else {
                unit.forget_values();
            }
        }
    }

    /// A read of the gate. A program that reads before it looks again, after it stood still, gets nothing old
    pub(super) fn read_gate(&mut self, slot: usize, now: Instant) -> Option<f32> {
        let now = self.time(now);
        self.link.end_moves_if_away(now, &self.motion);
        self.link.gate.read(slot, now)
    }

    /// What time alone does
    pub(super) fn on_time(&mut self, now: Instant) -> Option<AgentEvent> {
        let now = self.time(now);
        self.stop_rotary_motors(now);
        self.link.on_time(now, &mut self.motion).map(|reason| self.lost(reason))
    }

    /// The network session ended
    pub(super) fn network_ended(&mut self, now: Instant) -> Option<AgentEvent> {
        let now = self.time(now);
        self.link.network_ended(now, &mut self.motion).map(|reason| self.lost(reason))
    }

    pub(super) fn disconnect(&mut self, next_attempt: Option<Instant>) {
        let next_attempt = next_attempt.map(|at| self.time(at));
        self.link.disconnect(next_attempt, &mut self.motion);
        if let Some(queue) = &mut self.ordered {
            queue.clear();
        }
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
            AgentEvent::Connected { .. } => self.bursts_waited = SEND_AGAIN_AFTER_BURSTS,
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
    use crate::feagi_agent_loop::connection::BRAIN_FRAME_CAPACITY;
    use super::super::motors::gate_slots;
    use super::super::LostReason;
    use super::*;
    use crate::feagi_io_units::{Joint, SpectrumColumn};
    use crate::feagi_agent_loop::frames::{place_of, BrainHeader, BrainState, FrameWriter, SensorNote};
    use crate::feagi_agent_loop::keys::{brain_frame_keys, sensor_key};
    use crate::feagi_agent_loop::registration::{test_uuid, AcceptedRegistration, RegisteredArea};
    use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
    use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Unit};
    use crate::feagi_agent_loop::motor_gate::{MotorGateError, SpeedLimit};
    use crate::feagi_agent_loop::description::{CommandStep, DescriptionRecord, UnitDescription};
    use crate::feagi_agent_loop::registration::FeagiAgentIdentifier;
    use crate::feagi_agent_loop::safe_stop::SafeStop;
    use super::super::FeagiAgent;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;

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
        assert_eq!(confirmation.take(AgentEvent::Connected { groups: Default::default(), changed_motors: Default::default(), changed_sensors: Default::default(), deleted_units: 0 }), ControlFlow::Continue(true));
        assert!(matches!(confirmation.take(burst(Some(8))), ControlFlow::Break(Outcome::Used(_))));
        let mut refused = Confirmation::new(Some(7));
        let report = BurstReport {
            burst: 0,
            newest_sensor_frame: Some(9),
            refused: Some((7, FrameError::TooOld)),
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

    /// Area 0 is a rotary motor, areas 1 to 3 are those of a servo
    const ROTARY: u16 = 0;
    const SERVO: u16 = 1;

    /// An agent with these, connected, that the brain may move. Its motor values came up to the burst before `burst`
    struct Moving {
        state: AgentState,
        areas: Vec<RegisteredArea>,
        sizes: Vec<[u32; 3]>,
        now: Instant,
        /// The data frame the brain says it used
        used: u32,
        /// Between bursts, as the brain says in its frames
        period_us: u32,
    }

    impl Moving {
        fn new(burst: u32) -> Self {
            Self::with(
                &[MotorUnit::RotaryMotor, MotorUnit::PositionalServo].map(|motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor))),
                burst,
            )
        }

        fn with(requests: &[CorticalUnitSpawnRequest], burst: u32) -> Self {
            Self::with_rate(requests, burst, None)
        }

        /// As [`Self::with`], registered with this motor rate
        fn with_rate(requests: &[CorticalUnitSpawnRequest], burst: u32, motor_rate_hz: Option<f32>) -> Self {
            let areas: Vec<RegisteredArea> = requests
                .iter()
                .enumerate()
                .flat_map(|(unit, request)| {
                    let checked = request.check().expect("a unit");
                    checked.areas(0).enumerate().map(move |(area, new)| RegisteredArea {
                        unit: unit as u8,
                        area: area as u8,
                        size: new.size(),
                    })
                })
                .collect();
            let units: Vec<UnitState> = requests
                .iter()
                .enumerate()
                .map(|(unit, request)| UnitState::new(unit as u8, request).expect("a motor"))
                .collect();
            let (slots, motor_slots) = gate_slots(&units);
            let now = Instant::now();
            let mut state = AgentState::new(units, MotorGate::new(slots), motor_slots, 1024, now);
            state.link.set_motor_rate(motor_rate_hz);
            state.motion.stop_without_brain(Duration::from_millis(450));
            let mut moving = Self {
                state,
                areas: areas.clone(),
                sizes: areas.iter().map(|area| area.size).collect(),
                now,
                used: 1,
                period_us: 10_000,
            };
            moving.register();
            moving.state.motion.sent(1, moving.state.time(now));
            moving.frame(burst.wrapping_sub(2), true, &[]);
            assert!(moving.allow());
            // The first after allowing takes its own burst only
            moving.frame(burst.wrapping_sub(1), true, &[]);
            moving
        }

        /// Always with the same session number
        fn register(&mut self) {
            let registration = AcceptedRegistration {
                units_apart: Default::default(),
                changed_sensors: Default::default(),
                skipped_kinds: 0,
                session: core::num::NonZeroU32::MIN,
                time_ms: 0,
                areas: self.areas.iter().copied().collect(),
                stimulated_areas: Default::default(),
                has_death_signal: false,
                groups: Default::default(),
                changed_motors: Default::default(),
                deleted_units: 0,
            };
            let node = FeagiNodeID::new_random();
            let (sensor_key, brain_keys) = (sensor_key(node, node), brain_frame_keys(node, node));
            self.state.registered(Registered { sensor_key, brain_keys, registration }, self.now);
        }

        fn allow(&mut self) -> bool {
            let now = self.state.time(self.now);
            self.state.motion.allow(now)
        }

        fn frame(&mut self, burst: u32, has_motor_values: bool, fired: &[(u16, u8, u32, bool)]) -> Option<AgentEvent> {
            self.send(BrainState::Running, burst, has_motor_values, fired)
        }

        /// `fired`: area, age, column, and if its value is the highest or else the lowest
        fn send(&mut self, state: BrainState, burst: u32, has_motor_values: bool, fired: &[(u16, u8, u32, bool)]) -> Option<AgentEvent> {
            let fired: Vec<(u16, u8, u32, u32)> = fired
                .iter()
                .map(|(area, age, x, is_high)| (*area, *age, *x, if *is_high { 0 } else { self.sizes[usize::from(*area)][2] - 1 }))
                .collect();
            self.send_voxels(state, burst, has_motor_values, &fired)
        }

        /// `fired`: area, age, column and depth
        fn send_voxels(&mut self, state: BrainState, burst: u32, has_motor_values: bool, fired: &[(u16, u8, u32, u32)]) -> Option<AgentEvent> {
            let frame = self.frame_bytes(state, burst, has_motor_values, fired);
            self.state.on_frame(&frame, self.now, self.now)
        }

        fn frame_bytes(&self, state: BrainState, burst: u32, has_motor_values: bool, fired: &[(u16, u8, u32, u32)]) -> Vec<u8> {
            let header = BrainHeader {
                state,
                session: 1,
                burst,
                sensor_note: SensorNote::Used(self.used),
                refused: None,
                microseconds_between_bursts: self.period_us,
                has_motor_values,
                time_ms: self.state.time(self.now).as_millis() as u32,
            };
            let mut buffer = [0; 1024];
            let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("room");
            let mut last_area = None;
            for (area, age, x, z) in fired {
                let size = self.sizes[usize::from(*area)];
                if last_area != Some((*area, *age)) {
                    writer.start_repeated_area(*area, *age).expect("room");
                    last_area = Some((*area, *age));
                }
                writer.write_voxel(place_of([*x, 0, *z], size).expect("in the area"), 1.0).expect("room");
            }
            writer.finish().to_vec()
        }

        fn rotary(&self) -> (f32, bool) {
            match &self.state.units[0] {
                UnitState::Percentages { motors, changed, .. } => (motors[0].values[0], changed[0]),
                _ => panic!("a rotary motor"),
            }
        }

        /// Where the gate moves the servo from 0.5, a second later
        fn servo_moves_to(&mut self) -> f32 {
            let now = self.state.time(self.now + Duration::from_secs(1));
            self.state.link.gate.read(0, now).expect("a position")
        }
    }

    /// Units 0 and 1: a spatial and an angular pointer that name places. 2 and 3: the same that push. Each has one area
    const PUSHED: [usize; 2] = [2, 3];
    const LOWEST: [f32; 2] = [0.0, -1.0];

    fn pointers() -> Moving {
        let kinds = [MotorUnit::SpatialPointer, MotorUnit::AngularPointer];
        let named = kinds.map(|motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor)));
        let pushed = named.map(|request| request.with_frames(Frames::Incremental));
        Moving::with(&[named[0], named[1], pushed[0], pushed[1]], 100)
    }

    impl Moving {
        /// The brain's next burst 50 ms later, with what fired in it, by area, column and depth
        fn tick(&mut self, fired: &[(u16, u32, u32)]) {
            self.now += Duration::from_millis(50);
            self.used += 1;
            self.state.motion.sent(self.used, self.state.time(self.now));
            let fired: Vec<_> = fired.iter().map(|(area, x, z)| (*area, 0, *x, *z)).collect();
            self.send_voxels(BrainState::Running, 300 + self.used, true, &fired);
        }

        fn axes(&mut self, unit: usize) -> [Option<f32>; 3] {
            [0, 1, 2].map(|axis| self.state.read_pointer(unit, 0, axis, self.now))
        }

        fn report(&mut self, unit: usize, position: f32) {
            for axis in 0..3 {
                self.state.report_pointer_position(unit, 0, axis, position, self.now).expect("an axis");
            }
        }
    }

    fn close(values: [Option<f32>; 3], expected: [f32; 3]) -> bool {
        values.iter().zip(expected).all(|(value, expected)| value.is_some_and(|value| (value - expected).abs() < 1e-5))
    }

    /// Spatial places are 0 to 1 and angles -1 to 1, from depth 0 down, as the pointer coder reads them
    #[test]
    fn every_accepted_registration_takes_away_the_permission_to_move() {
        let mut moving = Moving::new(10);
        assert!(moving.state.may_move(moving.now));
        moving.register();
        assert!(!moving.state.may_move(moving.now));
    }

    #[test]
    fn a_pointer_waits_for_a_command_and_moves_from_the_reported_position_to_the_decoded_one() {
        let mut agent = pointers();
        for (unit, lowest) in LOWEST.into_iter().enumerate() {
            let last = agent.sizes[unit][2] - 1;
            let fourth = 4.0 / last as f32;
            agent.report(unit, 0.0);
            agent.tick(&[]);
            assert_eq!(agent.axes(unit), [None; 3], "a position, but no command");
            // Moved by hand before the first command
            agent.report(unit, 0.5);
            agent.tick(&[(unit as u16, 0, 0), (unit as u16, 1, last), (unit as u16, 2, 4)]);
            // One read's move of a range: 0.10 in a quarter second
            let step = (1.0 - lowest) / 60.0;
            let expected = [1.0, lowest, 1.0 - fourth * (1.0 - lowest)];
            let first = expected.map(|end: f32| 0.5 + step.copysign(end - 0.5));
            assert!(close(agent.axes(unit), first), "from the newest report");
            let mut before = agent.axes(unit);
            for _ in 0..150 {
                agent.tick(&[]);
                let now = agent.axes(unit);
                for (now, before) in now.iter().zip(before) {
                    assert!((now.unwrap() - before.unwrap()).abs() <= (1.0 - lowest) / 60.0 + 1e-5);
                }
                before = now;
            }
            assert!(close(before, expected), "{before:?}, not {expected:?}");
        }
        assert_eq!(agent.state.read_pointer(0, 1, 0, agent.now), None, "no such channel");
        assert_eq!(agent.state.read_pointer(0, 0, 3, agent.now), None, "no such axis");
        assert_eq!(
            agent.state.report_pointer_position(0, 0, 0, -0.5, agent.now),
            Err(MotorGateError::NotAPointerPosition { lowest: 0 })
        );
    }

    #[test]
    fn pushes_of_a_pointer_pass_the_gate() {
        let mut agent = pointers();
        for (unit, lowest) in PUSHED.into_iter().zip(LOWEST) {
            let area = unit as u16;
            // The first axis up and the second down. The third isn't pushed
            let push = [(area, 0, 0), (area, 3, 0)];
            agent.tick(&push);
            assert_eq!(agent.axes(unit), [None; 3], "no position");
            agent.report(unit, 0.5);
            assert_eq!(agent.axes(unit), [None; 3], "a position, but no command");
            agent.tick(&push);
            let step = 0.002 * (1.0 - lowest);
            let [first, second, third] = agent.axes(unit);
            assert!((first.unwrap() - (0.5 + step)).abs() < 1e-5, "{first:?}");
            assert!((second.unwrap() - (0.5 - step)).abs() < 1e-5, "{second:?}");
            assert_eq!(third, None);
        }
    }

    fn changed(agent: &Moving, unit: usize) -> &[bool] {
        match &agent.state.units[unit] {
            UnitState::Pointer { changed, .. } => changed,
            _ => panic!("a pointer"),
        }
    }

    #[test]
    fn pushes_that_cancel_out_are_no_command() {
        let mut agent = pointers();
        let area = PUSHED[0] as u16;
        agent.report(PUSHED[0], 0.5);
        agent.tick(&[(area, 0, 0), (area, 1, 0)]);
        assert_eq!(agent.axes(PUSHED[0]), [None; 3]);
        assert_eq!(changed(&agent, PUSHED[0]), [false]);
        agent.tick(&[(area, 0, 0)]);
        assert_eq!(changed(&agent, PUSHED[0]), [true]);
    }

    /// The calls a program makes, on the state of a connected agent
    fn as_program<R>(moving: &mut Moving, call: impl FnOnce(&mut FeagiAgent) -> R) -> R {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target("127.0.0.1:1".parse().unwrap()); // Never connected to
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let id = FeagiAgentIdentifier::try_new("calls").unwrap();
        let mut agent = FeagiAgent::new(network.build().unwrap(), test_uuid("state"), id, &requests, SafeStop::LeftToController).unwrap();
        core::mem::swap(&mut agent.state, &mut moving.state);
        let result = call(&mut agent);
        core::mem::swap(&mut agent.state, &mut moving.state);
        result
    }

    #[test]
    fn the_first_command_starts_from_a_start_position_and_a_top_speed_limits_one_read() {
        const ANGULAR: usize = 1;
        let mut agent = pointers();
        as_program(&mut agent, |program| {
            // Before the start position, which a new limit forgets
            program.set_pointer_speed_limit(ANGULAR, 0, 0, SpeedLimit::TopSpeed(0.2)).unwrap();
            for axis in 0..3 {
                program.set_pointer_start_position(ANGULAR, 0, axis, -0.5).unwrap();
            }
            assert_eq!(
                program.set_pointer_start_position(ANGULAR, 0, 0, -1.5),
                Err(MotorGateError::NotAPointerPosition { lowest: -1 })
            );
            assert_eq!(program.set_pointer_start_position(ANGULAR, 0, 3, 0.0), Err(MotorGateError::NoSuchPointerAxis));
            assert_eq!(program.set_pointer_speed_limit(ANGULAR, 1, 0, SpeedLimit::TopSpeed(0.2)), Err(MotorGateError::NoSuchPointerAxis));
        });
        agent.tick(&[]);
        assert_eq!(agent.axes(ANGULAR), [None; 3]);
        agent.tick(&[(1, 0, 0), (1, 1, 0), (1, 2, 0)]);
        // In -1 to 1 everything is twice over. One read is 50 ms at a fifth of the range per second, or a sixth of the
        // cautious quarter second's move
        let (limited, usual) = (-0.5 + 2.0 * 0.2 * 0.05, -0.5 + 2.0 * 0.1 / 6.0);
        assert!(close(agent.axes(ANGULAR), [limited, usual, usual]));
    }

    #[test]
    fn a_start_position_by_controller_waits_for_the_permission_and_the_command() {
        let mut agent = Moving::new(100);
        as_program(&mut agent, |program| {
            program.set_speed_limit(1, 0, SpeedLimit::ByController).unwrap();
            program.set_start_position(1, 0, 0.3).unwrap();
        });
        agent.state.motion.block();
        for _ in 0..3 {
            agent.tick(&[(SERVO, 0, 0)]);
        }
        assert!(agent.allow());
        assert_eq!(as_program(&mut agent, |program| program.read_servo(1, 0)), None);
        agent.tick(&[(SERVO, 0, 0)]);
        assert_eq!(as_program(&mut agent, |program| program.read_servo(1, 0)), Some(1.0));
    }

    #[test]
    fn a_pointer_start_position_by_controller_waits_for_the_permission_and_the_command() {
        const ANGULAR: usize = 1;
        let mut agent = pointers();
        as_program(&mut agent, |program| {
            program.set_pointer_speed_limit(ANGULAR, 0, 0, SpeedLimit::ByController).unwrap();
            program.set_pointer_start_position(ANGULAR, 0, 0, -0.5).unwrap();
        });
        agent.state.motion.block();
        // A named pointer needs all three axes. Only the first has a position
        let command = [(1, 0, 0), (1, 1, 0), (1, 2, 0)];
        for _ in 0..3 {
            agent.tick(&command);
        }
        assert!(agent.allow());
        assert_eq!(agent.axes(ANGULAR), [None; 3]);
        agent.tick(&command);
        assert_eq!(agent.axes(ANGULAR), [Some(1.0), None, None]);
    }

    #[test]
    fn two_pointer_channels_and_a_servo_move_only_their_own_axes() {
        let pointer = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::SpatialPointer))
            .with_channels(core::num::NonZeroU16::new(2).unwrap());
        let mut agent = Moving::with(&[CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)), pointer], 100);
        let (servo_area, pointer_area) = (0, 3);
        agent.state.link.gate.set_start_position(0, 0.5).unwrap();
        for channel in 0..2 {
            for axis in 0..3 {
                agent.state.report_pointer_position(1, channel, axis, 0.5, agent.now).unwrap();
            }
        }
        let axes = |agent: &mut Moving, channel| [0, 1, 2].map(|axis| agent.state.read_pointer(1, channel, axis, agent.now));
        let servo = |agent: &mut Moving| agent.state.link.gate.read(0, agent.state.time(agent.now));
        let last = agent.sizes[usize::from(pointer_area)][2] - 1;
        let step = 0.1 / 6.0;

        agent.tick(&[(pointer_area, 3, last), (pointer_area, 4, 0), (pointer_area, 5, last)]);
        assert_eq!(axes(&mut agent, 0), [None; 3]);
        assert!(close(axes(&mut agent, 1), [0.5 - step, 0.5 + step, 0.5 - step]));
        assert_eq!(servo(&mut agent), None);

        agent.tick(&[(servo_area, 0, 0)]);
        assert_eq!(axes(&mut agent, 0), [None; 3]);
        assert!(servo(&mut agent).unwrap() > 0.5);

        agent.tick(&[(pointer_area, 0, 0), (pointer_area, 1, last), (pointer_area, 2, 0)]);
        assert!(close(axes(&mut agent, 0), [0.5 + step, 0.5 - step, 0.5 + step]));
    }

    #[test]
    fn a_described_step_is_how_far_a_full_push_moves_a_servo_from_the_next_registration_on() {
        let mut agent = Moving::with(&[CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))], 100);
        agent.state.link.gate.set_start_position(0, 0.5).unwrap();
        let pushed = |agent: &mut Moving, step: Option<f32>, is_registered: bool| {
            as_program(agent, |program| {
                let step = step.map(|step| CommandStep::new(step).unwrap());
                program.describe(&[DescriptionRecord::Unit(UnitDescription { unit: 0, name: Some("Arm"), step })]).unwrap();
                if is_registered {
                    program.take_description();
                }
            });
            let before = agent.state.link.gate.read(0, agent.state.time(agent.now)).unwrap_or(0.5);
            agent.tick(&[(1, 0, 0)]);
            agent.state.link.gate.read(0, agent.state.time(agent.now)).expect("commanded") - before
        };
        assert!((pushed(&mut agent, Some(0.01), false) - 0.002).abs() < 1e-5);
        assert!((pushed(&mut agent, Some(0.01), true) - 0.01).abs() < 1e-5);
        // What is said takes the place of what was said before
        assert!((pushed(&mut agent, None, true) - 0.002).abs() < 1e-5);
    }

    #[test]
    fn a_picture_motor_gives_its_pixels_without_the_permission_and_keeps_them_while_silent() {
        let picture = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::SimpleVisionOutput))
            .with_channel_size(0, [2, 1, 1])
            .expect("an area");
        let mut agent = Moving::with(&[picture], 100);
        let time = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, time, &mut agent.state.motion);
        agent.tick(&[(0, 1, 0)]);
        agent.tick(&[]);
        as_program(&mut agent, |program| {
            assert!(!program.may_move());
            assert_eq!(program.motor_picture(0, 0), Some(&[0, 1][..]));
            assert_eq!(program.motor_picture(0, 1), None);
            assert_eq!(program.changed_channels(0), Some(&[false][..]));
        });
    }

    #[test]
    fn a_picture_of_changes_is_not_taken() {
        let changes = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::SimpleVisionOutput)).with_frames(Frames::Incremental);
        assert!(UnitState::new(0, &changes).is_err());
    }

    #[test]
    fn an_audio_motor_gives_the_spectrum_of_the_last_burst_without_the_permission() {
        let audio = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::AudioOutput))
            .with_channel_size(0, [2, 4, 1])
            .expect("an area");
        let mut agent = Moving::with(&[audio], 100);
        let time = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, time, &mut agent.state.motion);
        agent.tick(&[(0, 1, 0)]);
        let columns = |agent: &mut Moving| as_program(agent, |program| program.motor_spectrum(0, 0).map(<[_]>::to_vec));
        let heard = SpectrumColumn { magnitude: 1.0, phase_step: 0 };
        assert_eq!(columns(&mut agent), Some(vec![SpectrumColumn::default(), heard]));
        agent.tick(&[]);
        assert_eq!(columns(&mut agent), Some(vec![SpectrumColumn::default(); 2]));

        let silence = Some(vec![SpectrumColumn::default(); 2]);
        agent.tick(&[(0, 1, 0)]);
        agent.send(BrainState::Paused, 400, false, &[]);
        assert_eq!(columns(&mut agent), silence, "a pause");
        agent.tick(&[(0, 1, 0)]);
        assert_ne!(columns(&mut agent), silence);
        assert!(agent.state.network_ended(agent.now).is_some());
        assert_eq!(columns(&mut agent), silence, "a lost link");
    }

    #[test]
    fn a_pose_motor_gives_nothing_before_a_command_and_while_motion_is_not_allowed() {
        let pose = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation))
            .with_channel_size(0, [4, 1, 2])
            .expect("an area");
        let mut agent = Moving::with(&[pose], 100);
        let joints = |agent: &mut Moving| as_program(agent, |program| program.read_pose(0, 0).map(<[_]>::to_vec));
        let at_the_end = Some(vec![None, Some(Joint { x: 1.0, y: 0.0, confidence: 1.0 })]);
        agent.tick(&[]);
        assert_eq!(joints(&mut agent), None, "no command");
        agent.tick(&[(0, 3, 1)]);
        // `as_program` reads with the real clock, which the permission of the test must not have left behind
        assert_eq!(joints(&mut agent), at_the_end);

        agent.send(BrainState::Paused, 200, false, &[]);
        assert_eq!(joints(&mut agent), None, "a pause");
        agent.tick(&[]);
        assert!(agent.allow());
        agent.tick(&[]);
        assert_eq!(joints(&mut agent), None, "allowed again, but no new command");
        agent.tick(&[(0, 3, 1)]);
        assert_eq!(joints(&mut agent), at_the_end);
    }

    #[test]
    fn an_on_off_output_gives_nothing_before_it_was_turned_on_and_while_motion_is_not_allowed() {
        let output = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::DigitalGpioOutput));
        let mut agent = Moving::with(&[output], 100);
        let is_on = |agent: &mut Moving| as_program(agent, |program| program.read_on(0, 0));
        agent.tick(&[]);
        assert_eq!(is_on(&mut agent), None, "no command");
        agent.tick(&[(0, 0, 0)]);
        assert_eq!(is_on(&mut agent), Some(true));
        agent.tick(&[]);
        assert_eq!(is_on(&mut agent), Some(false));

        agent.send(BrainState::Paused, 200, false, &[]);
        assert_eq!(is_on(&mut agent), None, "a pause");
        agent.tick(&[]);
        assert!(agent.allow());
        agent.tick(&[]);
        assert_eq!(is_on(&mut agent), None, "allowed again, but no new command");
    }

    /// What lets [`AgentEvent`] grow: a program that ignores an event still sees what it has to stop
    #[test]
    fn what_has_to_stop_shows_without_reading_the_event() {
        use super::super::motors::tests::played;
        use crate::feagi_io_units::{MidiControl, UnitCoder};
        let audio = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::AudioOutput))
            .with_channel_size(0, [2, 4, 1])
            .expect("an area");
        let pose = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation))
            .with_channel_size(0, [4, 1, 2])
            .expect("an area");
        let plain = |motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor));
        let requests = [
            plain(MotorUnit::MidiOutput),
            audio,
            plain(MotorUnit::RotaryMotor),
            plain(MotorUnit::PositionalServo),
            plain(MotorUnit::DigitalGpioOutput),
            pose,
        ];
        let UnitCoder::Midi(midi) = requests[0].check().expect("a unit").coder().expect("a coder") else {
            panic!("an instrument")
        };
        let mut notes = vec![0.0; midi.notes() as usize];
        notes[0] = 1.0;
        let mut fired: Vec<(u16, u32, u32)> = played(midi, 0, 0, &notes, &[None; MidiControl::COUNT])
            .iter()
            .map(|(area, voxel)| {
                assert_eq!(voxel.xyz()[1], 0, "a frame of these tests writes the first row only");
                (*area, voxel.xyz()[0], voxel.xyz()[2])
            })
            .collect();
        // Sound, wheel, servo position, on/off and pose
        fired.extend([(2, 1, 0), (3, 0, 0), (4, 0, 0), (7, 0, 0), (8, 3, 1)]);
        let silent = SpectrumColumn::default();

        #[derive(Debug, Clone, Copy, PartialEq)]
        enum End {
            Pause,
            Silence,
            SilenceThenPause,
            Lease,
            Network,
            Brain(BrainState),
        }
        let ends = [
            End::Pause,
            End::Silence,
            End::SilenceThenPause,
            End::Lease,
            End::Network,
            End::Brain(BrainState::Stopping),
            End::Brain(BrainState::AreasChanged),
            End::Brain(BrainState::Replaced),
        ];
        for (has_timer, end) in [false, true].into_iter().flat_map(|timer| ends.map(|end| (timer, end))) {
            let case = format!("{end:?}, stop timer {has_timer}");
            let mut agent = Moving::with(&requests, 100);
            if !has_timer {
                agent.without_stop_timer();
            }
            agent.state.link.gate.set_start_position(0, 0.5).expect("a position");
            agent.tick(&fired);
            agent.tick(&fired);
            let read = |agent: &mut Moving| {
                as_program(agent, |program| {
                    let is_heard = program.motor_midi(0, 0).is_some_and(|(notes, _)| notes.iter().any(|note| *note > 0.0))
                        || program.motor_spectrum(1, 0).is_some_and(|columns| columns.iter().any(|column| *column != silent));
                    let moves = [
                        program.motor_values(2, 0).is_some_and(|values| values[0] != 0.0),
                        program.read_servo(3, 0).is_some(),
                        program.read_on(4, 0) == Some(true),
                        program.read_pose(5, 0).is_some(),
                    ];
                    (program.is_connected(), is_heard, moves)
                })
            };
            assert_eq!(read(&mut agent), (true, true, [true; 4]), "{case}");

            match end {
                End::Pause => drop(agent.send(BrainState::Paused, 400, false, &[])),
                End::Silence => agent.wait(1000),
                End::SilenceThenPause => {
                    agent.wait(1000);
                    agent.send(BrainState::Paused, 400, false, &[]);
                }
                End::Lease => agent.wait(11_000),
                End::Network => drop(agent.state.network_ended(agent.now)),
                End::Brain(state) => drop(agent.send(state, 400, false, &[])),
            }
            let (is_connected, is_heard, moves) = read(&mut agent);
            // A pause shows in the values alone
            assert_eq!(is_connected, matches!(end, End::Pause | End::SilenceThenPause), "{case}");
            assert!(!is_heard, "{case}");
            if is_connected {
                assert_eq!(moves, [false; 4], "{case}");
            }
            if !matches!(end, End::Silence | End::Pause | End::SilenceThenPause) {
                assert_eq!(moves, [false; 4], "{case}");
            }
            // Without a stop timer a silent brain leaves values: there `is_connected` alone says it
            if end == End::Silence && !has_timer {
                assert!(moves[2], "{case}");
            }
        }
    }

    #[test]
    fn a_queued_sample_counts_from_when_it_came() {
        let mut agent = Moving::new(100);
        let start = agent.now;
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        agent.used = 2;
        let sample = ZenohSample {
            key: agent.state.brain_keys.as_ref().expect("registered")[0].as_str().into(),
            payload: agent.frame_bytes(BrainState::Running, 200, true, &[]),
            came: at(10),
        };
        // What is put on a wildcard key may be anybody's
        let forged = ZenohSample { key: "feagi/**".into(), payload: sample.payload.clone(), came: sample.came };
        assert!(agent.state.on_sample(&forged, at(300)).is_none());
        // Sent late enough that only the age of the burst can end the permission here
        agent.state.motion.sent(2, agent.state.time(at(100)));
        agent.state.on_sample(&sample, at(300));
        assert!(agent.state.may_move(at(440)));
        assert!(!agent.state.may_move(at(480)));
    }

    /// Areas 0, 1 and 2 of the only unit are absolute, incremental and speed
    #[test]
    fn a_servo_gives_nothing_without_a_command_since_motion_was_allowed() {
        let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo));
        let mut agent = Moving::with(&[servo], 100);
        let read = |agent: &mut Moving| agent.state.link.gate.read(0, agent.state.time(agent.now));
        let changed = |agent: &Moving| match &agent.state.units[0] {
            UnitState::Servo { changed, .. } => changed[0],
            _ => panic!("a servo"),
        };
        let (to_the_top, up, equal_pushes) = ([(0, 0, 0)], [(1, 0, 0)], [(1, 0, 0), (1, 1, 0)]);
        agent.state.link.gate.set_start_position(0, 0.5).unwrap();
        agent.tick(&[]);
        assert_eq!(read(&mut agent), None, "a position, but no command");
        agent.tick(&equal_pushes);
        assert_eq!((read(&mut agent), changed(&agent)), (None, false));
        agent.tick(&up);
        assert!(read(&mut agent).is_some_and(|value| (value - 0.502).abs() < 1e-5));
        assert!(changed(&agent));

        agent.send(BrainState::Paused, 200, false, &[]);
        assert_eq!(read(&mut agent), None, "a pause");
        agent.tick(&[]);
        assert!(agent.allow());
        agent.tick(&[]);
        assert_eq!(read(&mut agent), None, "allowed again after a pause");
        agent.tick(&to_the_top);
        assert!(read(&mut agent).is_some_and(|value| value > 0.502 && value <= 0.502 + 0.1 / 6.0 + 1e-5));

        agent.now += Duration::from_secs(1);
        agent.tick(&[]);
        assert!(agent.allow(), "it had ended");
        agent.tick(&[]);
        assert_eq!(read(&mut agent), None, "allowed again after it ran out");
        agent.tick(&up);
        assert!(read(&mut agent).is_some());

        // As if registered again after a lost link
        let time = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, time, &mut agent.state.motion);
        agent.tick(&[]);
        assert!(agent.allow());
        agent.state.link.gate.report_position(0, 0.5, agent.state.time(agent.now)).unwrap();
        agent.tick(&[]);
        assert_eq!(read(&mut agent), None, "after a lost link");
    }

    #[test]
    fn a_servo_speed_is_only_what_the_brain_said() {
        let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo));
        let mut agent = Moving::with(&[servo], 100);
        let speed = |agent: &Moving| agent.state.servo_speed(0, 0);
        // Frames from ahead of the real clock, so that the program's own call still finds the body allowed to move
        agent.now += Duration::from_secs(60);
        agent.tick(&[]);
        assert!(agent.allow());
        agent.tick(&[(0, 0, 0)]);
        assert_eq!(speed(&agent), None, "the speed area never fired");
        agent.tick(&[(2, 0, 0)]);
        let said = speed(&agent).expect("the brain said one");
        assert!((0.0..=1.0).contains(&said), "{said}");
        agent.tick(&[]);
        assert_eq!(speed(&agent), Some(said), "kept while the area is silent");
        assert_eq!(agent.state.servo_speed(0, 1), None);
        assert_eq!(as_program(&mut agent, |program| program.read_servo_speed(0, 0)), Some(said));
        // Nothing is forgotten yet, and the program still gets nothing
        agent.state.disconnect(None);
        assert_eq!(as_program(&mut agent, |program| program.read_servo_speed(0, 0)), None, "a lost link");
        let time = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, time, &mut agent.state.motion);
        agent.tick(&[]);
        assert!(agent.allow());
        agent.tick(&[(2, 0, 0)]);

        agent.send(BrainState::Paused, 200, false, &[]);
        assert_eq!(as_program(&mut agent, |program| program.read_servo_speed(0, 0)), None, "a pause");
        agent.tick(&[]);
        assert!(agent.allow());
        assert_eq!(speed(&agent), Some(said), "as before the pause");
    }

    #[test]
    fn a_pointer_waits_again_after_the_permission_ran_out() {
        let mut agent = pointers();
        let command = [(0, 0, 0), (0, 1, 0), (0, 2, 0)];
        agent.report(0, 0.5);
        agent.tick(&command);
        assert!(agent.axes(0).iter().all(Option::is_some));

        // No frame for a second
        agent.now += Duration::from_secs(1);
        assert_eq!(agent.axes(0), [None; 3]);
        assert!(!agent.allow());
        agent.tick(&[]);
        assert!(agent.allow(), "it had ended");
        // These axes report, so they wait for a new report: they may have been moved since the last one
        agent.tick(&command);
        assert_eq!(agent.axes(0), [None; 3], "no report since");
        agent.report(0, 0.5);
        agent.tick(&[]);
        assert_eq!(agent.axes(0), [None; 3], "allowed again, but no new command");
        agent.tick(&command);
        assert!(agent.axes(0).iter().all(Option::is_some));
    }

    #[test]
    fn a_pointer_waits_again_after_a_pause_and_after_a_lost_link() {
        let mut agent = pointers();
        let command = [(0, 0, 0), (0, 1, 0), (0, 2, 0)];
        agent.report(0, 0.5);
        agent.tick(&command);
        assert!(agent.axes(0).iter().all(Option::is_some));

        agent.send(BrainState::Paused, 200, false, &[]);
        assert_eq!(agent.axes(0), [None; 3]);
        agent.used += 1;
        agent.state.motion.sent(agent.used, agent.state.time(agent.now));
        agent.frame(201, true, &[]);
        assert!(agent.allow());
        agent.report(0, 0.5);
        agent.tick(&[]);
        assert_eq!(agent.axes(0), [None; 3], "allowed again, but no new command");
        agent.tick(&command);
        assert!(agent.axes(0).iter().all(Option::is_some));

        // As if registered again after a lost link
        let time = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, time, &mut agent.state.motion);
        agent.tick(&[]);
        assert!(agent.allow());
        agent.report(0, 0.5);
        agent.tick(&[]);
        assert_eq!(agent.axes(0), [None; 3]);
    }

    /// Bad Wi-Fi: the large frames get lost and the short ones arrive. They must not move the agent's floor
    #[test]
    fn a_repeat_gives_what_fired_in_a_lost_frame_once() {
        let mut agent = Moving::new(100);
        agent.frame(100, true, &[(ROTARY, 0, 0, true)]);
        assert_eq!(agent.rotary(), (1.0, true));
        for burst in 103..106 {
            assert!(agent.frame(burst, false, &[]).is_none());
        }
        agent.frame(106, true, &[(ROTARY, 3, 0, false)]);
        assert_eq!(agent.rotary(), (-1.0, true), "what fired at burst 103, and its flag");
        // Of that burst or before: it was applied, or newer values were
        agent.frame(107, true, &[(ROTARY, 1, 0, true)]);
        assert_eq!(agent.rotary(), (-1.0, false));
        // Late and double frames
        for burst in [107, 105] {
            assert!(agent.frame(burst, true, &[(ROTARY, 0, 0, true)]).is_none());
            assert_eq!(agent.rotary().0, -1.0);
        }
    }

    #[test]
    fn earlier_bursts_pass_the_gate_oldest_first() {
        let mut agent = Moving::new(100);
        agent.state.link.gate.set_start_position(0, 0.5).unwrap();
        // The newest is first in the frame
        agent.frame(102, true, &[(SERVO, 0, 0, false), (SERVO, 2, 0, true)]);
        assert!(agent.servo_moves_to() < 0.5);
    }

    #[test]
    fn after_a_pause_a_busy_brain_or_allowing_again_only_the_frames_own_burst_counts() {
        let older = [(ROTARY, 2, 0, true)];
        let mut agent = Moving::new(100);
        agent.send(BrainState::Busy, 100, false, &[]);
        agent.frame(103, true, &older);
        assert_eq!(agent.rotary().0, 0.0, "after Busy");

        agent.send(BrainState::Paused, 104, false, &[]);
        agent.frame(108, true, &older);
        assert!(agent.allow());
        agent.frame(112, true, &older);
        assert_eq!(agent.rotary().0, 0.0, "after a pause and allowing again");
        agent.frame(116, true, &older);
        assert_eq!(agent.rotary().0, 1.0, "and then again");

        // A permission that ran out, and is given again before the next frame
        agent.now += Duration::from_secs(1);
        agent.state.motion.sent(2, agent.state.time(agent.now));
        agent.used = 2;
        agent.state.motion.block();
        agent.frame(117, true, &[]);
        assert!(agent.allow());
        agent.frame(121, true, &[(ROTARY, 2, 0, false)]);
        assert_eq!(agent.rotary().0, 0.0);
    }

    #[test]
    fn a_new_connection_takes_only_the_frames_own_burst() {
        let mut agent = Moving::new(100);
        // As if registered again, with the same session number
        let now = agent.state.time(agent.now);
        agent.state.link.registered(1, None, AreaSet::default(), 0, now, &mut agent.state.motion);
        agent.state.units.iter_mut().for_each(UnitState::forget_values);
        agent.state.motion.sent(1, now);
        agent.frame(200, true, &[(ROTARY, 2, 0, true)]);
        assert!(agent.allow());
        assert_eq!(agent.rotary().0, 0.0);
    }

    #[test]
    fn ages_reach_over_the_wrap_of_the_bursts_and_up_to_255() {
        // Values came up to the burst u32::MAX - 1
        let mut agent = Moving::new(u32::MAX);
        agent.frame(2, true, &[(ROTARY, 4, 0, true)]);
        assert_eq!(agent.rotary().0, 0.0, "that burst was given");
        let mut agent = Moving::new(u32::MAX);
        agent.frame(2, true, &[(ROTARY, 3, 0, true)]);
        assert_eq!(agent.rotary().0, 1.0, "the one after it");
        // More than 255 bursts without a frame: every age there is counts
        for gap in [256, 257, 1000] {
            let mut agent = Moving::new(100);
            agent.frame(99 + gap, true, &[(ROTARY, 255, 0, true)]);
            assert_eq!(agent.rotary().0, 1.0, "{gap}");
        }
        let mut agent = Moving::new(100);
        agent.frame(354, true, &[(ROTARY, 255, 0, true)]);
        assert_eq!(agent.rotary().0, 0.0, "255 bursts ago is the burst that was given");
    }

    const WHEEL: CorticalUnitSpawnRequest = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor));

    impl Moving {
        /// For brains too slow for the stop timer
        fn without_stop_timer(&mut self) {
            self.state.motion = Motion::new();
            self.state.motion.registered();
            assert!(self.allow());
        }

        /// `after_ms` later a frame comes. The brain keeps getting what is sent, so the permission holds
        fn after(&mut self, after_ms: u64, burst: u32, has_motor_values: bool, fired: &[(u16, u8, u32, bool)]) {
            self.now += Duration::from_millis(after_ms);
            self.used += 1;
            self.state.motion.sent(self.used, self.state.time(self.now));
            self.frame(burst, has_motor_values, fired);
        }

        /// Time alone
        fn wait(&mut self, after_ms: u64) {
            self.now += Duration::from_millis(after_ms);
            self.state.on_time(self.now);
        }
    }

    const FIRED: [(u16, u8, u32, bool); 1] = [(ROTARY, 0, 0, true)];

    const LEASE_MS: u64 = 10_000;

    impl Moving {
        /// A registration without a stop timer, as a body has by default, that was allowed to move
        fn by_default(burst: u32) -> Self {
            let mut agent = Self::new(burst);
            agent.without_stop_timer();
            agent.state.link.gate.set_start_position(0, 0.5).expect("a position");
            agent
        }

        /// As [`Self::by_default`], with this stop timer if any
        fn stopping_after(burst: u32, milliseconds: Option<u64>) -> Self {
            let mut agent = Self::by_default(burst);
            if let Some(milliseconds) = milliseconds {
                agent.state.motion.stop_without_brain(Duration::from_millis(milliseconds));
                agent.after(0, burst - 1, true, &[]);
                agent.after(0, burst, true, &[]);
                assert!(agent.allow());
            }
            agent
        }

        /// Only the time passes, looked at every 50 ms as by a program. Says what was told
        fn silent_for(&mut self, milliseconds: u64) -> Vec<LostReason> {
            let mut told = Vec::new();
            for _ in 0..milliseconds / 50 {
                self.now += Duration::from_millis(50);
                if let Some(AgentEvent::Lost(reason)) = self.state.on_time(self.now) {
                    told.push(reason);
                }
            }
            told
        }

        fn servo(&mut self) -> Option<f32> {
            let now = self.state.time(self.now);
            self.state.link.gate.read(0, now)
        }

        fn joint_at(&mut self, position: f32) {
            let now = self.state.time(self.now);
            self.state.link.gate.report_position(0, position, now).expect("a position");
        }
    }

    /// A stop timer in milliseconds, none by default, and a gap that is shorter
    const TIMERS_AND_GAPS: [(Option<u64>, u64); 3] = [(None, 3000), (Some(2000), 1200), (Some(5000), 3000)];

    const BOTH: [(u16, u8, u32, bool); 2] = [(ROTARY, 0, 0, true), (SERVO, 0, 0, true)];

    /// The servo here never reports, so "from where it was left" holds only for a servo without feedback: nothing else
    /// says where it is. One that reports waits for its next report, as in the test of a reported servo below
    #[test]
    fn a_gap_without_a_stop_timer_stops_the_wheel_and_the_body_goes_on_by_itself() {
        let mut agent = Moving::by_default(100);
        for burst in 100..110 {
            agent.after(10, burst, true, &BOTH);
            agent.servo();
        }
        // The speed area of the servo
        agent.after(10, 110, true, &[(ROTARY, 0, 0, true), (SERVO, 0, 0, true), (SERVO + 2, 0, 0, true)]);
        assert!(agent.state.servo_speed(1, 0).is_some());
        assert_eq!(agent.rotary().0, 1.0);
        let held = agent.servo();
        assert_eq!(agent.silent_for(3000), [LostReason::Silence], "told once");
        assert!(agent.state.link.is_registered() && agent.state.may_move(agent.now));
        assert_eq!(agent.rotary().0, 0.0);
        assert_eq!(agent.servo(), None, "the move ended");
        agent.after(10, 400, true, &BOTH);
        assert_eq!(agent.rotary().0, 1.0, "without a call");
        // From where it was left, not from the start position or the end of the old move
        let (held, value) = (held.expect("moving"), agent.servo().expect("commanded"));
        assert!(value >= held && value <= held + 0.1 / 6.0 + 1e-5, "{held} {value}");
    }

    /// The joint is moved by hand in a pause or a gap, and the command comes before the next report. A servo that
    /// reports waits for that report: from the position kept before, the first value lay far from the joint
    #[test]
    fn a_reported_servo_gets_no_value_far_from_its_joint_after_a_pause_or_a_gap() {
        use crate::feagi_agent_loop::motor_gate::SpeedLimit;
        for (limit, most) in [(SpeedLimit::Cautious, 0.1 / 6.0), (SpeedLimit::TopSpeed(0.5), 0.025)] {
            for pause in [false, true] {
                for commanded in [true, false] {
                    let what = format!("{limit:?}, pause {pause}, commanded {commanded}");
                    let mut agent = Moving::by_default(100);
                    agent.state.link.gate.set_speed_limit(0, limit).expect("a limit");
                    agent.joint_at(0.5);
                    let mut joint = 0.5;
                    for burst in 100..110 {
                        let fired: &[_] = if commanded { &BOTH } else { &[] };
                        agent.after(10, burst, true, fired);
                        joint = agent.servo().unwrap_or(joint);
                        agent.joint_at(joint);
                    }
                    assert_eq!(agent.servo().is_some(), commanded, "{what}");
                    if pause {
                        agent.send(BrainState::Paused, 110, false, &[]);
                    }
                    agent.silent_for(3000);
                    // Moved by hand, and no report before the command
                    let joint = 0.1;
                    let near = |given: Option<f32>| {
                        let is_near = given.is_none_or(|given| (given - joint).abs() <= most + 1e-5);
                        assert!(is_near, "{what}: {given:?} with the joint at {joint}");
                    };
                    agent.after(10, 400, true, &BOTH);
                    near(agent.servo());
                    agent.after(10, 401, true, &BOTH);
                    near(agent.servo());
                    agent.joint_at(joint);
                    near(agent.servo());
                    agent.after(10, 402, true, &BOTH);
                    let given = agent.servo();
                    assert!(given.is_some(), "{what}: commanded after the report");
                    near(given);
                }
            }
        }
    }

    /// The program stood still, with a full queue of frames waiting or none, and the arm dropped meanwhile. Frames came
    /// every 10 ms. No value until a report and a new command, also with a report just before it stood still
    #[test]
    fn a_frozen_program_gives_nothing_until_a_new_report() {
        for waiting in [0, 10, BRAIN_FRAME_CAPACITY, 300] {
            for report_first in [true, false] {
                let what = format!("{waiting} frames waiting, report first {report_first}");
                let mut agent = Moving::by_default(100);
                agent.joint_at(0.5);
                for burst in 100..110 {
                    agent.after(10, burst, true, &BOTH);
                    agent.joint_at(0.5);
                }
                assert!(agent.servo().is_some(), "{what}");
                let start = agent.now;
                let back = start + Duration::from_secs(3);
                // Moved to 0.1 while the program stood
                for step in 0..waiting {
                    agent.now = start + Duration::from_millis(10 * (step as u64 + 1));
                    agent.used += 1;
                    agent.state.motion.sent(agent.used, agent.state.time(agent.now));
                    let frame = agent.frame_bytes(BrainState::Running, 110 + step as u32, true, &[(SERVO, 0, 0, 0)]);
                    let came = agent.now;
                    agent.state.on_frame(&frame, came, back);
                }
                agent.now = back;
                if report_first {
                    // As a program that reads before it looks
                    agent.joint_at(0.1);
                    assert_eq!(agent.state.read_gate(0, back), None, "{what}: before the look");
                } else {
                    agent.state.on_time(back);
                    assert_eq!(agent.servo(), None, "{what}: before the report");
                    agent.joint_at(0.1);
                }
                agent.state.on_time(back);
                assert_eq!(agent.servo(), None, "{what}: no new command");
                agent.after(10, 500, true, &BOTH);
                let given = agent.servo().expect("commanded");
                assert!((given - 0.1).abs() <= 0.1 / 6.0 + 1e-5, "{what}: {given}");
            }
        }
    }

    /// Looks often enough, so nothing ends: also with a brain of 0.1 bursts a second
    #[test]
    fn a_program_that_looks_every_100_ms_loses_nothing() {
        for period_ms in [100, 10_000] {
            let mut agent = Moving::by_default(100);
            agent.period_us = period_ms * 1000;
            let (mut joint, mut given) = (0.5_f32, 0);
            agent.joint_at(joint);
            for step in 1..=400u32 {
                agent.now += Duration::from_millis(100);
                if step % (period_ms / 100) == 0 {
                    agent.used += 1;
                    agent.state.motion.sent(agent.used, agent.state.time(agent.now));
                    agent.frame(100 + step, true, &BOTH);
                }
                agent.state.on_time(agent.now);
                agent.joint_at(joint);
                if let Some(value) = agent.servo() {
                    assert!((value - joint).abs() <= 0.1 / 6.0 + 1e-5, "period {period_ms} ms: {value} from {joint}");
                    (joint, given) = (value, given + 1);
                }
            }
            assert!(given >= 10, "period {period_ms} ms: {given} values, joint at {joint}");
        }
    }

    /// The loop of a slow program: read the joint, report it, look, read the servo, every 2 s. The joint also sags between
    /// the passes, and each value starts from where it was just reported. At 100 bursts a second this goes round the queue
    /// of 64 waiting frames: every frame is read here
    #[test]
    fn a_slow_loop_that_reports_before_it_looks_moves_its_servo() {
        for bursts_a_second in [30, 100] {
            let mut agent = Moving::by_default(100);
            agent.period_us = 1_000_000 / bursts_a_second;
            agent.joint_at(0.5);
            let mut joint = 0.5_f32;
            let mut burst = 100;
            for pass in 0..10 {
                let start = agent.now;
                let back = start + Duration::from_secs(2);
                joint -= 0.005;
                agent.now = back;
                agent.joint_at(joint);
                for step in 0..2 * bursts_a_second {
                    agent.now = start + Duration::from_micros(u64::from(agent.period_us) * u64::from(step + 1));
                    agent.used += 1;
                    agent.state.motion.sent(agent.used, agent.state.time(agent.now));
                    burst += 1;
                    let frame = agent.frame_bytes(BrainState::Running, burst, true, &[(SERVO, 0, 0, 0)]);
                    let came = agent.now;
                    agent.state.on_frame(&frame, came, back);
                }
                agent.now = back;
                agent.state.on_time(back);
                let value = agent.servo().unwrap_or_else(|| panic!("{bursts_a_second} a second, pass {pass}: nothing"));
                let moved = value - joint;
                assert!(moved > 0.0 && moved <= 0.1 / 6.0 + 1e-5, "{bursts_a_second} a second: {value} from {joint}");
                joint = value;
            }
        }
    }

    /// A report just as the brain fell silent is not good for any time
    #[test]
    fn a_report_early_in_a_silence_is_old_when_the_brain_is_back() {
        let mut agent = Moving::by_default(100);
        agent.joint_at(0.5);
        for burst in 100..110 {
            agent.after(10, burst, true, &BOTH);
            agent.joint_at(0.5);
        }
        while agent.silent_for(50).is_empty() {}
        agent.joint_at(0.5);
        agent.silent_for(3000);
        // Moved to 0.1 without a report
        agent.after(10, 400, true, &BOTH);
        agent.after(10, 401, true, &BOTH);
        assert_eq!(agent.servo(), None, "no report since");
        agent.joint_at(0.1);
        agent.after(10, 402, true, &BOTH);
        let given = agent.servo().expect("commanded");
        assert!((given - 0.1).abs() <= 0.1 / 6.0 + 1e-5, "{given}");
    }

    impl Moving {
        /// The next pass of a program's loop, 20 ms later: `next_event` with the frame that waits, if any
        fn pass(&mut self, frame: Option<(BrainState, u32, &[(u16, u8, u32, bool)])>) -> [Option<AgentEvent>; 2] {
            self.now += Duration::from_millis(20);
            let said = frame.and_then(|(state, burst, fired)| {
                self.used += 1;
                self.state.motion.sent(self.used, self.state.time(self.now));
                self.send(state, burst, state == BrainState::Running, fired)
            });
            [said, self.state.on_time(self.now)]
        }

        fn read(&mut self) -> Option<f32> {
            self.state.read_gate(0, self.now)
        }

        fn start_at(&mut self, position: f32) {
            self.state.link.gate.set_start_position(0, position).expect("a position");
        }
    }

    /// `next_event`, report, read. The joint is moved by hand in a pause or a silence, and reported on
    #[test]
    fn a_reported_servo_moves_from_its_last_report_after_a_pause_and_a_silence() {
        use crate::feagi_agent_loop::motor_gate::SpeedLimit;
        for limit in [SpeedLimit::Cautious, SpeedLimit::TopSpeed(0.5), SpeedLimit::ByController] {
            for pause in [true, false] {
                let what = format!("{limit:?}, pause {pause}");
                let mut agent = Moving::by_default(100);
                agent.state.link.gate.set_speed_limit(0, limit).expect("a limit");
                let (mut joint, mut given) = (0.5, None);
                for burst in 101..111 {
                    agent.pass(Some((BrainState::Running, burst, &BOTH)));
                    agent.joint_at(joint);
                    given = agent.read();
                    joint = given.unwrap_or(joint);
                }
                assert!(given.is_some(), "{what}: not moving");
                for step in 0..150 {
                    agent.pass((pause && step % 5 == 0).then_some((BrainState::Paused, 110, &[])));
                    // A silence is only noticed after 0.45 s, and until then the move goes on
                    if !pause && step < 30 {
                        agent.joint_at(joint);
                        joint = agent.read().unwrap_or(joint);
                    } else {
                        agent.joint_at(0.1);
                        assert_eq!(agent.read(), None, "{what}: pass {step}");
                    }
                }
                for burst in 400..405 {
                    agent.pass(Some((BrainState::Running, burst, &[])));
                    agent.joint_at(0.1);
                    assert_eq!(agent.read(), None, "{what}: no new command");
                }
                agent.pass(Some((BrainState::Running, 405, &BOTH)));
                agent.joint_at(0.1);
                let value = agent.read().unwrap_or_else(|| panic!("{what}: not moved"));
                let is_right = match limit {
                    SpeedLimit::Cautious => value > 0.1 && value <= 0.1 + 0.1 / 6.0 + 1e-5,
                    SpeedLimit::TopSpeed(speed) => value > 0.1 && value <= 0.1 + speed * 0.05 + 1e-5,
                    SpeedLimit::ByController => (value - 1.0).abs() < 1e-5,
                };
                assert!(is_right, "{what}: {value}");
            }
        }
    }

    /// Report, `next_event`, read every 2 s, with the whole target given to the controller
    #[test]
    fn a_slow_loop_moves_a_servo_by_controller() {
        use crate::feagi_agent_loop::motor_gate::SpeedLimit;
        let mut agent = Moving::by_default(100);
        agent.state.link.gate.set_speed_limit(0, SpeedLimit::ByController).expect("a limit");
        for pass in 0..10 {
            let (start, burst) = (agent.now, 101 + 60 * pass);
            let back = start + Duration::from_secs(2);
            agent.now = back;
            agent.joint_at(0.5);
            for step in 0..60 {
                agent.now = start + Duration::from_micros(33_333 * u64::from(step + 1));
                agent.used += 1;
                agent.state.motion.sent(agent.used, agent.state.time(agent.now));
                let frame = agent.frame_bytes(BrainState::Running, burst + step, true, &[(SERVO, 0, 0, 0)]);
                let came = agent.now;
                agent.state.on_frame(&frame, came, back);
            }
            agent.now = back;
            agent.state.on_time(back);
            assert_eq!(agent.read(), Some(1.0), "pass {pass}");
        }
    }

    /// Without reports, the program gives the last value as the start position at `Connected`, `Paused` and `Lost`
    #[test]
    fn a_servo_without_reports_moves_from_the_start_position_given_at_each_event() {
        use crate::feagi_agent_loop::motor_gate::SpeedLimit;
        for limit in [SpeedLimit::Cautious, SpeedLimit::TopSpeed(0.5), SpeedLimit::ByController] {
            for timer in [None, Some(500)] {
                for pause in [true, false] {
                    let what = format!("{limit:?}, timer {timer:?}, pause {pause}");
                    let mut agent = Moving::stopping_after(100, timer);
                    agent.state.link.gate.set_speed_limit(0, limit).expect("a limit");
                    // At `Connected`
                    agent.start_at(0.5);
                    let mut last = 0.5;
                    for burst in 101..111 {
                        agent.pass(Some((BrainState::Running, burst, &BOTH)));
                        last = agent.read().unwrap_or(last);
                    }
                    assert!(last > 0.5, "{what}: {last}");
                    let (mut told, mut since) = (0, 0);
                    // 3 s of looks after the event, and a bound if none comes
                    for step in 0..400 {
                        if since == 150 {
                            break;
                        }
                        let frame = (pause && step % 5 == 0).then_some((BrainState::Paused, 110, &[][..]));
                        for event in agent.pass(frame).into_iter().flatten() {
                            if matches!(event, AgentEvent::Paused | AgentEvent::Lost(_)) {
                                agent.start_at(last);
                                told += 1;
                            }
                        }
                        // Until the event, which for a silence takes 0.45 s, the move goes on
                        if told == 0 {
                            last = agent.read().unwrap_or(last);
                        } else {
                            since += 1;
                            assert_eq!(agent.read(), None, "{what}: pass {step} after the event");
                        }
                    }
                    assert_eq!((told, since), (1, 150), "{what}");
                    for burst in 400..405 {
                        agent.pass(Some((BrainState::Running, burst, &[])));
                    }
                    if timer.is_some() {
                        assert!(agent.allow(), "{what}");
                    }
                    agent.pass(Some((BrainState::Running, 405, &[(SERVO, 0, 0, false)])));
                    let value = agent.read().unwrap_or_else(|| panic!("{what}: not moved"));
                    let is_right = match limit {
                        SpeedLimit::Cautious => value < last && value >= last - 0.1 / 6.0 - 1e-5,
                        SpeedLimit::TopSpeed(speed) => value < last && value >= last - speed * 0.05 - 1e-5,
                        SpeedLimit::ByController => value.abs() < 1e-5,
                    };
                    assert!(is_right, "{what}: {value} from {last}");
                }
            }
        }
    }

    #[test]
    fn a_stop_time_of_half_a_second_needs_6_bursts_a_second() {
        // 5.9 and 6 bursts a second
        for (period_us, is_allowed) in [(169_492, false), (166_667, true)] {
            let mut agent = Moving::new(100);
            agent.state.motion.stop_without_brain(Duration::from_millis(500));
            agent.period_us = period_us;
            agent.after(10, 100, true, &[]);
            assert_eq!(agent.allow(), is_allowed, "{period_us} us between bursts");
        }
    }

    #[test]
    fn a_command_fired_in_a_gap_is_not_applied() {
        for (timer, gap) in TIMERS_AND_GAPS {
            // Lost on the way, and repeated by the first frame after the gap
            let mut agent = Moving::stopping_after(100, timer);
            agent.after(10, 101, true, &[]);
            agent.silent_for(gap);
            agent.after(10, 400, true, &[(ROTARY, 3, 0, true)]);
            assert!(agent.state.may_move(agent.now));
            assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}");
            // Held back by the link, and all given at once when it is back
            let (mut agent, start) = steady(timer);
            for (burst, sent) in [(103, 210), (104, gap / 2)] {
                agent.late(start, burst, sent, gap, true);
                assert!(agent.state.may_move(agent.now));
                assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}, burst {burst}");
            }
            agent.late(start, 400, gap, gap, true);
            assert!(agent.rotary().1, "the frame of now counts");
        }
    }

    impl Moving {
        /// Reads at `came_ms` the frame of `burst` that the brain sent at `sent_ms`, when it had what was sent then. Both
        /// count from `start`
        fn late(&mut self, start: Instant, burst: u32, sent_ms: u64, came_ms: u64, fires: bool) {
            self.now = start + Duration::from_millis(sent_ms);
            self.used += 1;
            self.state.motion.sent(self.used, self.state.time(self.now));
            let fired: &[_] = if fires { &[(ROTARY, 0, 0, 0)] } else { &[] };
            let frame = self.frame_bytes(BrainState::Running, burst, true, fired);
            self.now = start + Duration::from_millis(came_ms);
            self.state.on_frame(&frame, self.now, self.now);
        }
    }

    /// Frames at 0, 100 and 200 ms after the start, none of them firing
    fn steady(timer: Option<u64>) -> (Moving, Instant) {
        let mut agent = Moving::stopping_after(99, timer);
        let start = agent.now;
        for step in 0..3 {
            agent.late(start, 100 + step, 100 * u64::from(step), 100 * u64::from(step), false);
        }
        (agent, start)
    }

    #[test]
    fn what_the_link_holds_over_two_gaps_moves_nothing() {
        for (timer, gap) in TIMERS_AND_GAPS {
            let (mut agent, start) = steady(timer);
            // Fired at 233 ms, arrives after the gap. Then another gap, and the rest
            agent.late(start, 103, 233, gap, true);
            agent.silent_for(500);
            for (burst, sent) in [(104, gap / 3), (105, gap * 2 / 3)] {
                agent.late(start, burst, sent, gap + 500, true);
                assert!(agent.state.may_move(agent.now));
                assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}, fired at {sent} ms");
            }
            agent.late(start, 106, gap + 550, gap + 550, true);
            assert_eq!(agent.rotary().0, 1.0, "of now");
        }
    }

    #[test]
    fn a_backlog_that_drains_slowly_moves_nothing() {
        for (timer, gap) in TIMERS_AND_GAPS {
            let (mut agent, start) = steady(timer);
            // The frames of the gap arrive four times as fast as they were sent
            let frames = (gap - 200) / 100;
            for step in 0..frames {
                let (sent, came) = (300 + 100 * step, gap + 25 * step);
                agent.late(start, 103 + step as u32, sent, came, true);
                assert!(agent.state.may_move(agent.now));
                assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}, fired {} ms before", came - sent);
            }
            let now = gap + 25 * frames;
            agent.late(start, 140, now, now, true);
            assert_eq!(agent.rotary().0, 1.0);
        }
    }

    #[test]
    fn a_late_frame_before_a_gap_hides_no_age() {
        for (timer, gap) in TIMERS_AND_GAPS {
            let (mut agent, start) = steady(timer);
            agent.late(start, 103, 300, 700, false);
            agent.late(start, 104, gap - 500, gap, true);
            assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}, fired 500 ms before");
        }
    }

    #[test]
    fn a_brain_clock_that_stood_still_holds_nothing_for_good() {
        let (mut agent, start) = steady(None);
        // The brain's computer slept for 20 s: its clock goes on from 300 ms
        for step in 0..8u64 {
            agent.late(start, 103 + step as u32, 300 + 100 * step, 20_000 + 100 * step, true);
            assert_eq!(agent.rotary().0 == 1.0, step >= 5, "after {} ms", 100 * step);
        }
    }

    /// 12 s of a brain and a link that delays by up to 30 ms, with short frames and sent data every 100 ms
    #[test]
    fn a_healthy_brain_loses_no_motion_and_no_command_with_any_fitting_stop_timer() {
        // The time between bursts in milliseconds, every how many of them there is a motor frame, and the shortest timer
        for (period, every, shortest) in [(1000, 1, 3000), (166, 1, 450), (33, 1, 450), (33, 6, 450), (10, 1, 450), (10, 20, 450)] {
            for timer in [None, Some(shortest), Some(5000)] {
                let what = format!("a burst every {period} ms, a motor frame every {every}, timer {timer:?}");
                let mut agent = Moving::stopping_after(100, timer);
                agent.period_us = period * 1000;
                let (start, mut commands) = (agent.now, 0);
                for ms in 1..=12_000 {
                    let sent_at = start + Duration::from_millis(ms);
                    if ms % 100 == 1 {
                        agent.used += 1;
                        agent.state.motion.sent(agent.used, agent.state.time(sent_at));
                    }
                    let is_burst = ms % u64::from(period) == 0;
                    if !is_burst && ms % 100 != 50 {
                        continue;
                    }
                    let came = agent.now.max(sent_at + Duration::from_millis(ms / 700 % 3 * 15));
                    let burst = 100 + (ms / u64::from(period)) as u32;
                    let is_motor = is_burst && burst.is_multiple_of(every);
                    let fired: &[_] = if is_motor { &[(ROTARY, 0, 0, 0)] } else { &[] };
                    agent.now = sent_at;
                    let frame = agent.frame_bytes(BrainState::Running, burst, is_motor, fired);
                    agent.now = came;
                    agent.state.on_frame(&frame, came, came);
                    agent.state.on_time(came);
                    assert!(agent.state.may_move(came), "{what}: stopped after {ms} ms");
                    if is_motor {
                        assert_eq!(agent.rotary(), (1.0, true), "{what}: after {ms} ms");
                        commands += 1;
                    }
                }
                assert!(commands >= 12, "{what}: {commands}");
            }
        }
    }

    /// The shortest stop time at a motor rate of 5: every frame on time, and only the empty sensor frames that the agent
    /// sends by itself
    #[test]
    fn a_healthy_brain_at_a_motor_rate_of_5_never_stops_a_body_with_the_shortest_timer() {
        // The time between bursts in microseconds, and every how many bursts a motor frame comes
        for (period_us, every) in [(100_000u64, 2), (33_333, 6)] {
            for (look, phase) in core::iter::once((1, 0)).chain((0..100).map(|phase| (100, phase))) {
                let mut agent = Moving::stopping_after(100, Some(450));
                agent.state.link.set_motor_rate(Some(5.0));
                agent.period_us = period_us as u32;
                let start = agent.now;
                let at = |ms| start + Duration::from_millis(ms);
                // Each sensor frame and when it went. The brain uses the newest that went before its burst
                let mut sent = vec![(agent.used, 0)];
                let (mut on_the_way, mut commands) = (std::collections::VecDeque::new(), 0);
                for ms in 1..=10_000u64 {
                    let burst = ms * 1000 / period_us;
                    if burst != (ms - 1) * 1000 / period_us {
                        let is_motor = burst.is_multiple_of(every);
                        let fired: &[_] = if is_motor { &[(ROTARY, 0, 0, 0)] } else { &[] };
                        agent.used = sent.iter().rev().find(|(_, went)| *went < ms).expect("one went").0;
                        agent.now = at(ms);
                        let frame = agent.frame_bytes(BrainState::Running, 100 + burst as u32, is_motor, fired);
                        on_the_way.push_back((frame, at(ms + 1), is_motor));
                    }
                    if ms % look != phase {
                        continue;
                    }
                    let now = at(ms);
                    while on_the_way.front().is_some_and(|(_, came, _)| *came <= now) {
                        let (frame, came, is_motor) = on_the_way.pop_front().expect("a frame");
                        agent.state.on_frame(&frame, came, now);
                        commands += u32::from(is_motor);
                    }
                    agent.state.on_time(now);
                    assert!(agent.state.may_move(now), "{period_us} us, looks every {look} ms from {phase}: stopped after {ms} ms");
                    let &(last, went) = sent.last().expect("one went");
                    if went == 0 || ms - went >= 100 {
                        agent.state.motion.sent(last + 1, agent.state.time(now));
                        sent.push((last + 1, ms));
                    }
                }
                assert!(commands >= 45, "{commands}");
            }
        }
    }

    #[test]
    fn nothing_old_is_shown_after_a_stall_or_a_gap() {
        let pose = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation))
            .with_channel_size(0, [4, 1, 2])
            .expect("an area");
        let mut agent = Moving::with(&[pose], 100);
        // As an agent that only shows: no stop timer, and registered without anything that may move
        agent.state.show_only();
        agent.state.motion = Motion::new();
        agent.register();
        let joints = |agent: &mut Moving| as_program(agent, |program| program.read_pose(0, 0).map(<[_]>::to_vec));
        agent.after(10, 100, true, &[(0, 0, 1, true)]);
        assert!(joints(&mut agent).is_some());

        // A frame that waited unread
        let frame = agent.frame_bytes(BrainState::Running, 101, true, &[]);
        let came = agent.now;
        agent.now += Duration::from_millis(450);
        agent.state.on_frame(&frame, came, agent.now);
        assert_eq!(joints(&mut agent), None);

        agent.after(10, 102, true, &[(0, 0, 1, true)]);
        assert!(joints(&mut agent).is_some());
        // Frames that never came
        agent.after(3000, 400, true, &[]);
        assert_eq!(joints(&mut agent), None);
    }

    #[test]
    fn what_waited_unread_moves_nothing() {
        for (timer, gap) in TIMERS_AND_GAPS {
            for waited in [450, gap] {
                let (mut agent, _) = steady(timer);
                let frame = agent.frame_bytes(BrainState::Running, 103, true, &[(ROTARY, 0, 0, 0)]);
                let came = agent.now;
                agent.now += Duration::from_millis(waited);
                let event = agent.state.on_frame(&frame, came, agent.now);
                assert!(matches!(event, Some(AgentEvent::Burst(_))), "the burst is still said");
                assert_eq!(agent.rotary().0, 0.0, "timer {timer:?}, waited {waited} ms");
                let frame = agent.frame_bytes(BrainState::Running, 104, true, &[(ROTARY, 0, 0, 0)]);
                agent.state.on_frame(&frame, agent.now, agent.now + Duration::from_millis(449));
                assert_eq!(agent.rotary().0, 1.0);
            }
        }
    }

    /// A program can take no speed as full speed
    #[test]
    fn a_servo_keeps_its_speed_over_a_gap_and_a_pause_but_not_into_a_new_registration() {
        for timer in [None, Some(450), Some(5000)] {
            let mut agent = Moving::stopping_after(100, timer);
            agent.after(10, 101, true, &[(SERVO, 0, 0, true), (SERVO + 2, 0, 0, false)]);
            let said = agent.state.servo_speed(1, 0).expect("the brain said one");
            assert!(said < 0.5, "{said}");
            agent.silent_for(3000);
            agent.after(10, 400, true, &[]);
            agent.allow();
            assert_eq!(agent.state.servo_speed(1, 0), Some(said), "a gap, timer {timer:?}");
            agent.send(BrainState::Paused, 400, false, &[]);
            assert_eq!(agent.servo(), None, "it moves nothing by itself");
            agent.after(10, 401, true, &[]);
            agent.allow();
            assert_eq!(agent.state.servo_speed(1, 0), Some(said), "a pause, timer {timer:?}");
            agent.after(10, 402, true, &[]);
            assert_eq!(agent.servo(), None, "no old command came back");
            agent.register();
            assert_eq!(agent.state.servo_speed(1, 0), None, "a new registration");
        }
    }

    #[test]
    fn a_cut_towards_the_brain_ends_the_permission_after_the_stop_time() {
        let mut agent = Moving::new(100);
        agent.state.motion.stop_without_brain(Duration::from_secs(2));
        agent.after(10, 100, true, &[]);
        assert!(agent.allow());
        let start = agent.now;
        // Frames keep coming, and the brain says it used what was sent at the start
        for step in 1..=30u32 {
            agent.now = start + Duration::from_millis(100 * u64::from(step));
            agent.state.motion.sent(agent.used + step, agent.state.time(agent.now));
            agent.frame(100 + step, true, &[]);
            assert_eq!(agent.state.may_move(agent.now), step < 20, "after {step}00 ms");
        }
    }

    #[test]
    fn a_stop_timer_turned_on_counts_nothing_that_showed_before() {
        let mut agent = Moving::by_default(100);
        agent.period_us = 1_000_000;
        agent.after(10, 100, true, &[]);
        agent.state.motion.stop_without_brain(Duration::from_millis(500));
        assert!(!agent.allow(), "before the next frame");
    }

    #[test]
    fn a_gap_longer_than_the_lease_ends_the_registration() {
        let mut agent = Moving::by_default(100);
        agent.after(10, 100, true, &BOTH);
        assert_eq!(agent.silent_for(LEASE_MS - 50), [LostReason::Silence]);
        assert!(agent.state.link.is_registered());
        assert_eq!(agent.silent_for(100).len(), 1, "the end is told, before the next attempt to connect");
        assert!(!agent.state.link.is_registered() && !agent.state.may_move(agent.now));
        assert!(!agent.allow(), "not without a registration");
    }

    #[test]
    fn a_brain_with_a_burst_every_10_minutes_stays_registered_and_allowed() {
        let mut agent = Moving::by_default(100);
        agent.period_us = 600_000_000;
        agent.after(10, 100, true, &BOTH);
        for step in 1..=18_000u32 {
            agent.now += Duration::from_millis(100);
            let is_burst = step % 6000 == 0;
            let told = agent.state.on_time(agent.now);
            assert!(told.is_none(), "{step}: {told:?}");
            agent.frame(100 + step / 6000, is_burst, &[]);
        }
        assert!(agent.state.link.is_connected() && agent.state.may_move(agent.now));
    }

    #[test]
    fn a_brain_too_slow_for_the_stop_time_is_not_allowed() {
        let mut agent = Moving::new(100);
        agent.state.motion.stop_without_brain(Duration::from_millis(500));
        agent.period_us = 1_000_000;
        agent.after(10, 100, true, &[]);
        assert!(!agent.allow() && agent.state.motion.is_brain_too_slow());
        agent.period_us = 166_000;
        agent.after(10, 101, true, &[]);
        assert!(agent.allow() && !agent.state.motion.is_brain_too_slow());
        agent.period_us = 170_000;
        agent.after(10, 102, true, &[]);
        assert!(!agent.state.may_move(agent.now), "it slowed down");
    }

    #[test]
    fn a_pause_without_a_stop_timer_stops_the_body_and_needs_no_new_call() {
        let mut agent = Moving::by_default(100);
        agent.after(10, 100, true, &BOTH);
        assert!(matches!(agent.send(BrainState::Paused, 100, false, &[]), Some(AgentEvent::Paused)));
        assert!(!agent.state.may_move(agent.now));
        assert_eq!((agent.rotary().0, agent.servo()), (0.0, None));
        agent.after(3000, 101, true, &BOTH);
        assert!(agent.state.may_move(agent.now));
        assert_eq!(agent.rotary().0, 1.0, "fresh after the pause");
    }

    #[test]
    fn a_wheel_that_fires_now_and_then_never_stops() {
        for rate in [5, 10, 30, 100] {
            for every in 1..=3 {
                let mut agent = Moving::with(&[WHEEL], 100);
                agent.without_stop_timer();
                agent.period_us = 1_000_000 / rate;
                for i in 0..30 {
                    let fired: &[_] = if i % every == 0 { &FIRED } else { &[] };
                    agent.after(u64::from(1000 / rate), 100 + i, true, fired);
                    assert_eq!(agent.rotary().0, 1.0, "{rate} bursts/s, every {every}, burst {i}");
                }
            }
        }
    }

    #[test]
    fn a_silent_wheel_stops_at_its_time_and_a_new_command_moves_it_again() {
        let mut agent = Moving::with(&[WHEEL], 100);
        agent.after(10, 100, true, &FIRED);
        for burst in 101..105 {
            agent.after(100, burst, true, &[]);
        }
        agent.wait(99);
        assert_eq!(agent.rotary(), (1.0, false), "not before");
        agent.wait(1);
        assert_eq!(agent.rotary(), (0.0, false), "at the time, and that is no command");
        agent.after(10, 105, true, &[]);
        assert_eq!(agent.rotary(), (0.0, false));
        agent.after(10, 106, true, &FIRED);
        assert_eq!(agent.rotary(), (1.0, true));
        // A frame without motor values stops it too
        for burst in 107..111 {
            agent.after(100, burst, true, &[]);
        }
        assert_eq!(agent.rotary().0, 1.0);
        agent.after(100, 111, false, &[]);
        assert_eq!(agent.rotary(), (0.0, false));
    }

    #[test]
    fn a_repeat_counts_from_when_it_fired() {
        let mut agent = Moving::with(&[WHEEL], 100);
        agent.period_us = 100_000;
        // The loop's time is past the age of the repeat
        agent.after(300, 100, true, &[]);
        // Fired at burst 101, whose frame was lost
        agent.after(300, 103, true, &[(ROTARY, 2, 0, true)]);
        assert_eq!(agent.rotary().0, 1.0);
        agent.wait(299);
        assert_eq!(agent.rotary().0, 1.0);
        // 4 bursts of 100 ms are under the set 0.5 s, of which 0.2 s had passed
        agent.wait(1);
        assert_eq!(agent.rotary().0, 0.0);
    }

    #[test]
    fn a_low_motor_rate_stops_no_wheel_between_its_frames() {
        let mut agent = Moving::with_rate(&[WHEEL], 100, Some(5.0));
        agent.period_us = 100_000;
        agent.state.set_rotary_stop_time(0, Duration::from_millis(200)).unwrap();
        // Fires every 3rd burst, and a motor frame every 2nd burst repeats what fired last
        for burst in 100..130 {
            let is_motor = burst % 2 == 0;
            let age = (burst % 3) as u8;
            let fired: &[_] = if is_motor { &[(ROTARY, age, 0, true)] } else { &[] };
            agent.after(100, burst, is_motor, fired);
            // Burst 102 is the first firing the loop takes: 99 ran before the last frame
            if burst >= 102 {
                assert_eq!(agent.rotary().0, 1.0, "burst {burst}");
            }
        }
        // At 2 motor frames a second the permission runs out between them, so only the time is looked at here
        let mut agent = Moving::with_rate(&[WHEEL], 100, Some(2.0));
        agent.after(10, 100, true, &FIRED);
        agent.wait(1499);
        assert_eq!(agent.rotary().0, 1.0, "three frame intervals");
        agent.wait(1);
        assert_eq!(agent.rotary().0, 0.0);
    }

    #[test]
    fn a_slower_brain_does_not_make_a_repeat_too_old() {
        let mut agent = Moving::with_rate(&[WHEEL], 100, Some(5.0));
        for burst in 0..6 {
            agent.after(200, 100 + 20 * burst, true, &[]);
        }
        // Now 20 bursts a second: 15 of them would reach far back before the last frame
        agent.period_us = 50_000;
        agent.after(200, 216, true, &[(ROTARY, 15, 0, true)]);
        assert_eq!(agent.rotary().0, 1.0);
        // Three frames of 200 ms from the last frame before, and a little as the rate is an f32
        agent.wait(399);
        assert_eq!(agent.rotary().0, 1.0);
        agent.wait(2);
        assert_eq!(agent.rotary().0, 0.0);
    }

    #[test]
    fn the_set_time_holds_and_4_bursts_of_a_slow_brain_count_above_it() {
        // The time set, the time between bursts, and how long the speed is held
        for (set, period_us, held) in [
            (Some(200), 10_000, 200),
            (Some(2000), 10_000, 2000),
            (None, 500_000, 2000),
            (Some(2000), 1_000_000, 4000),
        ] {
            let mut agent = Moving::with(&[WHEEL], 100);
            agent.without_stop_timer();
            if let Some(set) = set {
                agent.state.set_rotary_stop_time(0, Duration::from_millis(set)).unwrap();
            }
            agent.period_us = period_us;
            agent.after(10, 100, true, &FIRED);
            agent.wait(held - 1);
            assert_eq!(agent.rotary().0, 1.0, "{set:?} {period_us}");
            agent.wait(1);
            assert_eq!(agent.rotary().0, 0.0, "{set:?} {period_us}");
        }
    }

    #[test]
    fn a_very_slow_brain_stops_no_wheel_between_its_commands() {
        // One burst in 10 minutes, and the longest a brain frame can say
        for period_us in [600_000_000, u32::MAX] {
            let period_ms = u64::from(period_us / 1000);
            let mut agent = Moving::with(&[WHEEL], 100);
            agent.without_stop_timer();
            agent.period_us = period_us;
            agent.after(10, 100, true, &[]);
            agent.after(10, 101, true, &FIRED);
            // Two bursts without a command, and a repeat of an age that reaches back over them
            agent.after(period_ms, 102, true, &[]);
            agent.after(period_ms, 103, true, &[]);
            assert_eq!(agent.rotary().0, 1.0, "{period_us}");
            agent.after(period_ms, 104, true, &[(ROTARY, 0, 0, true)]);
            assert_eq!(agent.rotary().0, 1.0, "{period_us}");
            agent.after(period_ms, 108, true, &[(ROTARY, 255, 0, true)]);
            assert_eq!(agent.rotary().0, 1.0, "{period_us}");
        }
    }

    #[test]
    fn frames_lost_for_two_bursts_stop_no_wheel() {
        let mut agent = Moving::with(&[WHEEL], 100);
        agent.period_us = 100_000;
        agent.after(300, 100, true, &FIRED);
        agent.after(300, 103, true, &[(ROTARY, 2, 0, true)]);
        assert_eq!(agent.rotary().0, 1.0);
    }

    #[test]
    fn a_silent_channel_stops_beside_a_firing_one() {
        let two = WHEEL.with_channels(core::num::NonZeroU16::new(2).expect("2"));
        let mut agent = Moving::with(&[two], 100);
        agent.after(10, 100, true, &[(ROTARY, 0, 0, true), (ROTARY, 0, 1, true)]);
        for burst in 101..108 {
            agent.after(100, burst, true, &[(ROTARY, 0, 1, true)]);
        }
        let UnitState::Percentages { motors, changed, .. } = &agent.state.units[0] else {
            panic!("a rotary motor")
        };
        assert_eq!(motors[0].values, [0.0, 1.0]);
        assert_eq!(changed, &[false, true]);
    }

    #[test]
    fn a_count_and_an_incremental_wheel_have_no_stop() {
        let count = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::CountOutput));
        let mut agent = Moving::with(&[count], 100);
        agent.after(10, 100, true, &FIRED);
        agent.wait(5000);
        let UnitState::Percentages { motors, stop, .. } = &agent.state.units[0] else {
            panic!("a count")
        };
        assert!(stop.is_none());
        assert_ne!(motors[0].values[0], 0.0);
        let stepped = UnitState::new(0, &WHEEL.with_frames(Frames::Incremental)).expect("a wheel");
        assert!(matches!(stepped, UnitState::Percentages { stop: None, .. }));
    }
}
