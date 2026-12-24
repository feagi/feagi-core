//! The motor side of [`FeagiAgent`]: decoding what fired and reading the values

use super::state::AgentLoop;
use super::{FeagiAgent, UnitState, ValueShape};
use crate::frames::FrameAreas;
use crate::motor_gate::{Command, MotorGateError, Slot, SlotKind};
use feagi_io_units::{CorticalUnitSpawnRequest, Frames, GridLayout, PercentageLayout, ServoState, Voxel};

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
        }
    }

    /// Takes over what fired in a burst. An area that isn't in the frame was silent
    pub(super) fn read_burst(&mut self, frame: FrameAreas<'_>) {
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
            } => {
                read_voxels(areas);
                changed.fill(false);
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), scratch, &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
                }
            }
            Self::Grids { areas, motors, changed } => {
                read_voxels(areas);
                changed.fill(false);
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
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
                changed.fill(false);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), voxels(2), scratch, states, changed)
                    .expect("the buffers were made for this layout");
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
            UnitState::Sensor { .. } => None,
        }
    }

    /// How many areas a unit has
    pub fn area_count(&self, unit: usize) -> Option<usize> {
        Some(match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => areas.len(),
            UnitState::Percentages { areas, .. } | UnitState::Grids { areas, .. } | UnitState::Servo { areas, .. } => areas.len(),
        })
    }

    /// The values of all channels of an area, if the unit is a motor other than a servo and doesn't move in steps.
    /// While the link is down they stay those of the last burst, until a new connection
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.state.units.get(unit)? {
            // Steps only pass the speed limit: see `read_step`
            UnitState::Percentages { motors, .. } if self.state.motor_slots.get(unit)?.is_empty() => Some(&motors.get(area)?.values),
            UnitState::Grids { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    // The calls below are temporary, as is `crate::motor_gate`: pipeline stages will replace them

    /// The servo's position to move to, at most as fast as the speed limit. None until its position is given. While
    /// it is held as stuck, the position its joint was found at. A servo moves slower when it is read fewer than 20 times
    /// a second. None as well while the link is down: the position has to be given again
    pub fn read_servo(&mut self, unit: usize, channel: u16) -> Option<f32> {
        let slot = self.servo_slot(unit, channel)?;
        self.state.gate.read(slot, self.state.started.elapsed())
    }

    /// One value of a motor that moves in steps: the sum since the last read, as far as the speed limit allows.
    /// `value` counts through the channels of the area. 0 while the link is down
    pub fn read_step(&mut self, unit: usize, area: usize, value: usize) -> Option<f32> {
        let UnitState::Percentages { motors, .. } = self.state.units.get(unit)? else {
            return None;
        };
        if value >= motors.get(area)?.values.len() {
            return None;
        }
        let slot = self.state.motor_slots.get(unit)?.get(area)? + value;
        self.state.gate.read(slot, self.state.started.elapsed())
    }

    /// The speed of a servo channel as the brain last set it. None while the servo is held, as it is while the link
    /// is down
    pub fn servo_speed(&self, unit: usize, channel: u16) -> Option<f32> {
        if self.state.gate.is_held(self.servo_slot(unit, channel)?) {
            return None;
        }
        match self.state.units.get(unit)? {
            UnitState::Servo { states, .. } => Some(states.get(usize::from(channel))?.speed()),
            _ => None,
        }
    }

    /// Where the servo is, at any time: see [`crate::motor_gate::MotorGate::report_position`]
    pub fn report_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.gate.report_position(slot, position, self.state.started.elapsed())
    }

    /// See [`crate::motor_gate::MotorGate::set_start_position`]: a wrong position makes the servo jump
    pub fn set_start_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.gate.set_start_position(slot, position)
    }

    /// The servo's top speed as a fraction of its range per second, which sets how far one read may move it
    pub fn set_top_speed(&mut self, unit: usize, channel: u16, per_second: f32) -> Result<f32, MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.gate.set_top_speed(slot, per_second)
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
        match self.state.units.get(unit)? {
            UnitState::Percentages { changed, .. } | UnitState::Grids { changed, .. } | UnitState::Servo { changed, .. } => Some(changed),
            UnitState::Sensor { .. } => None,
        }
    }

    //endregion
}

impl AgentLoop {
    /// Gives the gate what the burst just decoded
    pub(super) fn pass_gate(&mut self) {
        for (unit, areas) in self.units.iter().zip(&self.motor_slots) {
            match unit {
                UnitState::Servo { states, .. } => {
                    let Some(first) = areas.first() else { continue };
                    for (channel, state) in states.iter().enumerate() {
                        if state.absolute_fired() {
                            self.gate.add(first + channel, Command::Absolute(state.target()));
                        } else if state.incremental_fired() {
                            self.gate.add(first + channel, Command::Step(state.step()));
                        }
                    }
                }
                // Only motors that move in steps have slots here
                UnitState::Percentages { motors, changed, .. } => {
                    for (motor, first) in motors.iter().zip(areas) {
                        let per_channel = motor.values.len() / changed.len().max(1);
                        for (value, number) in motor.values.iter().enumerate() {
                            // A silent channel is no step, or the last one would be taken again
                            if changed[value / per_channel.max(1)] {
                                self.gate.add(first + value, Command::Step(*number));
                            }
                        }
                    }
                }
                UnitState::Sensor { .. } | UnitState::Grids { .. } => {}
            }
        }
    }
}

/// One slot per servo and per motor value that moves in steps, and where each unit's areas begin
pub(super) fn gate_slots(units: &[UnitState], requests: &[CorticalUnitSpawnRequest]) -> (Vec<Slot>, Vec<Vec<usize>>) {
    let mut slots = Vec::new();
    let mut starts = Vec::new();
    for (unit, request) in units.iter().zip(requests) {
        let mut add = |count: usize, kind: SlotKind| {
            let start = slots.len();
            slots.extend((0..count).map(|_| Slot::new(kind)));
            start
        };
        starts.push(match unit {
            UnitState::Servo { states, .. } => vec![add(states.len(), SlotKind::Servo)],
            UnitState::Percentages { motors, .. } if request.frames() == Frames::Incremental => motors
                .iter()
                .map(|motor| {
                    let signed = motor.layout.signed();
                    add(motor.values.len(), SlotKind::Step { signed })
                })
                .collect(),
            UnitState::Sensor { .. } | UnitState::Percentages { .. } | UnitState::Grids { .. } => Vec::new(),
        });
    }
    (slots, starts)
}
