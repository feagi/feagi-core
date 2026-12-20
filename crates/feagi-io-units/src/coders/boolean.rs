//! On and off values: one voxel per channel at its first column.

use core::num::NonZeroU16;

use super::{require_len, CoderError, SinkFull, Voxel};

/// The strength of the voxel of a channel that is on.
pub const STRENGTH_ON: f32 = 1.0;
/// The strength of the voxel of a channel that is off.
pub const STRENGTH_OFF: f32 = 0.0;

/// An area of on and off channels.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BooleanLayout {
    channels: NonZeroU16,
}

impl BooleanLayout {
    /// A unit's coder comes from `CheckedUnit::coder`, which fits it to the areas.
    pub const fn new(channels: NonZeroU16) -> Self {
        Self { channels }
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// The scratch columns a decode needs: none, a channel is read straight from its voxel.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// Writes the voxel of one channel: `(channel, 0, 0)`, strong for on and silent for off.
    pub fn encode(&self, channel: u16, on: bool, mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        let strength = if on { STRENGTH_ON } else { STRENGTH_OFF };
        write(Voxel::new(u32::from(channel), 0, 0, strength))?;
        Ok(())
    }

    /// Reads the voxels of one burst. A channel is on when `(channel, 0, 0)` fires with a strength other than 0, and off
    /// otherwise, so a silent burst switches every channel off. `on` and `changed` have one entry per channel, and
    /// `changed` is set for every channel in every burst. A burst must come in one piece.
    pub fn decode<'v>(&self, voxels: impl Iterator<Item = &'v Voxel>, on: &mut [bool], changed: &mut [bool]) -> Result<(), CoderError> {
        let channels = usize::from(self.channels.get());
        require_len(on.len(), channels)?;
        require_len(changed.len(), channels)?;
        let (on, changed) = (
            on.get_mut(..channels).ok_or(CoderError::BadLayout)?,
            changed.get_mut(..channels).ok_or(CoderError::BadLayout)?,
        );
        on.fill(false);
        changed.fill(true);
        for (x, z) in voxels.filter_map(Voxel::live_xz) {
            if let (0, Some(flag)) = (z, on.get_mut(x as usize)) {
                *flag = true;
            }
        }
        Ok(())
    }
}
