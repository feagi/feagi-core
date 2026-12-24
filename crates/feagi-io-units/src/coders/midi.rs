//! MIDI: one instrument in two areas. A note is a voxel at `(channel * notes + note, 0, 0)` that
//! fires with its strength times 255. A control is a column of an unsigned percentage at
//! `(channel * 5 + control, 0, z)`, written and read by the percentage coder.

use core::num::{NonZeroU16, NonZeroU32};

use super::blocks::first_x;
use super::{require_len, CoderError, Column, PercentageLayout, SinkFull, Voxel};
use crate::coding::{Placement, ValueCount};

/// The strength of a note is its firing strength divided by this, and the other way round.
const FULL_STRENGTH: f32 = 255.0;

/// One of the controls of an instrument. The order is the order of the columns.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MidiControl {
    PitchBendUp = 0,
    PitchBendDown = 1,
    Modulation = 2,
    Sustain = 3,
    Volume = 4,
}

impl MidiControl {
    /// The number of controls.
    pub const COUNT: usize = 5;

    /// Every control, in the order of the columns.
    pub const ALL: [Self; Self::COUNT] = [Self::PitchBendUp, Self::PitchBendDown, Self::Modulation, Self::Sustain, Self::Volume];

    /// The column of this control inside the controls of a channel.
    pub const fn column(self) -> usize {
        self as usize
    }

    /// The control in a column of a channel, if there is one.
    pub const fn from_column(column: usize) -> Option<Self> {
        match column {
            0 => Some(Self::PitchBendUp),
            1 => Some(Self::PitchBendDown),
            2 => Some(Self::Modulation),
            3 => Some(Self::Sustain),
            4 => Some(Self::Volume),
            _ => None,
        }
    }
}

/// The levels of the controls of one channel, 0 to 1. `None` is a control that is not driven.
pub type MidiControls = [Option<f32>; MidiControl::COUNT];

/// The two areas of an instrument, with one set of notes and controls per channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MidiLayout {
    channels: NonZeroU16,
    notes: NonZeroU32,
    /// Every control of every channel is one column of this percentage area
    controls: PercentageLayout,
}

impl MidiLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. `depth` is the depth of the controls.
    pub fn new(channels: NonZeroU16, notes: u32, placement: Placement, depth: u32) -> Result<Self, CoderError> {
        let notes = NonZeroU32::new(notes).ok_or(CoderError::BadLayout)?;
        u32::from(channels.get()).checked_mul(notes.get()).ok_or(CoderError::AreaTooLarge)?;
        let columns = channels
            .get()
            .checked_mul(MidiControl::COUNT as u16)
            .and_then(NonZeroU16::new)
            .ok_or(CoderError::AreaTooLarge)?;
        Ok(Self {
            channels,
            notes,
            controls: PercentageLayout::new(columns, ValueCount::One, false, placement, depth)?,
        })
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// The note columns of one channel.
    pub const fn notes(&self) -> u32 {
        self.notes.get()
    }

    pub const fn placement(&self) -> Placement {
        self.controls.placement()
    }

    /// The depth of the controls.
    pub const fn depth(&self) -> u32 {
        self.controls.depth()
    }

    /// The scratch columns a decode needs: the notes need none, and every control of the area
    /// needs one.
    pub const fn scratch_columns(&self) -> usize {
        self.controls.scratch_columns()
    }

    /// The note columns of all channels, which `decode` needs.
    pub const fn notes_total(&self) -> usize {
        self.notes.get() as usize * self.channels.get() as usize
    }

    /// The controls of all channels, which `decode` needs.
    pub const fn controls_total(&self) -> usize {
        MidiControl::COUNT * self.channels.get() as usize
    }

    /// The voxels of the notes of one channel, one for each strength above 0. A voxel fires with
    /// its strength times 255, and a strength is not limited. The strengths must be one per note
    /// column.
    pub fn encode_notes(&self, channel: u16, strengths: &[f32], mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        let first_x = first_x(self.channels, self.notes, channel)?;
        if strengths.len() != self.notes() as usize {
            return Err(CoderError::WrongGridLength {
                expected: self.notes(),
                got: u32::try_from(strengths.len()).unwrap_or(u32::MAX),
            });
        }
        for (x, strength) in (first_x..).zip(strengths) {
            if *strength > 0.0 {
                write(Voxel::new(x, 0, 0, strength * FULL_STRENGTH))?;
            }
        }
        Ok(())
    }

    /// The voxels of the controls of one channel. A level is kept in 0 to 1 and written by the
    /// percentage coder; a control that is not driven writes nothing. A level that is not a
    /// number is an error, and nothing is written then.
    pub fn encode_controls(
        &self,
        channel: u16,
        levels: &MidiControls,
        mut write: impl FnMut(Voxel) -> Result<(), SinkFull>,
    ) -> Result<(), CoderError> {
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        if let Some(control) = levels.iter().position(|level| level.is_some_and(f32::is_nan)) {
            return Err(CoderError::ValueOutOfRange {
                value: u8::try_from(control).unwrap_or(u8::MAX),
            });
        }
        let first = channel * MidiControl::COUNT as u16;
        for (control, level) in (first..).zip(levels) {
            if let Some(level) = level {
                self.controls.encode(control, &[level.clamp(0.0, 1.0)], &mut write)?;
            }
        }
        Ok(())
    }

    /// Reads the voxels of one burst: `note_voxels` of the notes area and `control_voxels` of the
    /// controls area. `notes` takes one strength per note column and `controls` one level per
    /// control, the channels one after another. `columns` is scratch with `scratch_columns`
    /// entries.
    ///
    /// Everything is made silent first and every flag in `changed` is set, also when the burst has
    /// no voxel at all, so a burst must come in one piece. For notes, a voxel outside the area is
    /// skipped, and so is a strength of 0 or less or one that is not finite; a strength divided
    /// by 255 is kept in 0 to 1 and the strongest wins. For controls, a strength of 0 is skipped
    /// and a negative one counts; a control without voxels is `None`.
    pub fn decode<'v, N, C>(
        &self,
        note_voxels: N,
        control_voxels: C,
        notes: &mut [f32],
        controls: &mut [Option<f32>],
        columns: &mut [Column],
        changed: &mut [bool],
    ) -> Result<(), CoderError>
    where
        N: Iterator<Item = &'v Voxel>,
        C: Iterator<Item = &'v Voxel> + Clone,
    {
        let (notes_total, controls_total) = (self.notes_total(), self.controls_total());
        require_len(notes.len(), notes_total)?;
        require_len(controls.len(), controls_total)?;
        require_len(changed.len(), usize::from(self.channels.get()))?;
        let notes = notes.get_mut(..notes_total).ok_or(CoderError::BadLayout)?;
        let controls = controls.get_mut(..controls_total).ok_or(CoderError::BadLayout)?;
        notes.fill(0.0);
        changed.iter_mut().take(usize::from(self.channels.get())).for_each(|flag| *flag = true);
        for voxel in note_voxels {
            let [x, y, z] = voxel.xyz();
            let strength = voxel.strength_value();
            if y != 0 || z != 0 || strength <= 0.0 || !strength.is_finite() {
                continue;
            }
            let Some(cell) = usize::try_from(x).ok().and_then(|index| notes.get_mut(index)) else {
                continue;
            };
            let strength = (strength / FULL_STRENGTH).clamp(0.0, 1.0);
            if strength > *cell {
                *cell = strength;
            }
        }
        self.controls.read_columns(control_voxels, columns)?;
        for (level, column) in controls.iter_mut().zip(columns.iter()) {
            *level = self.controls.read_value(core::slice::from_ref(column), 0);
        }
        Ok(())
    }
}
