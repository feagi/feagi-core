//! The motor side of [`FeagiAgent`]: decoding what fired and reading the values

use super::state::AgentState;
use super::{FeagiAgent, UnitState, ValueShape};
use crate::frames::FrameAreas;
use crate::motor_gate::{Command, MotorGateError, Slot};
use feagi_io_units::coders::servo::DEFAULT_STEP;
use feagi_io_units::{GridLayout, Joint, PercentageLayout, PointerState, ServoState, SlidersState, SpectrumColumn, Voxel};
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

impl AgentState {
    pub(super) fn servo_speed(&self, unit: usize, channel: u16) -> Option<f32> {
        let UnitState::Servo { states, .. } = self.units.get(unit)? else { return None };
        // The coder gives full speed while the area never fired, which the brain didn't ask for
        states.get(usize::from(channel)).filter(|state| state.speed_was_set()).map(ServoState::speed)
    }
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
            Self::Pictures { bytes, changed, .. } => {
                bytes.fill(0);
                changed.fill(false);
            }
            Self::Spectra { columns, changed, .. } => {
                columns.fill(SpectrumColumn::default());
                changed.fill(false);
            }
            Self::Poses {
                joints, commanded, changed, ..
            } => {
                joints.fill(None);
                commanded.fill(false);
                changed.fill(false);
            }
            Self::Switches { on, commanded, changed, .. } => {
                on.fill(false);
                commanded.fill(false);
                changed.fill(false);
            }
            Self::Servo {
                states, fired, changed, ..
            } => {
                states.fill(ServoState::new());
                fired.fill(false);
                changed.fill(false);
            }
            Self::Pointer {
                states, fired, changed, ..
            } => {
                states.fill(PointerState::default());
                fired.fill(false);
                changed.fill(false);
            }
            Self::Sliders { start, state, .. } => *state = *start,
        }
    }

    /// A sound must not go on while nothing new comes. A picture stays
    pub(super) fn silence(&mut self) {
        if let Self::Spectra { columns, changed, .. } = self {
            columns.fill(SpectrumColumn::default());
            changed.fill(true);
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
            Self::Pictures {
                areas,
                layout,
                bytes,
                changed,
            } => {
                read_voxels(areas);
                // A picture is only cleared before its new pixels while its flag is not set
                let before = (!is_first).then(|| changed.clone());
                changed.fill(false);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, bytes, changed).expect("the buffers were made for this layout");
                for (flag, was) in changed.iter_mut().zip(before.into_iter().flatten()) {
                    *flag |= was;
                }
            }
            // Each burst takes the place of the one before, a silent one too
            Self::Spectra {
                areas,
                layout,
                columns,
                changed,
            } => {
                read_voxels(areas);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, columns, changed).expect("the buffers were made for this layout");
            }
            Self::Poses {
                areas,
                layout,
                joints,
                scratch,
                commanded,
                changed,
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, scratch, joints, changed).expect("the buffers were made for this layout");
                let per_channel = joints.chunks(layout.scratch_joints());
                for ((flag, was), of_channel) in changed.iter_mut().zip(commanded).zip(per_channel) {
                    *was |= of_channel.iter().any(Option::is_some);
                    *flag &= *was;
                }
            }
            // A level: each burst takes the place of the one before, and silence is off
            Self::Switches {
                areas,
                layout,
                on,
                commanded,
                changed,
            } => {
                read_voxels(areas);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, on, changed).expect("the buffers were made for this layout");
                for ((flag, was), is_on) in changed.iter_mut().zip(commanded).zip(on.iter()) {
                    *was |= *is_on;
                    *flag &= *was;
                }
            }
            Self::Servo {
                areas,
                layout,
                states,
                fired,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                fired.fill(false);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), voxels(2), scratch, states, fired)
                    .expect("the buffers were made for this layout");
                for ((flag, now), state) in changed.iter_mut().zip(fired).zip(states.iter()) {
                    // Pushes that cancel out ask for nothing
                    let cancelled = state.incremental_fired() && state.step() == 0.0;
                    *flag |= *now && !(cancelled && !state.absolute_fired() && !state.speed_fired());
                }
            }
            Self::Pointer {
                areas,
                layout,
                states,
                fired,
                changed,
                scratch,
                in_steps,
                ..
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                fired.fill(false);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels, scratch, states, fired)
                    .expect("the buffers were made for this layout");
                for ((flag, now), state) in changed.iter_mut().zip(fired).zip(states.iter()) {
                    // Pushes that cancel out on every axis ask for nothing
                    *now &= !*in_steps || state.values() != [0.0; 3];
                    *flag |= *now;
                }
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
            UnitState::Pictures { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::of_picture(layout)),
            UnitState::Spectra { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::of_spectrum(layout)),
            UnitState::Poses { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Pose {
                channels: layout.channels().get(),
                width: layout.width(),
                height: layout.height(),
                joints: layout.joints(),
            }),
            UnitState::Switches { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::OnOff {
                channels: layout.channels().get(),
            }),
            UnitState::Servo { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Servo {
                channels: layout.channels().get(),
            }),
            UnitState::Pointer { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Pointer {
                channels: layout.channels().get(),
            }),
            UnitState::Sensor { .. } | UnitState::Sliders { .. } => None,
        }
    }

    /// How many areas a unit has
    pub fn area_count(&self, unit: usize) -> Option<usize> {
        Some(match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => areas.len(),
            UnitState::Percentages { areas, .. }
            | UnitState::Grids { areas, .. }
            | UnitState::Pictures { areas, .. }
            | UnitState::Switches { areas, .. }
            | UnitState::Poses { areas, .. }
            | UnitState::Spectra { areas, .. }
            | UnitState::Servo { areas, .. }
            | UnitState::Pointer { areas, .. }
            | UnitState::Sliders { areas, .. } => areas.len(),
        })
    }

    /// A unit that may give something: not one that can move something while the brain may not move the body
    fn open_unit(&self, unit: usize) -> Option<&UnitState> {
        let found = self.state.units.get(unit)?;
        (!found.is_movable() || self.may_move()).then_some(found)
    }

    /// The values of all channels of an area, if the unit is a motor other than a servo or pointer and doesn't move in steps.
    /// An agent can't read a motor that moves in steps yet.
    /// While the link is down they stay those of the last burst, until a new connection
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.open_unit(unit)? {
            UnitState::Percentages { motors, in_steps: false, .. } => Some(&motors.get(area)?.values),
            UnitState::Grids { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    /// The pictures of all channels of a picture motor: one byte per colour, rows from the top, then columns, then
    /// colours, one channel after the other. A channel keeps its picture until the brain gives it a new one
    pub fn motor_picture(&self, unit: usize, area: usize) -> Option<&[u8]> {
        match self.open_unit(unit)? {
            UnitState::Pictures { areas, bytes, .. } if area < areas.len() => Some(bytes),
            _ => None,
        }
    }

    /// The sound spectra of all channels of an audio motor, one channel after the other. They are those of the last
    /// burst, so a silent one gives silence, as does a pause or a lost link
    pub fn motor_spectrum(&self, unit: usize, area: usize) -> Option<&[SpectrumColumn]> {
        match self.open_unit(unit)? {
            UnitState::Spectra { areas, columns, .. } if area < areas.len() => Some(columns),
            _ => None,
        }
    }

    /// The joints of a channel of a pose motor. A joint that is None must not be moved, and neither may any joint while
    /// the whole answer is None: until the brain gives the channel a joint, during a pause, after a lost link and without
    /// permission. No speed limit holds the joints back
    pub fn read_pose(&self, unit: usize, channel: u16) -> Option<&[Option<Joint>]> {
        match self.open_unit(unit)? {
            UnitState::Poses {
                layout, joints, commanded, ..
            } if *commanded.get(usize::from(channel))? => joints.chunks(layout.scratch_joints()).nth(usize::from(channel)),
            _ => None,
        }
    }

    /// If a channel of an on/off output is on, as of the last burst. None (until the brain first turns it on, during a
    /// pause, after a lost link and without permission) means the program must put its output into its safe state, not
    /// leave it as it is
    pub fn read_on(&self, unit: usize, channel: u16) -> Option<bool> {
        match self.open_unit(unit)? {
            UnitState::Switches { on, commanded, .. } if *commanded.get(usize::from(channel))? => on.get(usize::from(channel)).copied(),
            _ => None,
        }
    }

    // The calls below are temporary, as is `crate::motor_gate`: pipeline stages will replace them

    /// The servo's position to move to, at most as fast as the speed limit. None until its position is given and the brain
    /// then commands it, and again after a pause or a lost permission. A lost link clears the position too. While it is held
    /// as stuck, the position its joint was found at. A servo moves slower when it is read fewer than 20 times a second.
    /// A full push moves the described step size (0.002 of the range without one), and the speed limit cuts larger steps
    pub fn read_servo(&mut self, unit: usize, channel: u16) -> Option<f32> {
        self.open_unit(unit)?;
        let slot = self.servo_slot(unit, channel)?;
        self.state.link.gate.read(slot, self.state.time(Instant::now()))
    }

    /// The speed the brain's speed area asks of the servo, 0 to 1, where 0 is to stand still. None until that area fires,
    /// and again after a pause or a lost permission or link. The program applies it: [`Self::read_servo`] doesn't
    pub fn read_servo_speed(&self, unit: usize, channel: u16) -> Option<f32> {
        self.open_unit(unit)?;
        self.state.servo_speed(unit, channel)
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

    /// Where axis 0, 1 or 2 of a pointer is to move to: 0 to 1, or -1 to 1 for angles. As [`Self::read_servo`], but None
    /// until the brain commands an axis whose position is known, also after a pause or a lost permission or link.
    /// A full push moves an axis 0.002 of its range, and the speed limit cuts larger steps
    pub fn read_pointer(&mut self, unit: usize, channel: u16, axis: u8) -> Option<f32> {
        self.state.read_pointer(unit, channel, axis, Instant::now())
    }

    /// Where the axis of a pointer is, at any time, in the range of [`Self::read_pointer`]
    pub fn report_pointer_position(&mut self, unit: usize, channel: u16, axis: u8, position: f32) -> Result<(), MotorGateError> {
        self.state.report_pointer_position(unit, channel, axis, position, Instant::now())
    }

    /// As [`Self::set_start_position`]. The axis still gives nothing until the brain commands it
    pub fn set_pointer_start_position(&mut self, unit: usize, channel: u16, axis: u8, position: f32) -> Result<(), MotorGateError> {
        let (slot, lowest) = self.state.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
        let refused = |_| MotorGateError::NotAPointerPosition { lowest };
        self.state.link.gate.set_start_position(slot, to_gate(position, lowest)).map_err(refused)
    }

    /// As [`Self::set_top_speed`], for an axis of a pointer
    pub fn set_pointer_top_speed(
        &mut self,
        unit: usize,
        channel: u16,
        axis: u8,
        per_second: impl Into<Option<f32>>,
    ) -> Result<f32, MotorGateError> {
        let (slot, _) = self.state.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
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
            UnitState::Percentages { changed, .. }
            | UnitState::Grids { changed, .. }
            | UnitState::Pictures { changed, .. }
            | UnitState::Switches { changed, .. }
            | UnitState::Poses { changed, .. }
            | UnitState::Spectra { changed, .. }
            | UnitState::Servo { changed, .. }
            | UnitState::Pointer { changed, .. } => Some(changed),
            UnitState::Sensor { .. } | UnitState::Sliders { .. } => None,
        }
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

/// The gate counts every range from 0 to 1
fn to_gate(value: f32, lowest: i8) -> f32 {
    (value - f32::from(lowest)) / (1.0 - f32::from(lowest))
}

impl AgentState {
    /// The slot of an axis of a pointer, and the low end of its range
    pub(super) fn pointer_slot(&self, unit: usize, channel: u16, axis: u8) -> Option<(usize, i8)> {
        match self.units.get(unit)? {
            UnitState::Pointer { states, lowest, .. } if usize::from(channel) < states.len() && axis < 3 => {
                let first = self.motor_slots.get(unit)?.first()?;
                Some((first + usize::from(channel) * 3 + usize::from(axis), *lowest))
            }
            _ => None,
        }
    }

    pub(super) fn report_pointer_position(
        &mut self,
        unit: usize,
        channel: u16,
        axis: u8,
        position: f32,
        now: Instant,
    ) -> Result<(), MotorGateError> {
        let (slot, lowest) = self.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
        let refused = |_| MotorGateError::NotAPointerPosition { lowest };
        self.link.gate.report_position(slot, to_gate(position, lowest), self.time(now)).map_err(refused)
    }

    pub(super) fn read_pointer(&mut self, unit: usize, channel: u16, axis: u8, now: Instant) -> Option<f32> {
        if !self.may_move(now) {
            return None;
        }
        let (slot, lowest) = self.pointer_slot(unit, channel, axis)?;
        let value = self.link.gate.read(slot, self.time(now))?;
        Some(f32::from(lowest) + value * (1.0 - f32::from(lowest)))
    }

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
                UnitState::Pointer {
                    states,
                    fired,
                    lowest,
                    in_steps,
                    ..
                } => {
                    let Some(first) = areas.first() else { continue };
                    let fired = states.iter().zip(fired).enumerate().filter(|(_, (_, fired))| **fired);
                    for (channel, (state, _)) in fired {
                        for (axis, value) in state.values().into_iter().enumerate() {
                            let command = if *in_steps {
                                Command::Step(value * DEFAULT_STEP)
                            } else {
                                Command::Absolute(to_gate(value, *lowest))
                            };
                            self.link.gate.add(first + channel * 3 + axis, command);
                        }
                    }
                }
                UnitState::Sensor { .. } | UnitState::Percentages { .. } | UnitState::Grids { .. } | UnitState::Pictures { .. }
            | UnitState::Switches { .. }
            | UnitState::Poses { .. }
                | UnitState::Spectra { .. }
                | UnitState::Sliders { .. } => {}
            }
        }
    }
}

/// One slot per servo and per axis of a pointer, and where each unit's slots begin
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
            UnitState::Pointer { states, .. } => vec![add(states.len() * 3)],
            UnitState::Sensor { .. }
            | UnitState::Percentages { .. }
            | UnitState::Grids { .. }
            | UnitState::Pictures { .. }
            | UnitState::Switches { .. }
            | UnitState::Poses { .. }
            | UnitState::Spectra { .. }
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
    use crate::keys::{brain_frame_keys, sensor_key};
    use crate::registration::{AcceptedRegistration, FeagiAgentIdentifier, RegisteredArea};
    use crate::safe_stop::SafeStop;
    use core::net::{Ipv4Addr, SocketAddr};
    use core::time::Duration;
    use feagi_interop::node::feagi_node_id::FeagiNodeID;
    use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use feagi_io_units::{CorticalUnitSpawnRequest, MotorUnit, Unit};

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
            brain_keys: brain_frame_keys(node, node),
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
        let came = Instant::now();
        agent.state.on_frame(&buffer[..length], came, came)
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
}
