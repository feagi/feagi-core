//! Image enhancements: three sliders on channel 0, either set directly or nudged up and down.

use core::num::NonZeroU32;

use super::percentage::Column;
use super::{check_depth, require_len, CoderError, Voxel};
use crate::coding::{Frames, Placement};

/// Where a value starts before any voxel came.
const START_VALUE: f32 = 0.5;
/// The upper difference limit that comes with every new difference value.
const DIFFERENCE_UPPER: f32 = 1.0;
/// Scratch columns of an absolute area: difference, brightness, contrast.
const ABSOLUTE_COLUMNS: usize = 3;
/// Scratch columns of an incremental area: up and down for each slider.
const INCREMENTAL_COLUMNS: usize = 6;

/// What the decoder keeps of the sliders between bursts.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SlidersState {
    difference: f32,
    difference_upper: f32,
    brightness: f32,
    contrast: f32,
}

impl SlidersState {
    pub const fn new() -> Self {
        Self {
            difference: START_VALUE,
            difference_upper: START_VALUE,
            brightness: START_VALUE,
            contrast: START_VALUE,
        }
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
pub(crate) const fn columns_of(frames: Frames) -> usize {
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
                }
                if let Some(value) = read(1) {
                    state.brightness = value.clamp(0.0, 1.0);
                }
                if let Some(value) = read(2) {
                    state.contrast = value.clamp(0.0, 1.0);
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
                }
                if let Some(value) = brightness {
                    state.brightness = value;
                }
                if let Some(value) = contrast {
                    state.contrast = value;
                }
            }
        }
        Ok(true)
    }
}
