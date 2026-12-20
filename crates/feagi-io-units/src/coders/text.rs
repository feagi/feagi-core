//! Text: one token per channel, as bits along Z. The value is the token plus 1, so that no bit
//! set means no token, and the largest bit sits at Z 0. A voxel is at `(channel, 0, z)`.

use core::num::{NonZeroU16, NonZeroU32};

use super::{require_len, CoderError, SinkFull, Voxel};

/// The most bits a token has: the bits of a `u32`.
pub const MAX_TEXT_DEPTH: u32 = u32::BITS;
/// The strength of the voxel of a bit that is set.
const STRENGTH_SET: f32 = 1.0;

/// An area of text channels.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TextLayout {
    channels: NonZeroU16,
    depth: NonZeroU32,
}

impl TextLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. The depth is 1 to 32.
    pub fn new(channels: NonZeroU16, depth: u32) -> Result<Self, CoderError> {
        let checked = NonZeroU32::new(depth).ok_or(CoderError::NoDepth)?;
        if depth > MAX_TEXT_DEPTH {
            return Err(CoderError::TooDeep {
                depth,
                largest: MAX_TEXT_DEPTH,
            });
        }
        Ok(Self { channels, depth: checked })
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn depth(&self) -> u32 {
        self.depth.get()
    }

    /// The scratch columns a decode needs: none, the tokens are written into the caller's buffer.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// The bit of Z `z` in the value: the largest bit is at Z 0.
    const fn bit(&self, z: u32) -> u32 {
        1 << (self.depth.get() - 1 - z)
    }

    /// The voxels of the token of one channel, one for each bit that is set. It is an error if the
    /// token is `u32::MAX`, or needs more bits than the depth has.
    pub fn encode(&self, channel: u16, token: u32, mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        let value = token.checked_add(1).ok_or(CoderError::TokenOutOfRange)?;
        if self.depth() < MAX_TEXT_DEPTH && value >= 1 << self.depth() {
            return Err(CoderError::TokenOutOfRange);
        }
        for z in 0..self.depth() {
            if value & self.bit(z) != 0 {
                write(Voxel::new(u32::from(channel), 0, z, STRENGTH_SET))?;
            }
        }
        Ok(())
    }

    /// Reads the voxels of one burst into the tokens of the channels. A strength above 0 sets
    /// its bit, anything else clears it, and a later voxel wins. A voxel outside the area is
    /// skipped. A channel with a voxel and no bit set has no token; a channel without voxels
    /// keeps its token.
    ///
    /// The first voxel that lands in a channel whose flag in `changed` is false starts its value
    /// from nothing and sets the flag. The flags are never cleared here: the caller clears them at
    /// the start of a burst, and may hand over one burst in several parts, so a channel is cleared
    /// once per burst.
    pub fn decode<'v>(&self, voxels: impl Iterator<Item = &'v Voxel>, tokens: &mut [Option<u32>], changed: &mut [bool]) -> Result<(), CoderError> {
        let channels = usize::from(self.channels.get());
        require_len(tokens.len(), channels)?;
        require_len(changed.len(), channels)?;
        for voxel in voxels {
            let [x, y, z] = voxel.xyz();
            if y != 0 || z >= self.depth() {
                continue;
            }
            let Ok(channel) = usize::try_from(x) else { continue };
            let (Some(token), Some(flag)) = (tokens.get_mut(channel), changed.get_mut(channel)) else {
                continue;
            };
            let mut value = if *flag { token.map_or(0, |kept| kept.saturating_add(1)) } else { 0 };
            *flag = true;
            if voxel.strength_value() > 0.0 {
                value |= self.bit(z);
            } else {
                value &= !self.bit(z);
            }
            *token = value.checked_sub(1);
        }
        Ok(())
    }
}
