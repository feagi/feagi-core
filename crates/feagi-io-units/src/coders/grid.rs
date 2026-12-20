//! Grids: values on a lattice, X slowest, then Y, then Z. A value sits at
//! `(channel * width + x, y, z)` and fires with its size, from -1 to 1.

use core::num::{NonZeroU16, NonZeroU32};

use super::blocks::{decode_blocks, first_x};
use super::{check_depth, require_len, CoderError, SinkFull, Voxel};

/// Values this small or smaller are left out when a grid is written: they are noise.
const SMALLEST_WRITTEN: f32 = 0.0001;

/// An area of grids side by side, one per channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GridLayout {
    channels: NonZeroU16,
    width: NonZeroU32,
    height: NonZeroU32,
    depth: NonZeroU32,
}

impl GridLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. The voxels of all channels must fit in 32 bits.
    pub fn new(channels: NonZeroU16, width: u32, height: u32, depth: u32) -> Result<Self, CoderError> {
        let layout = Self {
            channels,
            width: NonZeroU32::new(width).ok_or(CoderError::BadLayout)?,
            height: NonZeroU32::new(height).ok_or(CoderError::BadLayout)?,
            depth: check_depth(depth)?,
        };
        u32::from(channels.get())
            .checked_mul(width)
            .and_then(|voxels| voxels.checked_mul(height))
            .and_then(|voxels| voxels.checked_mul(depth))
            .ok_or(CoderError::AreaTooLarge)?;
        Ok(layout)
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn width(&self) -> u32 {
        self.width.get()
    }

    pub const fn height(&self) -> u32 {
        self.height.get()
    }

    pub const fn depth(&self) -> u32 {
        self.depth.get()
    }

    /// The scratch columns a decode needs: none, the grids are written into the caller's buffer.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// The values of one grid: width times height times depth.
    pub const fn values(&self) -> usize {
        (self.width.get() * self.height.get() * self.depth.get()) as usize
    }

    /// The values of the grids of all channels, which `decode` needs.
    pub const fn values_total(&self) -> usize {
        self.values() * self.channels.get() as usize
    }

    /// The voxels of one channel's grid, in the order of its values: X slowest, then Y, then Z.
    /// Every value above the smallest is written, with its strength kept in -1 to 1; not-a-number
    /// is left out. The grid must have exactly the values of the layout.
    pub fn encode(&self, channel: u16, grid: &[f32], mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        let first_x = first_x(self.channels, self.width, channel)?;
        if grid.len() != self.values() {
            return Err(CoderError::WrongGridLength {
                expected: u32::try_from(self.values()).unwrap_or(u32::MAX),
                got: u32::try_from(grid.len()).unwrap_or(u32::MAX),
            });
        }
        let places = (0..self.width()).flat_map(|x| (0..self.height()).flat_map(move |y| (0..self.depth()).map(move |z| (x, y, z))));
        for ((x, y, z), value) in places.zip(grid) {
            if value.abs() > SMALLEST_WRITTEN {
                write(Voxel::new(first_x + x, y, z, value.clamp(-1.0, 1.0)))?;
            }
        }
        Ok(())
    }

    /// Reads the voxels of one burst into the grids of the channels, one after another in `grids`.
    /// A voxel outside the area is skipped; a strength of 0 is not, and strengths are kept in -1
    /// to 1. A later voxel wins. Clearing and the `changed` flags are as for `PictureLayout::decode`.
    pub fn decode<'v>(&self, voxels: impl Iterator<Item = &'v Voxel>, grids: &mut [f32], changed: &mut [bool]) -> Result<(), CoderError> {
        require_len(grids.len(), self.values_total())?;
        let grids = grids.get_mut(..self.values_total()).ok_or(CoderError::BadLayout)?;
        let (height, depth) = (self.height(), self.depth());
        decode_blocks(
            voxels,
            grids,
            self.values(),
            self.channels,
            self.width,
            changed,
            |column, y, z, strength| {
                if y >= height || z >= depth {
                    return None;
                }
                let index = usize::try_from((column * height + y) * depth + z).ok()?;
                Some((index, strength.clamp(-1.0, 1.0)))
            },
        )
    }
}
