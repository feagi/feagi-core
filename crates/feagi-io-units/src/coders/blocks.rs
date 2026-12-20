//! What pictures and grids share: where the block of a channel starts, and how the voxels of a
//! burst are written into the blocks of all channels.

use core::num::{NonZeroU16, NonZeroU32};

use super::{require_len, CoderError, Voxel};

/// The column where the block of a channel starts, or an error when the channel is not in the layout.
pub(crate) fn first_x(channels: NonZeroU16, width: NonZeroU32, channel: u16) -> Result<u32, CoderError> {
    if channel >= channels.get() {
        return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
    }
    Ok(u32::from(channel) * width.get())
}

/// Reads the voxels of one burst into the blocks of the channels, one after another in `blocks`
/// (each `block_len` long). `slot` gets the column inside the channel, Y, Z and the strength of a
/// voxel, and gives the place in the block and the value to write there, or `None` to skip the
/// voxel. A voxel outside the columns of all channels is skipped too. A later voxel wins.
///
/// Clearing and the `changed` flags work as described at `PictureLayout::decode`.
pub(crate) fn decode_blocks<'v, T: Copy + Default>(
    voxels: impl Iterator<Item = &'v Voxel>,
    blocks: &mut [T],
    block_len: usize,
    channels: NonZeroU16,
    width: NonZeroU32,
    changed: &mut [bool],
    mut slot: impl FnMut(u32, u32, u32, f32) -> Option<(usize, T)>,
) -> Result<(), CoderError> {
    require_len(changed.len(), usize::from(channels.get()))?;
    let whole_width = u32::from(channels.get()).saturating_mul(width.get());
    for voxel in voxels {
        let [x, y, z] = voxel.xyz();
        if x >= whole_width {
            continue;
        }
        let (channel, column) = ((x / width) as usize, x % width);
        let Some((index, value)) = slot(column, y, z, voxel.strength_value()) else {
            continue;
        };
        let Some(block) = channel
            .checked_mul(block_len)
            .and_then(|first| blocks.get_mut(first..first.checked_add(block_len)?))
        else {
            continue;
        };
        if let Some(flag) = changed.get_mut(channel) {
            if !*flag {
                block.fill(T::default());
                *flag = true;
            }
        }
        if let Some(cell) = block.get_mut(index) {
            *cell = value;
        }
    }
    Ok(())
}
