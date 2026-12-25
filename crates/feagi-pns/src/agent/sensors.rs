//! The sensor side of [`FeagiAgent`]: keeping new values and sending them

use super::{AgentEvent, BurstReport, FeagiAgent, FeagiAgentError, Link, NotConfirmed, UnitState};
use crate::frames::{place_of, FrameWriter, SensorHeader};
use crate::registry::is_newer;
use core::time::Duration;
use feagi_io_units::{CoderError, GridLayout, PercentageLayout, SinkFull, ValueCount, Voxel};
use std::time::Instant;

/// [`FeagiAgent::send_confirmed`] sends a value again after this many bursts without it being used
const SEND_AGAIN_AFTER_BURSTS: u32 = 5;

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
}

impl ValueShape {
    pub(super) fn of_grid(layout: &GridLayout) -> Self {
        Self::Grid {
            channels: layout.channels().get(),
            size: [layout.width(), layout.height(), layout.depth()],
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
}

impl SensorLayout {
    fn encode(&self, channel: u16, values: &[f32], write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        match self {
            Self::Percentage(layout) => layout.encode(channel, values, write),
            Self::Grid(layout) => layout.encode(channel, values, write),
        }
    }
}

pub(super) struct SensorArea {
    pub(super) layout: SensorLayout,
    pub(super) size: [u32; 3],
    /// What each channel sent last. Sent again whenever another channel of the unit gets a new value, as brains
    /// only keep what came last
    pub(super) channels: Vec<Vec<Voxel>>,
    pub(super) number: Option<u16>,
}

impl FeagiAgent {
    //region Sensors

    /// What an area of a sensor takes. Answers before any connection
    pub fn sensor_shape(&self, unit: usize, area: usize) -> Option<ValueShape> {
        match self.units.get(unit)? {
            UnitState::Sensor { areas, .. } => Some(match &areas.get(area)?.layout {
                SensorLayout::Percentage(layout) => ValueShape::of(layout),
                SensorLayout::Grid(layout) => ValueShape::of_grid(layout),
            }),
            _ => None,
        }
    }

    /// Keeps the values of a channel for the next [`Self::send`]. `unit` is the place of the unit in the list the agent
    /// was made with
    pub fn set_sensor(&mut self, unit: usize, area: usize, channel: u16, values: &[f32]) -> Result<(), FeagiAgentError> {
        let Some(UnitState::Sensor { areas, has_new, was_set }) = self.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchSensor);
        };
        let area = areas.get_mut(area).ok_or(FeagiAgentError::NoSuchSensor)?;
        let voxels = area.channels.get_mut(usize::from(channel)).ok_or(FeagiAgentError::NoSuchSensor)?;
        let mut encoded = Vec::with_capacity(voxels.len());
        let encoding = area.layout.encode(channel, values, |voxel| {
            encoded.push(voxel);
            Ok(())
        });
        encoding.map_err(FeagiAgentError::Value)?;
        *voxels = encoded;
        *has_new = true;
        *was_set = true;
        Ok(())
    }

    /// Sends the units that got a new value since the last time, with the last values of all their channels. Gives the
    /// number of the frame, or None without a connection, which drops the values
    pub fn send(&mut self) -> Option<u32> {
        let has_new = |unit: &UnitState| matches!(unit, UnitState::Sensor { has_new: true, .. });
        if !self.units.iter().any(has_new) {
            return None;
        }
        let Link::Up { connection, .. } = &self.link else {
            self.forget_new_values();
            return None;
        };

        // 0 means "no frame"
        let sequence = self.last_sequence.checked_add(1).unwrap_or(1);
        self.last_sequence = sequence;
        let header = SensorHeader {
            session: connection.registration().session.get(),
            sequence,
        };
        let mut writer = FrameWriter::new_sensor(&mut self.frame_buffer, header).expect("the buffer fits all areas");
        for unit in self.units.iter().filter(|unit| has_new(unit)) {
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
        connection.send_sensor_frame(writer.finish());
        self.forget_new_values();
        Some(sequence)
    }

    fn forget_new_values(&mut self) {
        for unit in &mut self.units {
            if let UnitState::Sensor { has_new, .. } = unit {
                *has_new = false;
            }
        }
    }

    /// Sends new values like [`Self::send`], waits until a burst used them, and sends them again if none did. The motor
    /// values are those after that burst. For values of which none may be lost
    pub fn send_confirmed(&mut self, timeout: Duration) -> Result<BurstReport, NotConfirmed> {
        let end = Instant::now() + timeout;
        let mut bursts_waited = 0;
        let mut sent = self.send();
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NotConfirmed::TimedOut);
            }
            match self.next_event(remaining) {
                AgentEvent::Burst(report) => {
                    if let (Some(sent), Some(used)) = (sent, report.newest_sensor_frame) {
                        if used == sent || is_newer(used, sent) {
                            return Ok(report);
                        }
                    }
                    bursts_waited += 1;
                }
                AgentEvent::Connected => bursts_waited = SEND_AGAIN_AFTER_BURSTS,
                AgentEvent::Lost(reason) => return Err(NotConfirmed::Lost(reason)),
                AgentEvent::Nothing | AgentEvent::NotConnected(_) | AgentEvent::Paused => {}
            }
            if bursts_waited >= SEND_AGAIN_AFTER_BURSTS {
                bursts_waited = 0;
                for unit in &mut self.units {
                    // A grid of zeros has no voxels and is still a value
                    if let UnitState::Sensor { has_new, was_set, .. } = unit {
                        *has_new = *was_set;
                    }
                }
                sent = self.send();
            }
        }
    }

    //endregion
}
