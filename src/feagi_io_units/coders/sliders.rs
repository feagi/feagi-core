//! Image enhancements: three sliders on channel 0, either set directly or nudged up and down.

use core::num::NonZeroU32;

use super::percentage::Column;
use super::{check_depth, require_len, CoderError, Voxel};
use crate::feagi_io_units::coding::{Frames, Placement};

/// Where a value starts before any voxel came.
const START_VALUE: f32 = 0.5;
/// The upper difference limit that comes with every new difference value.
const DIFFERENCE_UPPER: f32 = 1.0;
/// Scratch columns of an absolute area: difference, brightness, contrast.
const ABSOLUTE_COLUMNS: usize = 3;
/// Scratch columns of an incremental area: up and down for each slider.
const INCREMENTAL_COLUMNS: usize = 6;

const COMMANDED_DIFFERENCE: u8 = 1;
const COMMANDED_BRIGHTNESS: u8 = 2;
const COMMANDED_CONTRAST: u8 = 4;

/// What the decoder keeps of the sliders between bursts.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SlidersState {
    difference: f32,
    difference_upper: f32,
    brightness: f32,
    contrast: f32,
    commanded: u8,
}

impl SlidersState {
    pub const fn new() -> Self {
        Self {
            difference: START_VALUE,
            difference_upper: START_VALUE,
            brightness: START_VALUE,
            contrast: START_VALUE,
            commanded: 0,
        }
    }

    /// Sliders that stand at these values, each from 0 to 1. The error names the first one that isn't, by its place
    pub fn try_new(difference: f32, difference_upper: f32, brightness: f32, contrast: f32) -> Result<Self, CoderError> {
        let values = [difference, difference_upper, brightness, contrast];
        if let Some((value, _)) = (0u8..).zip(values).find(|(_, value)| !(0.0..=1.0).contains(value)) {
            return Err(CoderError::ValueOutOfRange { value });
        }
        Ok(Self {
            difference,
            difference_upper,
            brightness,
            contrast,
            commanded: 0,
        })
    }

    /// Voxels set or nudged the difference and its upper limit since the last [`Self::take`]
    pub const fn difference_commanded(&self) -> bool {
        self.commanded & COMMANDED_DIFFERENCE != 0
    }

    /// Voxels set or nudged the brightness since the last [`Self::take`]
    pub const fn brightness_commanded(&self) -> bool {
        self.commanded & COMMANDED_BRIGHTNESS != 0
    }

    /// Voxels set or nudged the contrast since the last [`Self::take`]
    pub const fn contrast_commanded(&self) -> bool {
        self.commanded & COMMANDED_CONTRAST != 0
    }

    /// A copy with what was commanded, which these sliders then forget. The values stay
    pub fn take(&mut self) -> Self {
        let taken = *self;
        self.commanded = 0;
        taken
    }

    pub const fn difference(&self) -> f32 {
        self.difference
    }

    /// The upper limit of the difference, which any new difference value sets to 1.
    pub const fn difference_upper(&self) -> f32 {
        self.difference_upper
    }

    pub const fn brightness(&self) -> f32 {
        self.brightness
    }

    pub const fn contrast(&self) -> f32 {
        self.contrast
    }
}

impl Default for SlidersState {
    fn default() -> Self {
        Self::new()
    }
}

/// The columns of an area of sliders with these frames.
pub(in crate::feagi_io_units) const fn columns_of(frames: Frames) -> usize {
    match frames {
        Frames::Absolute => ABSOLUTE_COLUMNS,
        Frames::Incremental => INCREMENTAL_COLUMNS,
    }
}

/// An area of image sliders.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SlidersLayout {
    placement: Placement,
    frames: Frames,
    depth: NonZeroU32,
}

impl SlidersLayout {
    /// A unit's coder comes from `CheckedUnit::coder`.
    pub fn new(placement: Placement, frames: Frames, depth: u32) -> Result<Self, CoderError> {
        Ok(Self {
            placement,
            frames,
            depth: check_depth(depth)?,
        })
    }

    /// The scratch columns a decode needs: three for an absolute area, six for an incremental one.
    pub const fn scratch_columns(&self) -> usize {
        columns_of(self.frames)
    }

    /// Reads the voxels of one burst and updates the sliders. Returns whether any voxel fired.
    pub fn decode<'v>(&self, voxels: impl Iterator<Item = &'v Voxel>, scratch: &mut [Column], state: &mut SlidersState) -> Result<bool, CoderError> {
        let width = self.scratch_columns();
        require_len(scratch.len(), width)?;
        let scratch = scratch.get_mut(..width).ok_or(CoderError::BadLayout)?;
        scratch.iter_mut().for_each(Column::clear);
        for (x, z) in voxels.filter_map(Voxel::live_xz) {
            if z < self.depth.get() {
                if let Some(column) = scratch.get_mut(x as usize) {
                    column.add(self.placement, z);
                }
            }
        }
        if !scratch.iter().any(Column::has_voxels) {
            return Ok(false);
        }
        let read = |index: usize| {
            scratch
                .get(index)
                .filter(|column| column.has_voxels())
                .map(|column| column.unsigned_value(self.placement, self.depth.get()))
        };
        match self.frames {
            Frames::Absolute => {
                if let Some(value) = read(0) {
                    state.difference = value.clamp(0.0, 1.0);
                    state.difference_upper = DIFFERENCE_UPPER;
                    state.commanded |= COMMANDED_DIFFERENCE;
                }
                if let Some(value) = read(1) {
                    state.brightness = value.clamp(0.0, 1.0);
                    state.commanded |= COMMANDED_BRIGHTNESS;
                }
                if let Some(value) = read(2) {
                    state.contrast = value.clamp(0.0, 1.0);
                    state.commanded |= COMMANDED_CONTRAST;
                }
            }
            Frames::Incremental => {
                let nudge = |slot: usize, current: f32| -> Option<f32> {
                    let (up, down) = (read(slot * 2), read(slot * 2 + 1));
                    if up.is_none() && down.is_none() {
                        return None;
                    }
                    Some((current + (up.unwrap_or(0.0) - down.unwrap_or(0.0))).clamp(0.0, 1.0))
                };
                let (difference, brightness, contrast) = (nudge(0, state.difference), nudge(1, state.brightness), nudge(2, state.contrast));
                if let Some(value) = difference {
                    state.difference = value;
                    state.difference_upper = DIFFERENCE_UPPER;
                    state.commanded |= COMMANDED_DIFFERENCE;
                }
                if let Some(value) = brightness {
                    state.brightness = value;
                    state.commanded |= COMMANDED_BRIGHTNESS;
                }
                if let Some(value) = contrast {
                    state.contrast = value;
                    state.commanded |= COMMANDED_CONTRAST;
                }
            }
        }
        Ok(true)
    }
}
