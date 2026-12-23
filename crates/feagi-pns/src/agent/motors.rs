//! The motor side of [`FeagiAgent`]: decoding what fired and reading the values

use super::{FeagiAgent, UnitState, ValueShape};
use crate::frames::FrameAreas;
use feagi_io_units::{GridLayout, PercentageLayout, ServoState, Voxel};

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
        match self.units.get(unit)? {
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
        Some(match self.units.get(unit)? {
            UnitState::Sensor { areas, .. } => areas.len(),
            UnitState::Percentages { areas, .. } | UnitState::Grids { areas, .. } | UnitState::Servo { areas, .. } => areas.len(),
        })
    }

    /// The values of all channels of an area, if the unit is a motor other than a servo.
    /// While the link is down they stay those of the last burst, until a new connection
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.units.get(unit)? {
            UnitState::Percentages { motors, .. } => Some(&motors.get(area)?.values),
            UnitState::Grids { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    /// One per channel, if the unit is a servo. While the link is down they stay as the last burst left them, until a new
    /// connection
    pub fn servo_states(&self, unit: usize) -> Option<&[ServoState]> {
        match self.units.get(unit)? {
            UnitState::Servo { states, .. } => Some(states),
            _ => None,
        }
    }

    /// Which channels of a motor got something in the last burst. While the link is down it stays that of the last
    /// burst, until a new connection
    pub fn changed_channels(&self, unit: usize) -> Option<&[bool]> {
        match self.units.get(unit)? {
            UnitState::Percentages { changed, .. } | UnitState::Grids { changed, .. } | UnitState::Servo { changed, .. } => Some(changed),
            UnitState::Sensor { .. } => None,
        }
    }

    //endregion
}
