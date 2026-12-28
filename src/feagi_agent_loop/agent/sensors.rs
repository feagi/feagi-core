//! The sensor side of [`FeagiAgent`]: keeping new values and sending them

use super::state::{Confirmation, Outcome};
use super::{BurstReport, FeagiAgent, FeagiAgentError, NotConfirmed, SensorName, TooOldData, UnitState, POLL_INTERVAL};
use crate::feagi_agent_loop::frames::{max_data_age_ms, place_of, BufferFull, FrameError, FrameWriter, SensorHeader, SENSOR_HEADER_BYTES};
use core::future::Future;
use core::num::NonZeroU8;
use core::ops::ControlFlow;
use core::time::Duration;
use crate::feagi_io_units::{BooleanLayout, CoderError, Colours, GridLayout, MidiControls, MidiLayout, PercentageLayout, PictureLayout, SinkFull, SpectrumColumn, SpectrumLayout, TextLayout, ValueCount, Voxel};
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
    /// Three axes per channel
    Pointer {
        channels: u16,
    },
    /// A grid per channel of width, height and depth, its values X slowest, then Y, then Z
    Grid {
        channels: u16,
        size: [u32; 3],
    },
    /// A sound spectrum per channel: a magnitude of 0 to 1 and a phase step for each column
    Spectrum {
        channels: u16,
        columns: u32,
        phase_steps: u32,
    },
    /// Joints per channel, each a place in a plane of width and height
    Pose {
        channels: u16,
        width: u32,
        height: u32,
        joints: u32,
    },
    /// A token per channel: the number that stands for a piece of text, with up to `depth` bits
    Token {
        channels: u16,
        depth: u32,
    },
    /// On or off per channel
    OnOff {
        channels: u16,
    },
    /// A picture per channel, given as bytes: rows from the top, then columns, then colours
    Picture {
        channels: u16,
        width: u32,
        height: u32,
        colours: Colours,
    },
    /// The notes of a MIDI instrument per channel, each a strength of 0 to 1
    MidiNotes {
        channels: u16,
        notes: u32,
    },
    /// The controls of a MIDI instrument per channel, in the order of `MidiControl`
    MidiControls {
        channels: u16,
    },
}

impl ValueShape {
    /// Of both areas, in their order
    pub(super) fn of_midi(layout: &MidiLayout) -> [Self; 2] {
        let channels = layout.channels().get();
        [
            Self::MidiNotes {
                channels,
                notes: layout.notes(),
            },
            Self::MidiControls { channels },
        ]
    }

    pub(super) fn of_grid(layout: &GridLayout) -> Self {
        Self::Grid {
            channels: layout.channels().get(),
            size: [layout.width(), layout.height(), layout.depth()],
        }
    }

    pub(super) fn of_spectrum(layout: &SpectrumLayout) -> Self {
        Self::Spectrum {
            channels: layout.channels().get(),
            columns: layout.columns(),
            phase_steps: layout.phase_steps(),
        }
    }

    pub(super) fn of_picture(layout: &PictureLayout) -> Self {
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

/// The longest a send waits for the brain's time, after the program read nothing for long. A brain sends one far more often
pub const LONGEST_WAIT_FOR_TIME: Duration = Duration::from_millis(200);

/// How long a body that can move sends nothing before it sends an empty frame
const TIME_BETWEEN_EMPTY_FRAMES: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub(super) enum SensorLayout {
    Percentage(PercentageLayout),
    Grid(GridLayout),
    Picture(PictureLayout),
    Spectrum(SpectrumLayout),
    Text(TextLayout),
    Boolean(BooleanLayout),
    MidiNotes(MidiLayout),
    MidiControls(MidiLayout),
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
    /// When each channel got its value, by this program's clock
    pub(super) dates: Vec<Option<Instant>>,
    /// Which channels got a value that no frame carried yet
    pub(super) is_new: Vec<bool>,
    /// Where the next value of a channel is written. It and the channel's buffer change places, so that no value
    /// needs new memory
    pub(super) spare: Vec<Voxel>,
    /// Of a sensor of pictures: the byte of every voxel of the area, filled for each data frame
    pub(super) bytes: Vec<u8>,
    pub(super) number: Option<u16>,
    /// The values say what changed, so each goes in one data frame only
    pub(super) is_changes: bool,
}

impl SensorArea {
    /// The values of all channels into a data frame. A picture goes in the shortest encoding
    fn write(&mut self, number: u16, writer: &mut FrameWriter<'_>) -> Result<(), BufferFull> {
        let size = self.size;
        let place = |voxel: &Voxel| place_of(voxel.xyz(), size).expect("coders stay inside of their area");
        if !matches!(self.layout, SensorLayout::Picture(_)) {
            writer.start_area(number)?;
            for voxel in self.channels.iter().flatten() {
                writer.write_voxel(place(voxel), voxel.strength_value())?;
            }
            return Ok(());
        }
        self.bytes.clear();
        self.bytes.resize(size.iter().map(|side| *side as usize).product(), 0);
        for voxel in self.channels.iter().flatten() {
            // The picture coder gives the bytes of the picture as strengths, so nothing is lost
            self.bytes[place(voxel) as usize] = voxel.strength_value() as u8;
        }
        let bytes = &self.bytes;
        writer.byte_area(number, size, |at| NonZeroU8::new(bytes[place_of(at, size)? as usize]))
    }

    /// Replaces the voxels of a channel by those `encode` writes. After an error the channel keeps what it had
    fn keep(&mut self, channel: u16, date: Instant, encode: impl FnOnce(&mut Vec<Voxel>) -> Result<(), CoderError>) -> Result<(), FeagiAgentError> {
        self.encode_spare(channel, encode)?;
        self.keep_spare(channel, date);
        Ok(())
    }

    /// Writes the next voxels of a channel beside those it has
    fn encode_spare(&mut self, channel: u16, encode: impl FnOnce(&mut Vec<Voxel>) -> Result<(), CoderError>) -> Result<(), FeagiAgentError> {
        if usize::from(channel) >= self.channels.len() {
            return Err(FeagiAgentError::NoSuchSensor);
        }
        self.spare.clear();
        encode(&mut self.spare).map_err(FeagiAgentError::Value)
    }

    /// Makes what [`Self::encode_spare`] wrote the value of the channel it was written for
    fn keep_spare(&mut self, channel: u16, date: Instant) {
        core::mem::swap(&mut self.channels[usize::from(channel)], &mut self.spare);
        self.dates[usize::from(channel)] = Some(date);
        self.is_new[usize::from(channel)] = true;
    }
}

impl FeagiAgent {
    //region Sensors

    /// What can be said to a person about the data frame a report names as refused for its age. None if it names none, or
    /// the sensor with its oldest value isn't known any more
    pub fn too_old(&self, report: &BurstReport) -> Option<TooOldData> {
        match report.refused {
            Some((sequence, FrameError::TooOld)) => self.state.too_old(sequence, report.burst_period_us),
            _ => None,
        }
    }

    /// What an area of a sensor takes. Answers before any connection
    pub fn sensor_shape(&self, unit: usize, area: usize) -> Option<ValueShape> {
        match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => Some(match &areas.get(area)?.layout {
                SensorLayout::Percentage(layout) => ValueShape::of(layout),
                SensorLayout::Grid(layout) => ValueShape::of_grid(layout),
                SensorLayout::Picture(layout) => ValueShape::of_picture(layout),
                SensorLayout::Spectrum(layout) => ValueShape::of_spectrum(layout),
                SensorLayout::Boolean(layout) => ValueShape::OnOff {
                    channels: layout.channels().get(),
                },
                SensorLayout::Text(layout) => ValueShape::Token {
                    channels: layout.channels().get(),
                    depth: layout.depth(),
                },
                SensorLayout::MidiNotes(layout) => ValueShape::of_midi(layout)[0],
                SensorLayout::MidiControls(layout) => ValueShape::of_midi(layout)[1],
            }),
            _ => None,
        }
    }

    /// Keeps the values of a channel for the next [`Self::send`]. `unit` is the place of the unit in the list the agent
    /// was made with.
    /// Of a sensor of changes, setting a channel twice before [`Self::send`] keeps only the second change
    pub fn set_sensor(&mut self, unit: usize, area: usize, channel: u16, values: &[f32]) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area, date| match area.layout {
            SensorLayout::Percentage(layout) => area.keep(channel, date, |voxels| layout.encode(channel, values, push(voxels))),
            SensorLayout::Grid(layout) => area.keep(channel, date, |voxels| layout.encode(channel, values, push(voxels))),
            SensorLayout::Picture(_) | SensorLayout::Spectrum(_) | SensorLayout::Text(_) | SensorLayout::Boolean(_) | SensorLayout::MidiNotes(_) | SensorLayout::MidiControls(_) => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Like [`Self::set_sensor`], for a sensor of pictures. `picture` has one byte per width, height and colour of the
    /// channel: rows from the top, then columns, then colours
    pub fn set_sensor_picture(&mut self, unit: usize, area: usize, channel: u16, picture: &[u8]) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area, date| match area.layout {
            SensorLayout::Picture(layout) => area.keep(channel, date, |voxels| layout.encode(channel, picture, push(voxels))),
            SensorLayout::Percentage(_) | SensorLayout::Grid(_) | SensorLayout::Spectrum(_) | SensorLayout::Text(_) | SensorLayout::Boolean(_) | SensorLayout::MidiNotes(_) | SensorLayout::MidiControls(_) => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Like [`Self::set_sensor`], for a sensor of sound. `spectrum` has every column of the channel
    pub fn set_sensor_spectrum(&mut self, unit: usize, area: usize, channel: u16, spectrum: &[SpectrumColumn]) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area, date| match area.layout {
            SensorLayout::Spectrum(_) if spectrum.iter().any(|column| column.magnitude.is_nan()) => {
                Err(FeagiAgentError::Value(CoderError::TargetOutOfRange))
            }
            SensorLayout::Spectrum(layout) => area.keep(channel, date, |voxels| layout.encode(channel, spectrum, push(voxels))),
            _ => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Like [`Self::set_sensor`], for a sensor of text. The program turns its text into tokens
    pub fn set_sensor_token(&mut self, unit: usize, area: usize, channel: u16, token: u32) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area, date| match area.layout {
            SensorLayout::Text(layout) => area.keep(channel, date, |voxels| layout.encode(channel, token, push(voxels))),
            _ => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// Like [`Self::set_sensor`], for an on/off sensor
    pub fn set_sensor_on(&mut self, unit: usize, area: usize, channel: u16, on: bool) -> Result<(), FeagiAgentError> {
        self.set_area(unit, area, |area, date| match area.layout {
            SensorLayout::Boolean(layout) => area.keep(channel, date, |voxels| layout.encode(channel, on, push(voxels))),
            _ => Err(FeagiAgentError::OtherKindOfSensor),
        })
    }

    /// For a MIDI input, which takes no other call: notes and controls of one channel, both taken or neither. `notes` has a
    /// strength of 0 to 1 per note, 0 releases it. A control that is None isn't driven
    pub fn set_sensor_midi(&mut self, unit: usize, channel: u16, notes: &[f32], controls: &MidiControls) -> Result<(), FeagiAgentError> {
        let date = Instant::now();
        let Some(UnitState::Sensor { areas, has_new, was_set, .. }) = self.state.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchSensor);
        };
        let [note_area, control_area] = areas.as_mut_slice() else {
            return Err(FeagiAgentError::OtherKindOfSensor);
        };
        let (SensorLayout::MidiNotes(layout), SensorLayout::MidiControls(_)) = (note_area.layout, control_area.layout) else {
            return Err(FeagiAgentError::OtherKindOfSensor);
        };
        note_area.encode_spare(channel, |voxels| layout.encode_notes(channel, notes, push(voxels)))?;
        control_area.encode_spare(channel, |voxels| layout.encode_controls(channel, controls, push(voxels)))?;
        note_area.keep_spare(channel, date);
        control_area.keep_spare(channel, date);
        *has_new = true;
        *was_set = true;
        Ok(())
    }

    /// Gives an area of a sensor a new value, and marks the unit for the next [`Self::send`] if it took it
    fn set_area(
        &mut self,
        unit: usize,
        area: usize,
        set: impl FnOnce(&mut SensorArea, Instant) -> Result<(), FeagiAgentError>,
    ) -> Result<(), FeagiAgentError> {
        let date = Instant::now();
        let Some(UnitState::Sensor { areas, has_new, was_set, .. }) = self.state.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchSensor);
        };
        set(areas.get_mut(area).ok_or(FeagiAgentError::NoSuchSensor)?, date)?;
        *has_new = true;
        *was_set = true;
        Ok(())
    }

    /// Sends the units that got a new value since the last time, with the last values of all their channels; of a sensor of
    /// changes, only the changes no frame carried yet. Changes of several frames within one burst add up, of at most
    /// 8 frames: with more, the oldest are dropped. Gives the
    /// number of the frame, or None if nothing was sent. Without a connection the values are dropped, and values older
    /// than the brain takes are left out. A program that read nothing for long waits here for the brain's time, at most
    /// [`LONGEST_WAIT_FOR_TIME`]; [`Self::send_async`] waits without blocking the thread
    pub fn send(&mut self) -> Option<u32> {
        if !self.has_new() {
            return None;
        }
        self.read_waiting();
        let end = Instant::now() + LONGEST_WAIT_FOR_TIME;
        while self.stale_time && Instant::now() < end {
            std::thread::sleep(POLL_INTERVAL);
            self.read_waiting();
        }
        self.send_now()
    }

    /// Like [`Self::send`]. `sleep` is as in [`Self::next_event_async`]
    pub async fn send_async<Sleep, Wait>(&mut self, mut sleep: Sleep) -> Option<u32>
    where
        Sleep: FnMut(Duration) -> Wait,
        Wait: Future<Output = ()>,
    {
        if !self.has_new() {
            return None;
        }
        self.read_waiting();
        let end = Instant::now() + LONGEST_WAIT_FOR_TIME;
        while self.stale_time && Instant::now() < end {
            sleep(POLL_INTERVAL).await;
            self.read_waiting();
        }
        self.send_now()
    }

    fn has_new(&self) -> bool {
        self.state
            .units
            .iter()
            .any(|unit| matches!(unit, UnitState::Sensor { has_new: true, .. }))
    }

    /// Sends the new values with the brain's time as last read
    fn send_now(&mut self) -> Option<u32> {
        if !self.state.link.is_registered() || self.node.is_none() {
            self.forget_new_values();
            return None;
        }
        // The brain may be far ahead of what was read. The values wait, and get too old if it stays so
        if self.stale_time {
            return None;
        }

        // The oldest new value dates the frame: the brain's time less how long ago it was set
        let (oldest, oldest_unit) = self.leave_old_out()?;
        let echo_ms = self
            .state
            .link
            .brain_time_ms()?
            // Cut off on purpose: the clock wraps around, and old values were left out
            .wrapping_sub(oldest.elapsed().as_millis() as u32);
        let (Some((session, sensor_key)), Some(node)) = (self.state.link.session().zip(self.state.sensor_key.as_ref()), &self.node) else {
            return None;
        };

        // 0 means "no frame"
        let sequence = self.state.last_sequence.checked_add(1).unwrap_or(1);
        let header = SensorHeader { session, sequence, echo_ms };
        let mut writer = FrameWriter::new_sensor(&mut self.state.frame_buffer, header).expect("the buffer fits all areas");
        for unit in &mut self.state.units {
            let UnitState::Sensor { areas, has_new: true, .. } = unit else { continue };
            for area in areas {
                let Some(number) = area.number else { continue };
                area.write(number, &mut writer).expect("the buffer fits all areas");
            }
        }
        node.send(sensor_key, writer.finish());
        self.state.last_sequence = sequence;
        let now = self.state.time(Instant::now());
        self.state.motion.sent(sequence, now);
        self.last_sent = Some(Instant::now());
        self.state.frame_sent(sequence, oldest_unit);
        self.forget_new_values();
        Some(sequence)
    }

    /// Sends a frame without values when none went for a while, so that the brain's answer shows that it gets what is
    /// sent. Only for a body that can move and turned on the stop timer, which is what needs it
    pub(super) fn send_empty_if_due(&mut self) {
        if !self.state.has_movable() || !self.state.motion.has_stop_timer() || self.stale_time || self.last_sent.is_some_and(|at| at.elapsed() < TIME_BETWEEN_EMPTY_FRAMES) {
            return;
        }
        let (Some((session, sensor_key)), Some(node), Some(echo_ms)) = (
            self.state.link.session().zip(self.state.sensor_key.as_ref()),
            &self.node,
            self.state.link.brain_time_ms(),
        ) else {
            return;
        };
        // 0 means "no frame"
        let sequence = self.state.last_sequence.checked_add(1).unwrap_or(1);
        let header = SensorHeader { session, sequence, echo_ms };
        let mut buffer = [0; SENSOR_HEADER_BYTES];
        let frame = FrameWriter::new_sensor(&mut buffer, header).expect("the buffer fits a header").finish();
        node.send(sensor_key, frame);
        self.state.last_sequence = sequence;
        let now = self.state.time(Instant::now());
        self.state.motion.sent(sequence, now);
        self.last_sent = Some(Instant::now());
    }

    /// Takes the mark from new values that are too old: set before this registration, or longer ago than the brain
    /// takes. Changes that old are dropped. Gives the date of the oldest that stays new, and its unit
    fn leave_old_out(&mut self) -> Option<(Instant, u8)> {
        let limit = Duration::from_millis(u64::from(max_data_age_ms(self.state.link.burst_period_us())));
        let registered_at = self.state.registered_at;
        let mut oldest: Option<(Instant, u8)> = None;
        for (number, unit) in self.state.units.iter_mut().enumerate() {
            let UnitState::Sensor { areas, has_new, .. } = unit else { continue };
            if !*has_new {
                continue;
            }
            *has_new = false;
            for area in areas {
                for ((is_new, date), voxels) in area.is_new.iter_mut().zip(&mut area.dates).zip(&mut area.channels) {
                    let Some(set_at) = date.filter(|_| *is_new) else { continue };
                    *is_new = set_at >= registered_at && set_at.elapsed() <= limit;
                    if *is_new {
                        *has_new = true;
                        if oldest.is_none_or(|(other, _)| set_at < other) {
                            oldest = Some((set_at, number as u8));
                        }
                    } else if area.is_changes {
                        // An old change must not go out with a new value of another channel
                        voxels.clear();
                        *date = None;
                    }
                }
            }
        }
        oldest
    }

    /// The unit with the oldest new value that no frame carried yet
    fn oldest_waiting(&self) -> Option<u8> {
        let dates = self.state.units.iter().enumerate().filter_map(|(number, unit)| match unit {
            UnitState::Sensor { areas, has_new: true, .. } => areas
                .iter()
                .flat_map(|area| area.dates.iter().zip(&area.is_new))
                .filter_map(|(date, is_new)| date.filter(|_| *is_new))
                .min()
                .map(|date| (date, number as u8)),
            _ => None,
        });
        dates.min().map(|(_, number)| number)
    }

    fn forget_new_values(&mut self) {
        for unit in &mut self.state.units {
            if let UnitState::Sensor { areas, has_new, .. } = unit {
                *has_new = false;
                for area in areas {
                    area.is_new.fill(false);
                    if area.is_changes {
                        area.channels.iter_mut().for_each(Vec::clear);
                        area.dates.fill(None);
                    }
                }
            }
        }
    }

    /// Sends new values like [`Self::send`], waits until a burst used their frame or a later one, and sends them again if
    /// none did. The motor values are those after that burst.
    /// Arrival is not certain: a value sent while the brain pauses for less than 100 ms can be lost although this says it
    /// arrived, and a sensor that sends only on change doesn't send it again.
    /// A change is never sent again by this, so a program that sets it again may count it twice
    pub fn send_confirmed(&mut self, timeout: Duration) -> Result<BurstReport, NotConfirmed> {
        let end = Instant::now() + timeout;
        let first = self.send();
        let mut confirmation = Confirmation::new(first);
        // The sensor with the oldest value of the frame waited for, as it was named when the frame went
        let mut sensor = first.and_then(|sequence| self.sensor_of(sequence));
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(self.unanswered(sensor.take()));
            }
            let event = self.wait_event(remaining);
            match confirmation.take(event) {
                ControlFlow::Break(outcome) => return self.confirmed(outcome),
                ControlFlow::Continue(true) => match self.send_again() {
                    Some(sent) => {
                        confirmation.sent = Some(sent);
                        sensor = self.sensor_of(sent);
                    }
                    // The values wait for the brain's time
                    None if self.has_new() => {}
                    // What was sent has become too old to send again
                    None if confirmation.sent.is_some() && self.state.link.is_registered() => return Err(self.unanswered(sensor.take())),
                    None => confirmation.sent = None,
                },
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
        let first = self.send_async(&mut sleep).await;
        let mut confirmation = Confirmation::new(first);
        // The sensor with the oldest value of the frame waited for, as it was named when the frame went
        let mut sensor = first.and_then(|sequence| self.sensor_of(sequence));
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(self.unanswered(sensor.take()));
            }
            let event = self.wait_event_async(remaining, &mut sleep).await;
            match confirmation.take(event) {
                ControlFlow::Break(outcome) => return self.confirmed(outcome),
                ControlFlow::Continue(true) => match self.send_again() {
                    Some(sent) => {
                        confirmation.sent = Some(sent);
                        sensor = self.sensor_of(sent);
                    }
                    // The values wait for the brain's time
                    None if self.has_new() => {}
                    // What was sent has become too old to send again
                    None if confirmation.sent.is_some() && self.state.link.is_registered() => return Err(self.unanswered(sensor.take())),
                    None => confirmation.sent = None,
                },
                ControlFlow::Continue(false) => {}
            }
        }
    }

    fn confirmed(&self, outcome: Outcome) -> Result<BurstReport, NotConfirmed> {
        match outcome {
            Outcome::Used(report) => Ok(report),
            Outcome::Refused { sequence, burst_period_us } => Err(NotConfirmed::TooOld(self.state.too_old(sequence, burst_period_us))),
            Outcome::Lost(reason) => Err(NotConfirmed::Lost(reason)),
        }
    }

    fn sensor_of(&self, sequence: u32) -> Option<SensorName> {
        self.state.oldest_of(sequence).and_then(|unit| self.state.sensor_name(unit))
    }

    /// Why a wait ends without an answer. `sensor` is of the frame that was sent, if one was
    fn unanswered(&self, sensor: Option<SensorName>) -> NotConfirmed {
        match sensor.or_else(|| self.oldest_waiting().and_then(|unit| self.state.sensor_name(unit))) {
            Some(sensor) => NotConfirmed::TimedOut { sensor },
            None => NotConfirmed::NothingNew,
        }
    }

    /// Sends the last values again of every sensor with a value that is not too old yet. They keep their age
    pub(super) fn send_again(&mut self) -> Option<u32> {
        for unit in &mut self.state.units {
            // A grid of zeros has no voxels and is still a value
            if let UnitState::Sensor { areas, has_new, .. } = unit {
                for area in areas {
                    for (date, is_new) in area.dates.iter().zip(&mut area.is_new) {
                        *is_new = date.is_some();
                        *has_new |= *is_new;
                    }
                }
            }
        }
        self.send_now()
    }

    /// Sends the current values once more if the brain refused some for their age, paused, or left bursts out
    pub(super) fn resend_if_due(&mut self) {
        if self.state.link.resend_is_due() && !self.stale_time {
            self.send_again();
            self.state.link.resent(self.state.last_sequence);
        }
    }

    //endregion
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use crate::feagi_agent_loop::agent::{SensorName, TooOldData};
    use crate::feagi_agent_loop::connection::Registered;
    use crate::feagi_agent_loop::keys::{brain_frame_keys, sensor_key};
    use crate::feagi_agent_loop::description::{DescriptionRecord, UnitDescription};
    use crate::feagi_agent_loop::registration::{test_uuid, AcceptedRegistration};
    use crate::feagi_agent_loop::registration::FeagiAgentIdentifier;
    use crate::feagi_agent_loop::safe_stop::SafeStop;
    use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use crate::feagi_io_units::GivenName;
    use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames, SensorUnit, Unit};

    /// A 4 by 2 RGB picture sensor and a proximity sensor, never connected
    fn agent() -> FeagiAgent {
        let picture = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
            .with_channel_size(0, [4, 2, 3])
            .expect("a picture can have this size");
        let number = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity));
        with_units(&[picture, number])
    }

    fn with_units(units: &[CorticalUnitSpawnRequest]) -> FeagiAgent {
        let mut config = ZenohConfigurationBuilder::new();
        config.set_ws_client_target("127.0.0.1:1".parse().expect("an address"));
        let name = FeagiAgentIdentifier::try_new("test").expect("a name");
        FeagiAgent::new(config.build().expect("settings"), test_uuid("one"), name, units, SafeStop::LeftToController).expect("an agent")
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
    fn an_unconfirmed_value_is_said_with_its_sensor() {
        let mut agent = agent();
        assert_eq!(agent.send_confirmed(Duration::from_millis(1)), Err(NotConfirmed::NothingNew));
        // Never connected, so what was set is dropped
        agent.set_sensor(1, 0, 0, &[1.0]).expect("a value");
        assert_eq!(agent.send_confirmed(Duration::from_millis(1)), Err(NotConfirmed::NothingNew));
        agent.set_sensor(1, 0, 0, &[1.0]).expect("a value");
        assert_eq!(agent.oldest_waiting(), Some(1));
        agent.state.frame_sent(7, 1);
        let refused = Outcome::Refused {
            sequence: 7,
            burst_period_us: 10_000,
        };
        assert_eq!(
            agent.confirmed(refused).expect_err("refused").to_string(),
            "The value of the \"Proximity Sensor\" sensor was older than 0.4 seconds when it reached FEAGI, so FEAGI didn't \
             use any value in the data frame. Set new values and send them. If this happens again, check for a slow connection"
        );
        // Not remembered: only what is known
        let unknown = Outcome::Refused {
            sequence: 8,
            burst_period_us: 10_000,
        };
        assert_eq!(agent.confirmed(unknown).expect_err("refused").to_string(), "The data frame is too old");
        let report = BurstReport {
            burst: 1,
            newest_sensor_frame: None,
            refused: Some((7, FrameError::TooOld)),
            is_dead: false,
            burst_period_us: 10_000,
        };
        assert_eq!(
            agent.too_old(&report).expect("remembered").to_string(),
            "The value of the \"Proximity Sensor\" sensor was older than 0.4 seconds, so FEAGI didn't use any value in the \
             data frame. Send new values for all its sensors"
        );
        let several = TooOldData {
            sensor: SensorName {
                kind: "Simple Vision",
                name: None,
                is_one_of_several: true,
            },
            limit_ms: 1099,
        };
        assert_eq!(
            several.to_string(),
            "The value of one of the \"Simple Vision\" sensors was older than 1.099 seconds, so FEAGI didn't use any value \
             in the data frame. Send new values for all its sensors. Give your sensors names to see which one it was"
        );
        let named = SensorName {
            name: GivenName::new("Front camera").ok(),
            ..several.sensor.clone()
        };
        assert_eq!(
            NotConfirmed::TimedOut { sensor: named.clone() }.to_string().split(", so").next(),
            Some("FEAGI didn't confirm the data frame with the value of the sensor \"Front camera\" (Simple Vision) in time")
        );
        assert_eq!(named.hint(), "");
        assert!(NotConfirmed::TooOld(Some(several))
            .to_string()
            .ends_with("check for a slow connection. Give your sensors names to see which one it was"));
    }

    /// As when the brain accepts the registration
    fn register(agent: &mut FeagiAgent) {
        let node = FeagiNodeID::new_random();
        let registration = AcceptedRegistration {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            session: core::num::NonZeroU32::MIN,
            time_ms: 0,
            areas: Default::default(),
            stimulated_areas: Default::default(),
            has_death_signal: false,
            groups: Default::default(),
            changed_motors: Default::default(),
            deleted_units: 0,
            skipped_kinds: 0,
        };
        agent.finish_attempt(Ok(Registered { sensor_key: sensor_key(node, node), brain_keys: brain_frame_keys(node, node), registration }));
    }

    #[test]
    fn a_name_is_said_from_the_registration_it_went_with() {
        let mut agent = agent();
        let named = |name| {
            [DescriptionRecord::Unit(UnitDescription {
                unit: 0,
                name: Some(name),
                step: None,
            })]
        };
        let said = |agent: &FeagiAgent| agent.state.sensor_name(0).expect("a sensor").name;
        agent.describe(&named("Left eye")).expect("can be written");
        assert_eq!(said(&agent), None, "not registered with it yet");
        register(&mut agent);
        agent.state.frame_sent(3, 0);
        agent.describe(&named("Right eye")).expect("can be written");
        assert_eq!(said(&agent), GivenName::new("Left eye").ok());
        assert_eq!(agent.state.oldest_of(3), Some(0));
        register(&mut agent);
        assert_eq!(said(&agent), GivenName::new("Right eye").ok());
        assert_eq!(agent.state.oldest_of(3), None, "sent under the other name");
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

    /// The area of the picture sensor as it goes into a data frame
    fn written(agent: &mut FeagiAgent) -> Vec<u8> {
        let UnitState::Sensor { areas, .. } = &mut agent.state.units[0] else {
            panic!("a sensor")
        };
        let mut buffer = [0; 256];
        let header = SensorHeader { session: 1, sequence: 1, echo_ms: 0 };
        let mut writer = FrameWriter::new_sensor(&mut buffer, header).expect("room");
        areas[0].write(0, &mut writer).expect("room");
        writer.finish()[SENSOR_HEADER_BYTES..].to_vec()
    }

    #[test]
    fn a_picture_goes_in_the_shortest_encoding_as_a_chip_would_write_it() {
        let mut agent = agent();
        let mut picture = [9; 24];
        for (lit, encoding) in [(24, 2), (2, 3), (1, 0), (0, 0)] {
            picture[lit..].fill(0);
            agent.set_sensor_picture(0, 0, 0, &picture).expect("a picture");
            let area = written(&mut agent);
            assert_eq!(area[2], encoding, "{lit} lit");

            // Without the kept voxels: the picture read where it lies, rows from the top and colours in turn
            let mut buffer = [0; 256];
            let header = SensorHeader { session: 1, sequence: 1, echo_ms: 0 };
            let mut writer = FrameWriter::new_sensor(&mut buffer, header).expect("room");
            writer
                .byte_area(0, [4, 2, 3], |[x, y, z]| NonZeroU8::new(picture[((1 - y) * 4 * 3 + x * 3 + z) as usize]))
                .expect("room");
            assert_eq!(writer.finish()[SENSOR_HEADER_BYTES..], area, "{lit} lit");
        }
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
    fn an_old_change_does_not_go_with_a_new_one() {
        let force = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Force))
            .with_channels(2.try_into().expect("not 0"))
            .with_frames(Frames::Incremental);
        let mut late = with_units(&[force]);
        let mut only_second = with_units(&[force]);
        register(&mut late);
        register(&mut only_second);
        late.set_sensor(0, 0, 0, &[0.5]).expect("a value");
        std::thread::sleep(Duration::from_millis(u64::from(max_data_age_ms(late.state.link.burst_period_us())) + 100));
        late.set_sensor(0, 0, 1, &[-0.5]).expect("a value");
        only_second.set_sensor(0, 0, 1, &[-0.5]).expect("a value");
        assert!(late.leave_old_out().is_some());
        assert_eq!(written(&mut late), written(&mut only_second));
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

    /// Two instruments of two channels and four notes, never connected
    fn instruments() -> FeagiAgent {
        let instrument = |group| {
            CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MidiInput))
                .with_group(group)
                .with_channels(2.try_into().expect("two"))
                .with_channel_size(0, [4, 1, 1])
                .expect("an instrument can have four notes")
        };
        let number = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity));
        let mut config = ZenohConfigurationBuilder::new();
        config.set_ws_client_target("127.0.0.1:1".parse().expect("an address"));
        let name = FeagiAgentIdentifier::try_new("midi").expect("a name");
        FeagiAgent::new(
            config.build().expect("settings"),
            test_uuid("midi"),
            name,
            &[instrument(0), instrument(1), number],
            SafeStop::LeftToController,
        )
        .expect("an agent")
    }

    /// The columns and strengths of the notes and of the controls a channel would send
    fn instrument_voxels(agent: &FeagiAgent, unit: usize, channel: usize) -> [Vec<(u32, f32)>; 2] {
        let UnitState::Sensor { areas, .. } = &agent.state.units[unit] else {
            panic!("a sensor")
        };
        [0, 1].map(|area| {
            areas[area].channels[channel]
                .iter()
                .map(|voxel| (voxel.xyz()[0], voxel.strength_value()))
                .collect()
        })
    }

    #[test]
    fn midi_channels_and_instruments_keep_their_own_notes_and_controls() {
        let mut agent = instruments();
        assert_eq!(agent.sensor_shape(0, 0), Some(ValueShape::MidiNotes { channels: 2, notes: 4 }));
        assert_eq!(agent.sensor_shape(0, 1), Some(ValueShape::MidiControls { channels: 2 }));
        let all = [Some(0.0), Some(0.25), Some(0.5), Some(0.75), Some(1.0)];
        agent.set_sensor_midi(0, 1, &[0.0, 1.0, 0.0, 0.5], &all).expect("notes");
        agent.set_sensor_midi(1, 0, &[1.0, 0.0, 0.0, 0.0], &[None; 5]).expect("notes");

        let [notes, controls] = instrument_voxels(&agent, 0, 1);
        assert_eq!(notes, [(5, 255.0), (7, 127.5)]);
        let columns: Vec<u32> = controls.iter().map(|(x, _)| *x).collect();
        assert_eq!(columns, [5, 6, 7, 8, 9]);
        assert_eq!(instrument_voxels(&agent, 0, 0), [vec![], vec![]]);
        assert_eq!(instrument_voxels(&agent, 1, 0), [vec![(0, 255.0)], vec![]]);

        // Silence is a value, and replaces what was held
        agent.set_sensor_midi(0, 1, &[0.0; 4], &[None; 5]).expect("silence");
        assert_eq!(instrument_voxels(&agent, 0, 1), [vec![], vec![]]);
        assert_eq!(instrument_voxels(&agent, 1, 0), [vec![(0, 255.0)], vec![]]);
        agent.set_sensor_midi(0, 1, &[1.0, 0.0, 0.0, 0.0], &[None; 5]).expect("a note again");
        assert_eq!(instrument_voxels(&agent, 0, 1), [vec![(4, 255.0)], vec![]]);
    }

    #[test]
    fn a_midi_value_that_cannot_be_taken_leaves_notes_and_controls() {
        let mut agent = instruments();
        let held = [Some(1.0), None, None, None, None];
        agent.set_sensor_midi(0, 0, &[1.0; 4], &held).expect("notes");
        let before = instrument_voxels(&agent, 0, 0);

        let short = FeagiAgentError::Value(CoderError::WrongGridLength { expected: 4, got: 3 });
        assert_eq!(agent.set_sensor_midi(0, 0, &[0.0; 3], &held), Err(short));
        // The notes were fine, the controls are not: neither is taken
        let not_a_number = FeagiAgentError::Value(CoderError::ValueOutOfRange { value: 2 });
        let controls = [None, None, Some(f32::NAN), None, None];
        assert_eq!(agent.set_sensor_midi(0, 0, &[0.0; 4], &controls), Err(not_a_number));
        assert_eq!(agent.set_sensor_midi(0, 2, &[0.0; 4], &held), Err(FeagiAgentError::NoSuchSensor));
        assert_eq!(agent.set_sensor_midi(3, 0, &[0.0; 4], &held), Err(FeagiAgentError::NoSuchSensor));
        assert_eq!(agent.set_sensor_midi(2, 0, &[0.0; 4], &held), Err(FeagiAgentError::OtherKindOfSensor));
        assert_eq!(agent.set_sensor(0, 0, 0, &[0.0; 4]), Err(FeagiAgentError::OtherKindOfSensor));
        assert_eq!(agent.set_sensor_picture(0, 1, 0, &[0; 4]), Err(FeagiAgentError::OtherKindOfSensor));
        assert_eq!(instrument_voxels(&agent, 0, 0), before);
    }
}
