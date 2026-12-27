//! What pictures and grids share: where the block of a channel starts, and how the voxels of a
//! burst are written into the blocks of all channels.

use core::num::{NonZeroU16, NonZeroU32};

use super::{require_len, CoderError, Voxel};

/// The column where the block of a channel starts, or an error when the channel is not in the layout.
pub(in crate::feagi_io_units) fn first_x(channels: NonZeroU16, width: NonZeroU32, channel: u16) -> Result<u32, CoderError> {
    if channel >= channels.get() {
        return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
    }
    Ok(u32::from(channel) * width.get())
}

/// Reads one burst of voxels into channel blocks of `block_len`; `slot` gives place and value, or `None` to skip. Outside voxels are skipped,
/// later voxels win; clearing and `changed` as in `PictureLayout::decode`.
pub(in crate::feagi_io_units) fn decode_blocks<'v, T: Copy + Default>(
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
