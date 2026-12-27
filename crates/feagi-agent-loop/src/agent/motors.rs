//! The motor side of [`FeagiAgent`]: decoding what fired and reading the values

use super::state::AgentState;
use super::{FeagiAgent, UnitState, ValueShape};
use crate::frames::FrameAreas;
use crate::motor_gate::{Command, MotorGateError, Slot};
use feagi_io_units::{GazeState, GridLayout, PercentageLayout, ServoState, SlidersState, Voxel};
use std::time::Instant;

pub(super) struct MotorArea {
    pub(super) size: [u32; 3],
    pub(super) number: Option<u16>,
    /// Of the last burst
    pub(super) voxels: Vec<Voxel>,
}

pub(super) struct PercentageMotor {
    pub(super) layout: PercentageLayout,
    pub(super) values: Vec<f32>,
}

pub(super) struct GridMotor {
    pub(super) layout: GridLayout,
    pub(super) values: Vec<f32>,
}

impl UnitState {
    /// Back to what a motor holds before its first burst. A silent area keeps what it gave last, which must not be
    /// taken for a value of a new connection
    pub(super) fn forget_values(&mut self) {
        match self {
            Self::Sensor { .. } => {}
            Self::Percentages { motors, changed, .. } => {
                motors.iter_mut().for_each(|motor| motor.values.fill(0.0));
                changed.fill(false);
            }
            Self::Grids { motors, changed, .. } => {
                motors.iter_mut().for_each(|motor| motor.values.fill(0.0));
                changed.fill(false);
            }
            Self::Servo { states, changed, .. } => {
                states.fill(ServoState::new());
                changed.fill(false);
            }
            Self::Gaze { states, .. } => states.fill(GazeState::new()),
            Self::Sliders { start, state, .. } => *state = *start,
        }
    }

    /// Sliders keep their values, and forget which of them were commanded
    pub(super) fn forget_commands(&mut self) {
        if let Self::Sliders { state, .. } = self {
            state.take();
        }
    }

    /// Takes over what fired in a burst. An area that isn't in the frame was silent. `changed` adds up over the bursts
    /// of one frame, from `is_first` on
    pub(super) fn read_burst(&mut self, frame: FrameAreas<'_>, is_first: bool) {
        let read_voxels = |areas: &mut Vec<MotorArea>| {
            for area in areas {
                area.voxels.clear();
                if let Some(in_frame) = frame.clone().find(|in_frame| Some(in_frame.number) == area.number) {
                    area.voxels.extend(in_frame.voxels_in(area.size));
                }
            }
        };
        match self {
            Self::Sensor { .. } => {}
            Self::Percentages {
                areas,
                motors,
                changed,
                scratch,
                ..
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), scratch, &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
                }
            }
            Self::Grids { areas, motors, changed, .. } => {
                read_voxels(areas);
                // A grid is only cleared before its new values while its flag is not set
                let before = (!is_first).then(|| changed.clone());
                changed.fill(false);
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
                }
                for (flag, was) in changed.iter_mut().zip(before.into_iter().flatten()) {
                    *flag |= was;
                }
            }
            Self::Servo {
                areas,
                layout,
                states,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), voxels(2), scratch, states, changed)
                    .expect("the buffers were made for this layout");
            }
            Self::Gaze {
                areas,
                layout,
                states,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), scratch, states, changed)
                    .expect("the buffers were made for this layout");
            }
            Self::Sliders {
                areas,
                layout,
                state,
                scratch,
                ..
            } => {
                read_voxels(areas);
                for area in areas {
                    layout
                        .decode(area.voxels.iter(), scratch, state)
                        .expect("the buffers were made for this layout");
                }
            }
        }
    }
}

impl FeagiAgent {
    //region Motors

    /// What an area of a motor gives. All areas of a servo have the servo's shape
    pub fn motor_shape(&self, unit: usize, area: usize) -> Option<ValueShape> {
        match self.state.units.get(unit)? {
            UnitState::Percentages { motors, .. } => Some(ValueShape::of(&motors.get(area)?.layout)),
            UnitState::Grids { motors, .. } => Some(ValueShape::of_grid(&motors.get(area)?.layout)),
            UnitState::Servo { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Servo {
                channels: layout.channels().get(),
            }),
            UnitState::Sensor { .. } | UnitState::Gaze { .. } | UnitState::Sliders { .. } => None,
        }
    }

    /// How many areas a unit has
    pub fn area_count(&self, unit: usize) -> Option<usize> {
        Some(match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => areas.len(),
            UnitState::Percentages { areas, .. }
            | UnitState::Grids { areas, .. }
            | UnitState::Servo { areas, .. }
            | UnitState::Gaze { areas, .. }
            | UnitState::Sliders { areas, .. } => areas.len(),
        })
    }

    /// A unit that may give something: not one that can move something while the brain may not move the body
    fn open_unit(&self, unit: usize) -> Option<&UnitState> {
        let found = self.state.units.get(unit)?;
        (!found.is_movable() || self.may_move()).then_some(found)
    }

    /// The values of all channels of an area, if the unit is a motor other than a servo and doesn't move in steps.
    /// An agent can't read a motor that moves in steps yet.
    /// While the link is down they stay those of the last burst, until a new connection
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.open_unit(unit)? {
            UnitState::Percentages { motors, in_steps: false, .. } => Some(&motors.get(area)?.values),
            UnitState::Grids { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    // The calls below are temporary, as is `crate::motor_gate`: pipeline stages will replace them

    /// The servo's position to move to, at most as fast as the speed limit. None until its position is given. While
    /// it is held as stuck, the position its joint was found at. A servo moves slower when it is read fewer than 20 times
    /// a second. None as well while the link is down: the position has to be given again
    pub fn read_servo(&mut self, unit: usize, channel: u16) -> Option<f32> {
        self.open_unit(unit)?;
        let slot = self.servo_slot(unit, channel)?;
        self.state.link.gate.read(slot, self.state.time(Instant::now()))
    }

    /// Where the servo is, at any time: see [`crate::motor_gate::MotorGate::report_position`]
    pub fn report_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.report_position(slot, position, self.state.time(Instant::now()))
    }

    /// See [`crate::motor_gate::MotorGate::set_start_position`]: a wrong position makes the servo jump
    pub fn set_start_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.set_start_position(slot, position)
    }

    /// The servo's top speed as a fraction of its range per second, which sets how far one read may move it. None takes it back
    pub fn set_top_speed(&mut self, unit: usize, channel: u16, per_second: impl Into<Option<f32>>) -> Result<f32, MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.set_top_speed(slot, per_second)
    }

    fn servo_slot(&self, unit: usize, channel: u16) -> Option<usize> {
        match self.state.units.get(unit)? {
            UnitState::Servo { states, .. } if usize::from(channel) < states.len() => {
                Some(self.state.motor_slots.get(unit)?.first()? + usize::from(channel))
            }
            _ => None,
        }
    }

    /// Which channels of a motor got something in the last burst. While the link is down it stays that of the last
    /// burst, until a new connection
    pub fn changed_channels(&self, unit: usize) -> Option<&[bool]> {
        match self.open_unit(unit)? {
            UnitState::Percentages { changed, .. } | UnitState::Grids { changed, .. } | UnitState::Servo { changed, .. } => Some(changed),
            UnitState::Sensor { .. } | UnitState::Gaze { .. } | UnitState::Sliders { .. } => None,
        }
    }

    /// One channel of a gaze, and if x, y and the size got a command since the last take: apply only those. A later frame may
    /// bring a missed one from the same permission, none from before it. None without permission, a gaze or the channel
    pub fn take_gaze(&mut self, unit: usize, channel: u16) -> Option<(GazeState, [bool; 3])> {
        self.open_unit(unit)?;
        let UnitState::Gaze { states, .. } = self.state.units.get_mut(unit)? else {
            return None;
        };
        let state = states.get_mut(usize::from(channel))?;
        let fired = state.take_fired();
        Some((*state, fired))
    }

    /// The image sliders of a unit, with which of them got a command since the last take: apply only those. Only received
    /// commands count: bursts that were missed or left out by a motor rate aren't replayed. None while the brain is lost,
    /// and for another kind of unit
    pub fn take_sliders(&mut self, unit: usize) -> Option<SlidersState> {
        if !self.state.link.is_connected() {
            return None;
        }
        match self.state.units.get_mut(unit)? {
            UnitState::Sliders { state, .. } => Some(state.take()),
            _ => None,
        }
    }

    /// Where the sliders stand now and after every new registration, so that the brain's steps go on from there.
    /// Commands not yet taken are discarded. False, and nothing changes, for another kind of unit
    pub fn set_sliders_start(&mut self, unit: usize, mut at: SlidersState) -> bool {
        let Some(UnitState::Sliders { start, state, .. }) = self.state.units.get_mut(unit) else {
            return false;
        };
        at.take();
        (*start, *state) = (at, at);
        true
    }

    //endregion
}

impl AgentState {
    /// Gives the gate what the burst just decoded
    pub(super) fn pass_gate(&mut self) {
        for (unit, areas) in self.units.iter().zip(&self.motor_slots) {
            match unit {
                UnitState::Servo { states, .. } => {
                    let Some(first) = areas.first() else { continue };
                    for (channel, state) in states.iter().enumerate() {
                        if state.absolute_fired() {
                            self.link.gate.add(first + channel, Command::Absolute(state.target()));
                        } else if state.incremental_fired() {
                            self.link.gate.add(first + channel, Command::Step(state.step()));
                        }
                    }
                }
                UnitState::Sensor { .. }
                | UnitState::Percentages { .. }
                | UnitState::Grids { .. }
                | UnitState::Gaze { .. }
                | UnitState::Sliders { .. } => {}
            }
        }
    }
}

/// One slot per servo, and where each servo unit's slots begin
pub(super) fn gate_slots(units: &[UnitState]) -> (Vec<Slot>, Vec<Vec<usize>>) {
    let mut slots = Vec::new();
    let mut starts = Vec::new();
    for unit in units {
        let mut add = |count: usize| {
            let start = slots.len();
            slots.extend((0..count).map(|_| Slot::new()));
            start
        };
        starts.push(match unit {
            UnitState::Servo { states, .. } => vec![add(states.len())],
            UnitState::Sensor { .. }
            | UnitState::Percentages { .. }
            | UnitState::Grids { .. }
            | UnitState::Gaze { .. }
            | UnitState::Sliders { .. } => Vec::new(),
        });
    }
    (slots, starts)
}

#[cfg(test)]
mod tests {
    use super::super::{AgentEvent, FeagiAgentError, LostReason};
    use super::*;
    use crate::connection::Registered;
    use crate::frames::{place_of, BrainHeader, BrainState, FrameWriter, SensorNote};
    use crate::keys::sensor_key;
    use crate::registration::{AcceptedRegistration, FeagiAgentIdentifier, RegisteredArea};
    use crate::safe_stop::SafeStop;
    use core::net::{Ipv4Addr, SocketAddr};
    use core::time::Duration;
    use feagi_interop::node::feagi_node_id::FeagiNodeID;
    use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Unit};

    const SIZE: [u32; 3] = [3, 1, 10];

    fn request() -> CorticalUnitSpawnRequest {
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::ImageEnhancements))
    }

    fn agent_of(request: CorticalUnitSpawnRequest) -> Result<FeagiAgent, FeagiAgentError> {
        let mut network = ZenohConfigurationBuilder::new();
        // Never opened. Port 0 leaves the choice to the system
        network.set_ws_server_bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        FeagiAgent::new(
            network.build().unwrap(),
            None::<FeagiAgentIdentifier>,
            &[request],
            SafeStop::LeftToController,
        )
    }

    fn register(agent: &mut FeagiAgent) {
        let node = FeagiNodeID::new_random();
        let registration = AcceptedRegistration {
            skipped_kinds: 0,
            session: core::num::NonZeroU32::MIN,
            time_ms: 0,
            areas: [RegisteredArea {
                unit: 0,
                area: 0,
                size: SIZE,
            }]
            .into_iter()
            .collect(),
            stimulated_areas: Default::default(),
            has_death_signal: false,
            created: Default::default(),
        };
        let registered = Registered {
            sensor_key: sensor_key(node, node),
            registration,
        };
        agent.state.registered(registered, Instant::now());
    }

    /// `fired`: age and column, each at the highest value
    fn frame(agent: &mut FeagiAgent, state: BrainState, burst: u32, fired: &[(u8, u32)]) -> Option<AgentEvent> {
        let header = BrainHeader {
            state,
            session: 1,
            burst,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let mut buffer = [0; 256];
        let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("room");
        for (age, x) in fired {
            writer.start_repeated_area(0, *age).expect("room");
            writer.write_voxel(place_of([*x, 0, 0], SIZE).expect("in the area"), 1.0).expect("room");
        }
        let length = writer.finish().len();
        agent.state.on_frame(&buffer[..length], Instant::now())
    }

    /// Difference, brightness and contrast: their values and which were commanded
    fn take(agent: &mut FeagiAgent) -> ([f32; 3], [bool; 3]) {
        let sliders = agent.take_sliders(0).expect("sliders");
        (
            [sliders.difference(), sliders.brightness(), sliders.contrast()],
            [sliders.difference_fired(), sliders.brightness_fired(), sliders.contrast_fired()],
        )
    }

    #[test]
    fn commands_add_up_until_taken_and_are_given_once() {
        let mut agent = agent_of(request()).unwrap();
        assert_eq!(agent.take_sliders(0), None, "no brain yet");
        register(&mut agent);
        frame(&mut agent, BrainState::Running, 100, &[]);
        // Two bursts in one frame, then a second frame before the take
        frame(&mut agent, BrainState::Running, 103, &[(0, 0), (2, 1)]);
        frame(&mut agent, BrainState::Running, 104, &[(0, 2)]);
        assert_eq!(take(&mut agent), ([1.0; 3], [true; 3]));
        // A double frame, and a silent burst
        assert!(frame(&mut agent, BrainState::Running, 104, &[(0, 2)]).is_none());
        assert_eq!(take(&mut agent), ([1.0; 3], [false; 3]));
        frame(&mut agent, BrainState::Running, 105, &[]);
        assert_eq!(take(&mut agent), ([1.0; 3], [false; 3]));
        assert_eq!(agent.motor_values(0, 0), None);
        assert_eq!(agent.changed_channels(0), None);
    }

    #[test]
    fn values_hold_through_a_pause_and_a_loss_drops_the_commands() {
        let mut agent = agent_of(request()).unwrap();
        register(&mut agent);
        frame(&mut agent, BrainState::Running, 100, &[(0, 0)]);
        assert!(matches!(frame(&mut agent, BrainState::Paused, 100, &[]), Some(AgentEvent::Paused)));
        assert_eq!(take(&mut agent), ([1.0, 0.5, 0.5], [true, false, false]));
        // What fired before the pause ended isn't taken
        frame(&mut agent, BrainState::Running, 110, &[(3, 1)]);
        assert_eq!(take(&mut agent), ([1.0, 0.5, 0.5], [false; 3]));

        frame(&mut agent, BrainState::Running, 111, &[(0, 1)]);
        let lost = agent.state.on_time(Instant::now() + Duration::from_secs(1)).expect("silent");
        assert!(matches!(lost, AgentEvent::Lost(LostReason::Silence)));
        agent.keep(lost);
        assert_eq!(agent.take_sliders(0), None);
        // The same registration goes on
        frame(&mut agent, BrainState::Running, 112, &[]);
        assert_eq!(take(&mut agent), ([1.0, 1.0, 0.5], [false; 3]));
    }

    #[test]
    fn a_new_registration_starts_at_the_given_values() {
        let mut agent = agent_of(request()).unwrap();
        let start = SlidersState::try_new(0.1, 0.2, 0.3, 0.4).unwrap();
        assert!(agent.set_sliders_start(0, start));
        assert!(!agent.set_sliders_start(1, start));
        for _ in 0..2 {
            register(&mut agent);
            assert_eq!(agent.take_sliders(0), Some(start));
            frame(&mut agent, BrainState::Running, 100, &[(0, 1)]);
            assert_eq!(take(&mut agent), ([0.1, 1.0, 0.4], [false, true, false]));
            frame(&mut agent, BrainState::Running, 101, &[(0, 2)]);
        }
    }

    #[test]
    fn a_second_channel_is_refused() {
        let two = request().with_channels(2.try_into().unwrap());
        assert_eq!(agent_of(two).err(), Some(FeagiAgentError::NotSupportedYet { unit: 0 }));
    }

    //region Gaze

    /// Both areas of a gaze of two channels
    struct Gaze {
        agent: FeagiAgent,
        centre: [u32; 3],
        burst: u32,
    }

    const SIZE_AREA: [u32; 3] = [2, 1, 10];
    const PLANE: [u32; 3] = [16, 8, 1];
    const COLUMNS: [u32; 3] = [4, 1, 10];
    const NOTHING: [bool; 3] = [false; 3];

    impl Gaze {
        fn new(centre: [u32; 3]) -> Self {
            let [width, height, depth] = centre;
            let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
                .with_channels(2.try_into().unwrap())
                .with_channel_size(0, [width / 2, height, depth])
                .unwrap();
            let mut gaze = Self {
                agent: agent_of(request).unwrap(),
                centre,
                burst: 100,
            };
            gaze.register();
            gaze
        }

        fn register(&mut self) {
            let node = FeagiNodeID::new_random();
            let registration = AcceptedRegistration {
                skipped_kinds: 0,
                session: core::num::NonZeroU32::MIN,
                time_ms: 0,
                areas: [(0, self.centre), (1, SIZE_AREA)]
                    .map(|(area, size)| RegisteredArea { unit: 0, area, size })
                    .into_iter()
                    .collect(),
                stimulated_areas: Default::default(),
                has_death_signal: false,
                created: Default::default(),
            };
            let registered = Registered {
                sensor_key: sensor_key(node, node),
                registration,
            };
            self.agent.state.registered(registered, Instant::now());
        }

        /// The next burst, with the newest first: age, area and place of each voxel, those of an area together
        fn frame(&mut self, state: BrainState, fired: &[(u8, u16, [u32; 3])]) -> Option<AgentEvent> {
            self.burst += 10;
            let header = BrainHeader {
                state,
                session: 1,
                burst: self.burst,
                sensor_note: SensorNote::Used(1),
                refused: None,
                microseconds_between_bursts: 10_000,
                has_motor_values: true,
                time_ms: 0,
            };
            let mut buffer = [0; 256];
            let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("room");
            let mut open = None;
            for (age, area, place) in fired {
                let size = if *area == 0 { self.centre } else { SIZE_AREA };
                if open.replace((*age, *area)) != Some((*age, *area)) {
                    writer.start_repeated_area(*area, *age).expect("room");
                }
                writer.write_voxel(place_of(*place, size).expect("in the area"), 1.0).expect("room");
            }
            let length = writer.finish().len();
            let now = Instant::now();
            self.agent.state.motion.sent(1, self.agent.state.time(now));
            let event = self.agent.state.on_frame(&buffer[..length], now);
            if let Some(event @ AgentEvent::Lost(_)) = event {
                self.agent.keep(event);
                return None;
            }
            event
        }

        fn allow(&mut self) {
            self.frame(BrainState::Running, &[]);
            assert!(self.agent.allow_motion());
        }

        /// x, y and size of a channel, and which were commanded
        fn take(&mut self, channel: u16) -> ([f32; 3], [bool; 3]) {
            let (state, fired) = self.agent.take_gaze(0, channel).expect("a gaze");
            ([state.x(), state.y(), state.size()], fired)
        }
    }

    #[test]
    fn an_incremental_gaze_is_refused_and_an_absolute_one_taken() {
        let gaze = |frames| CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze)).with_frames(frames);
        assert_eq!(
            agent_of(gaze(Frames::Incremental)).err(),
            Some(FeagiAgentError::NotSupportedYet { unit: 0 })
        );
        assert!(agent_of(gaze(Frames::Absolute)).is_ok());
    }

    #[test]
    fn a_plane_centre_is_averaged_for_every_channel_and_the_size_is_of_one() {
        let mut gaze = Gaze::new(PLANE);
        gaze.allow();
        gaze.frame(BrainState::Running, &[(0, 0, [15, 7, 0]), (0, 1, [1, 0, 0])]);
        assert_eq!(gaze.take(0), ([1.0, 1.0, 0.5], [true, true, false]));
        assert_eq!(gaze.take(1), ([1.0, 1.0, 1.0], [true, true, true]));
        assert_eq!(gaze.take(1), ([1.0, 1.0, 1.0], NOTHING), "given once");
        // A silent burst, and a double frame
        gaze.frame(BrainState::Running, &[]);
        assert_eq!(gaze.take(0).1, NOTHING);
        gaze.burst -= 10;
        assert!(gaze.frame(BrainState::Running, &[(0, 0, [0, 0, 0])]).is_none());
        assert_eq!(gaze.take(0), ([1.0, 1.0, 0.5], NOTHING));
        assert_eq!(gaze.agent.take_gaze(0, 2), None);
        assert_eq!(gaze.agent.take_gaze(1, 0), None);
        assert_eq!(gaze.agent.take_sliders(0), None);
    }

    #[test]
    fn two_deep_columns_command_each_number_of_each_channel_on_its_own() {
        let mut gaze = Gaze::new(COLUMNS);
        gaze.allow();
        // x of the first channel, then before the take y of the second
        gaze.frame(BrainState::Running, &[(0, 0, [0, 0, 0])]);
        gaze.frame(BrainState::Running, &[(0, 0, [3, 0, 9])]);
        assert_eq!(gaze.take(0), ([1.0, 0.5, 0.5], [true, false, false]));
        assert_eq!(gaze.take(1), ([0.5, 0.0, 0.5], [false, true, false]));
        gaze.frame(BrainState::Running, &[(0, 1, [0, 0, 9])]);
        assert_eq!(gaze.take(0), ([1.0, 0.5, 0.0], [false, false, true]));
        assert_eq!(gaze.take(1).1, NOTHING);
    }

    #[test]
    fn nothing_is_given_without_the_permission_and_nothing_from_before_after_it() {
        for centre in [PLANE, COLUMNS] {
            let mut gaze = Gaze::new(centre);
            let command = [(0, 0, [0, 0, 0]), (0, 0, [1, 0, 0]), (0, 1, [0, 0, 0])];
            let denied = |gaze: &mut Gaze| assert_eq!(gaze.agent.take_gaze(0, 0), None);
            let fresh = ([0.5; 3], NOTHING);

            gaze.frame(BrainState::Running, &command);
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), fresh, "denied commands");

            // A pause with a command not yet taken
            gaze.frame(BrainState::Running, &command);
            gaze.frame(BrainState::Paused, &[]);
            denied(&mut gaze);
            gaze.frame(BrainState::Running, &command);
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), fresh, "after a pause");

            // A permission that runs out
            gaze.frame(BrainState::Running, &command);
            while gaze.agent.may_move() {
                std::thread::yield_now();
            }
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), fresh, "after the permission ran out");

            // The first frame after allowing gives its own burst only. Later ones give what was missed
            gaze.frame(BrainState::Running, &[(2, 1, [0, 0, 0])]);
            assert_eq!(gaze.take(0).1, NOTHING, "from before allowing");
            gaze.frame(BrainState::Running, &[(2, 1, [0, 0, 0])]);
            assert_eq!(gaze.take(0).1, [false, false, true], "missed while allowed");
            gaze.frame(BrainState::Paused, &[]);
            gaze.allow();
            gaze.frame(BrainState::Running, &command);
            assert_eq!(gaze.take(0).1, [true; 3], "fresh after a resume");

            gaze.frame(BrainState::Running, &command);
            gaze.register();
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), fresh, "after a new registration");
        }
    }

    //endregion
}
