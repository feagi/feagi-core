//! The sensor side of [`FeagiAgent`]: keeping new values and sending them

use super::state::Confirmation;
use super::{BurstReport, FeagiAgent, FeagiAgentError, NotConfirmed, UnitState};
use crate::frames::{place_of, FrameWriter, SensorHeader};
use core::future::Future;
use core::ops::ControlFlow;
use core::time::Duration;
use feagi_io_units::{CoderError, Colours, GridLayout, PercentageLayout, PictureLayout, SinkFull, ValueCount, Voxel};
use std::time::Instant;

/// The values of one area
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueShape {
    Numbers {
        channels: u16,
        values: ValueCount,
        signed: bool,
    },
    Servo {
        channels: u16,
    },
    /// A grid per channel of width, height and depth, its values X slowest, then Y, then Z
    Grid {
        channels: u16,
        size: [u32; 3],
    },
    /// A picture per channel, given as bytes: rows from the top, then columns, then colours
    Picture {
        channels: u16,
        width: u32,
        height: u32,
        colours: Colours,
    },
}

impl ValueShape {
    pub(super) fn of_grid(layout: &GridLayout) -> Self {
        Self::Grid {
            channels: layout.channels().get(),
            size: [layout.width(), layout.height(), layout.depth()],
        }
    }

    fn of_picture(layout: &PictureLayout) -> Self {
        let shape = layout.shape();
        Self::Picture {
            channels: layout.channels().get(),
            width: shape.width(),
            height: shape.height(),
            colours: shape.colours(),
        }
    }

    pub(super) fn of(layout: &PercentageLayout) -> Self {
        Self::Numbers {
            channels: layout.channels().get(),
            values: layout.values(),
            signed: layout.signed(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum SensorLayout {
    Percentage(PercentageLayout),
    Grid(GridLayout),
    Picture(PictureLayout),
}

/// Takes what a coder writes into a buffer, which has no end
fn push(voxels: &mut Vec<Voxel>) -> impl FnMut(Voxel) -> Result<(), SinkFull> + '_ {
    |voxel| {
        voxels.push(voxel);
        Ok(())
    }
}

pub(super) struct SensorArea {
    pub(super) layout: SensorLayout,
    pub(super) size: [u32; 3],
    /// What each channel sent last. Sent again whenever another channel of the unit gets a new value, as brains
    /// only keep what came last
    pub(super) channels: Vec<Vec<Voxel>>,
    /// Where the next value of a channel is written. It and the channel's buffer change places, so that no value
    /// needs new memory
    pub(super) spare: Vec<Voxel>,
    pub(super) number: Option<u16>,
}

impl SensorArea {
    /// Replaces the voxels of a channel by those `encode` writes. After an error the channel keeps what it had
    fn keep(&mut self, channel: u16, encode: impl FnOnce(&mut Vec<Voxel>) -> Result<(), CoderError>) -> Result<(), FeagiAgentError> {
        let voxels = self.channels.get_mut(usize::from(channel)).ok_or(FeagiAgentError::NoSuchSensor)?;
        self.spare.clear();
        encode(&mut self.spare).map_err(FeagiAgentError::Value)?;
        core::mem::swap(voxels, &mut self.spare);
        Ok(())
    }
}

impl FeagiAgent {
    //region Sensors

    /// What an area of a sensor takes. Answers before any connection
    pub fn sensor_shape(&self, unit: usize, area: usize) -> Option<ValueShape> {
        match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => Some(match &areas.get(area)?.layout {
                SensorLayout::Percentage(layout) => ValueShape::of(layout),
                SensorLayout::Grid(layout) => ValueShape::of_grid(layout),
                SensorLayout::Picture(layout) => ValueShape::of_picture(layout),
            }),
            _ => None,
        }
    }

    /// Keeps the values of a channel for the next [`Self::send`]. `unit` is the place of the unit in the list the agent
    /// was made with
    pub fn set_sensor(&mut self, unit: usize, area: usize, channel: u16, values: &[f32]) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area| match area.layout {
            SensorLayout::Percentage(layout) => area.keep(channel, |voxels| layout.encode(channel, values, push(voxels))),
            SensorLayout::Grid(layout) => area.keep(channel, |voxels| layout.encode(channel, values, push(voxels))),
            SensorLayout::Picture(_) => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Like [`Self::set_sensor`], for a sensor of pictures. `picture` has one byte per width, height and colour of the
    /// channel: rows from the top, then columns, then colours
    pub fn set_sensor_picture(&mut self, unit: usize, area: usize, channel: u16, picture: &[u8]) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area| match area.layout {
            SensorLayout::Picture(layout) => area.keep(channel, |voxels| layout.encode(channel, picture, push(voxels))),
            SensorLayout::Percentage(_) | SensorLayout::Grid(_) => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Gives an area of a sensor a new value, and marks the unit for the next [`Self::send`] if it took it
    fn set_area(
        &mut self,
        unit: usize,
        area: usize,
        set: impl FnOnce(&mut SensorArea) -> Result<(), FeagiAgentError>,
    ) -> Result<(), FeagiAgentError> {
        let Some(UnitState::Sensor { areas, has_new, was_set }) = self.state.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchSensor);
        };
        set(areas.get_mut(area).ok_or(FeagiAgentError::NoSuchSensor)?)?;
        *has_new = true;
        *was_set = true;
        Ok(())
    }

    /// Sends the units that got a new value since the last time, with the last values of all their channels. Gives the
    /// number of the frame, or None without a connection, which drops the values
    pub fn send(&mut self) -> Option<u32> {
        let has_new = |unit: &UnitState| matches!(unit, UnitState::Sensor { has_new: true, .. });
        if !self.state.units.iter().any(has_new) {
            return None;
        }
        let (Some((session, sensor_key)), Some(node)) = (self.state.link.session().zip(self.state.sensor_key.as_ref()), &self.node) else {
            self.forget_new_values();
            return None;
        };

        // 0 means "no frame"
        let sequence = self.state.last_sequence.checked_add(1).unwrap_or(1);
        let header = SensorHeader {
            session,
            sequence,
        };
        let mut writer = FrameWriter::new_sensor(&mut self.state.frame_buffer, header).expect("the buffer fits all areas");
        for unit in self.state.units.iter().filter(|unit| has_new(unit)) {
            let UnitState::Sensor { areas, .. } = unit else { continue };
            for area in areas {
                let Some(number) = area.number else { continue };
                writer.start_area(number).expect("the buffer fits all areas");
                for voxel in area.channels.iter().flatten() {
                    let place = place_of(voxel.xyz(), area.size).expect("coders stay inside of their area");
                    writer.write_voxel(place, voxel.strength_value()).expect("the buffer fits all areas");
                }
            }
        }
        node.send(sensor_key, writer.finish());
        self.state.last_sequence = sequence;
        self.forget_new_values();
        Some(sequence)
    }

    fn forget_new_values(&mut self) {
        for unit in &mut self.state.units {
            if let UnitState::Sensor { has_new, .. } = unit {
                *has_new = false;
            }
        }
    }

    /// Sends new values like [`Self::send`], waits until a burst used them, and sends them again if none did. The motor
    /// values are those after that burst. For values of which none may be lost
    /// Known gap: after a pause of the brain shorter than 100 ms, it can report values as arrived that were lost
    pub fn send_confirmed(&mut self, timeout: Duration) -> Result<BurstReport, NotConfirmed> {
        let end = Instant::now() + timeout;
        let mut confirmation = Confirmation::new(self.send());
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NotConfirmed::TimedOut);
            }
            let event = self.next_event(remaining);
            match confirmation.take(event) {
                ControlFlow::Break(outcome) => return outcome,
                ControlFlow::Continue(true) => confirmation.sent = self.send_again(),
                ControlFlow::Continue(false) => {}
            }
        }
    }

    /// Like [`Self::send_confirmed`], without blocking the thread while it waits. `sleep` is as in
    /// [`Self::next_event_async`]. A dropped future may have sent the values, but stops sending them again
    pub async fn send_confirmed_async<Sleep, Wait>(&mut self, timeout: Duration, mut sleep: Sleep) -> Result<BurstReport, NotConfirmed>
    where
        Sleep: FnMut(Duration) -> Wait,
        Wait: Future<Output = ()>,
    {
        let end = Instant::now() + timeout;
        let mut confirmation = Confirmation::new(self.send());
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NotConfirmed::TimedOut);
            }
            let event = self.next_event_async(remaining, &mut sleep).await;
            match confirmation.take(event) {
                ControlFlow::Break(outcome) => return outcome,
                ControlFlow::Continue(true) => confirmation.sent = self.send_again(),
                ControlFlow::Continue(false) => {}
            }
        }
    }

    /// Sends the last values of every sensor that ever got one
    fn send_again(&mut self) -> Option<u32> {
        for unit in &mut self.state.units {
            // A grid of zeros has no voxels and is still a value
            if let UnitState::Sensor { has_new, was_set, .. } = unit {
                *has_new = *was_set;
            }
        }
        self.send()
    }

    //endregion
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use crate::registration::FeagiAgentIdentifier;
    use crate::safe_stop::SafeStop;
    use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use feagi_io_units::{CorticalUnitSpawnRequest, SensorUnit, Unit};

    /// A 4 by 2 RGB picture sensor and a proximity sensor, never connected
    fn agent() -> FeagiAgent {
        let picture = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
            .with_channel_size(0, [4, 2, 3])
            .expect("a picture can have this size");
        let number = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity));
        let mut config = ZenohConfigurationBuilder::new();
        config.set_ws_client_target("127.0.0.1:1".parse().expect("an address"));
        let name = FeagiAgentIdentifier::try_new("test").expect("a name");
        FeagiAgent::new(config.build().expect("settings"), name, &[picture, number], SafeStop::LeftToController).expect("an agent")
    }

    /// The voxels a picture unit would send, as x, y, z and strength
    fn kept(agent: &FeagiAgent) -> Vec<([u32; 3], f32)> {
        let UnitState::Sensor { areas, .. } = &agent.state.units[0] else {
            panic!("a sensor")
        };
        areas[0].channels[0].iter().map(|voxel| (voxel.xyz(), voxel.strength_value())).collect()
    }

    fn buffer(agent: &FeagiAgent) -> *const Voxel {
        let UnitState::Sensor { areas, .. } = &agent.state.units[0] else {
            panic!("a sensor")
        };
        areas[0].channels[0].as_ptr()
    }

    #[test]
    fn a_picture_is_kept_as_the_core_codes_it() {
        let mut agent = agent();
        let mut picture = [0; 24];
        picture[0] = 200; // Top row, first column, first colour
        picture[23] = 2; // Bottom row, last column, last colour
        picture[1] = 1; // Dark noise, left out
        assert_eq!(agent.set_sensor_picture(0, 0, 0, &picture), Ok(()));
        assert_eq!(kept(&agent), [([0, 1, 0], 200.0), ([3, 0, 2], 2.0)]);
        assert_eq!(agent.set_sensor_picture(0, 0, 0, &[0; 24]), Ok(()));
        assert_eq!(kept(&agent), []);
    }

    #[test]
    fn what_cannot_be_taken_leaves_the_value() {
        let mut agent = agent();
        agent.set_sensor_picture(0, 0, 0, &[9; 24]).expect("a picture");
        let before = kept(&agent);
        let wrong_length = FeagiAgentError::Value(CoderError::WrongPictureLength { expected: 24, got: 23 });
        assert_eq!(agent.set_sensor_picture(0, 0, 0, &[9; 23]), Err(wrong_length));
        assert_eq!(agent.set_sensor(0, 0, 0, &[0.5]), Err(FeagiAgentError::OtherKindOfSensor));
        assert_eq!(agent.set_sensor_picture(1, 0, 0, &[9; 24]), Err(FeagiAgentError::OtherKindOfSensor));
        for (unit, area, channel) in [(2, 0, 0), (0, 1, 0), (0, 0, 1)] {
            assert_eq!(
                agent.set_sensor_picture(unit, area, channel, &[9; 24]),
                Err(FeagiAgentError::NoSuchSensor)
            );
        }
        assert_eq!(kept(&agent), before);
    }

    #[test]
    fn later_pictures_reuse_the_buffers() {
        let mut agent = agent();
        let mut buffers = Vec::new();
        for _ in 0..6 {
            agent.set_sensor_picture(0, 0, 0, &[9; 24]).expect("a picture");
            buffers.push(buffer(&agent));
        }
        assert_eq!(buffers[2..4], buffers[4..6]);
    }
}
