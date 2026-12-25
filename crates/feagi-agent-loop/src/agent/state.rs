//! What the computer's agent holds around [`crate::agent_loop::AgentLoop`]: the values of its units, the sensor frames
//! it writes, and the clock. Both ways in of [`super::FeagiAgent`] drive it

use feagi_io_units::GivenName;
use super::{AgentEvent, BurstReport, SensorName, TooOldData, UnitState};
use crate::frames::AreaSet;
use crate::agent_loop::{AgentLoop, LoopEvent};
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
            LoopEvent::Burst(report, areas) => {
                // What can move gets nothing of the brain while it may not
                let is_read = |(_, unit): &(usize, &mut UnitState)| may_move || !unit.is_movable();
                // Burst by burst, so that every command passes the gate in the order it fired in
                for (pass, age) in areas.ages().enumerate() {
                    let of_burst = areas.clone().of_age(age);
                    self.units
                        .iter_mut()
                        .enumerate()
                        .filter(is_read)
                        .for_each(|(_, unit)| unit.read_burst(of_burst.clone(), pass == 0));
                    self.pass_gate();
                }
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
    use super::super::motors::gate_slots;
    use super::super::LostReason;
    use super::*;
    use crate::frames::{place_of, BrainHeader, BrainState, FrameWriter, SensorNote};
    use crate::keys::sensor_key;
    use crate::registration::{AcceptedRegistration, RegisteredArea};
    use feagi_interop::node::feagi_node_id::FeagiNodeID;
    use feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Unit};
    use crate::motor_gate::MotorGateError;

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
        sizes: Vec<[u32; 3]>,
        now: Instant,
        /// The data frame the brain says it used
        used: u32,
    }

    impl Moving {
        fn new(burst: u32) -> Self {
            Self::with(
                &[MotorUnit::RotaryMotor, MotorUnit::PositionalServo].map(|motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor))),
                burst,
            )
        }

        fn with(requests: &[CorticalUnitSpawnRequest], burst: u32) -> Self {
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
            let registration = AcceptedRegistration {
                skipped_kinds: 0,
                session: core::num::NonZeroU32::MIN,
                time_ms: 0,
                areas: areas.iter().copied().collect(),
                stimulated_areas: Default::default(),
                has_death_signal: false,
                created: Default::default(),
            };
            let node = FeagiNodeID::new_random();
            state.registered(Registered { sensor_key: sensor_key(node, node), registration }, now);
            let mut moving = Self {
                state,
                sizes: areas.iter().map(|area| area.size).collect(),
                now,
                used: 1,
            };
            moving.state.motion.sent(1, moving.state.time(now));
            moving.frame(burst.wrapping_sub(2), true, &[]);
            assert!(moving.allow());
            // The first after allowing takes its own burst only
            moving.frame(burst.wrapping_sub(1), true, &[]);
            moving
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
            let header = BrainHeader {
                state,
                session: 1,
                burst,
                sensor_note: SensorNote::Used(self.used),
                refused: None,
                microseconds_between_bursts: 10_000,
                has_motor_values,
                time_ms: 0,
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
            let length = writer.finish().len();
            self.state.on_frame(&buffer[..length], self.now)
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
}
