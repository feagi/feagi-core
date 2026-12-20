//! What one voxel of a percentage area means, and which bin gives a value. For tools that look
//! at an area on a computer. Double precision is allowed here, because the old answers depend
//! on it; a chip program that does not call this module does not contain it.

use crate::coders::percentage::{half_power, Column, PercentageLayout};
use crate::coders::CoderError;
use crate::coding::Placement;

/// Whether the channel of a voxel in an area with several values per channel is worked out
/// as the old core does. It divides the column by the width of a channel times the number of
/// values (unsigned) or by 2 (signed), which names the wrong channel from the second value
/// on. `false` divides by the columns of a channel.
pub const KEEP_OLD_CHANNEL_FOR_SEVERAL_VALUES: bool = true;

/// What one voxel of a percentage area stands for.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VoxelMeaning {
    /// The channel the voxel is shown for
    pub channel: u32,
    /// The value in its own range: 0 to 1 unsigned, -1 to 1 signed
    pub value: f32,
    /// The value in percent
    pub percent: f32,
    /// The value from 0 to 1, with -1 at 0 for a signed value
    pub unit_interval: f32,
}

/// What the voxel at column `x` and depth `z` stands for when it is the only one that fires.
pub fn voxel_meaning(layout: &PercentageLayout, x: u32, z: u32) -> Result<VoxelMeaning, CoderError> {
    let columns = layout.columns_per_channel();
    let per_channel = if KEEP_OLD_CHANNEL_FOR_SEVERAL_VALUES {
        if layout.signed() {
            if columns >= 2 {
                2
            } else {
                columns * layout.values().count()
            }
        } else {
            columns * layout.values().count()
        }
    } else {
        columns
    };
    let channel = x / per_channel;
    if channel >= u32::from(layout.channels().get()) {
        return Err(CoderError::UnknownChannel { channel });
    }
    if z >= layout.depth() {
        return Err(CoderError::DepthOutOfRange { z, depth: layout.depth() });
    }
    let mut column = Column::default();
    column.add(layout.placement(), z);
    let depth = layout.depth();
    let value = if !layout.signed() {
        column.unsigned_value(layout.placement(), depth)
    } else if layout.sign_along_depth() {
        column.along_depth_value(depth)
    } else {
        let lobe = match layout.placement() {
            Placement::Linear => column.side_value(depth),
            Placement::Fractional => column.unsigned_value(Placement::Fractional, depth),
        };
        if x.is_multiple_of(2) {
            lobe
        } else {
            0.0 - lobe
        }
    };
    let unit_interval = if layout.signed() { (value + 1.0) / 2.0 } else { value };
    Ok(VoxelMeaning {
        channel,
        value,
        percent: value * 100.0,
        unit_interval,
    })
}

/// The bin whose value is nearest to `target`: the inverse of the decoder.
/// A signed value in two columns has no single bin.
pub fn bin_for_value(layout: &PercentageLayout, target: f64) -> Result<u32, CoderError> {
    let (low, high) = if layout.signed() { (-1.0, 1.0) } else { (0.0, 1.0) };
    if !(target.is_finite() && target >= low && target <= high) {
        return Err(CoderError::TargetOutOfRange);
    }
    let last = f64::from(layout.depth().saturating_sub(1));
    if layout.sign_along_depth() {
        return Ok(round_half_to_even((1.0 - target) / 2.0 * last));
    }
    if layout.signed() {
        return Err(CoderError::NoSingleBin);
    }
    match layout.placement() {
        Placement::Linear => Ok(round_half_to_even((1.0 - target) * last)),
        Placement::Fractional => {
            // The lower bin wins when two are equally near
            let (mut best, mut best_distance) = (0, f64::INFINITY);
            for z in 0..layout.depth() {
                let difference = f64::from(half_power(z.saturating_add(1))) - target;
                let distance = if difference < 0.0 { -difference } else { difference };
                if distance < best_distance {
                    best_distance = distance;
                    best = z;
                }
            }
            Ok(best)
        }
    }
}

/// Rounds a number that is not below 0 to the nearest whole number; a half goes to the even one.
fn round_half_to_even(x: f64) -> u32 {
    let whole = x as u64;
    let rest = x - whole as f64;
    let up = if rest > 0.5 {
        true
    } else if rest < 0.5 {
        false
    } else {
        whole % 2 == 1
    };
    u32::try_from(whole + u64::from(up)).unwrap_or(u32::MAX)
}
