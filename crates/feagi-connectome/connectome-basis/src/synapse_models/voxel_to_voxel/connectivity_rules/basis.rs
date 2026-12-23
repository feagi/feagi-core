//! What the built-in rules that work on single voxels share

use core::ops::Range;

/// None if there are more than fit 64 bits
pub(super) fn voxel_count([x, y, z]: [u32; 3]) -> Option<u64> {
    (u64::from(x) * u64::from(y)).checked_mul(u64::from(z))
}

/// Every voxel of an area, along X first, then Y, then Z
pub(super) fn every_voxel([size_x, size_y, size_z]: [u32; 3]) -> impl Iterator<Item = [u32; 3]> {
    (0..size_z).flat_map(move |z| (0..size_y).flat_map(move |y| (0..size_x).map(move |x| [x, y, z])))
}

/// The voxel furthest along all axes. None if the area has no voxels
pub(super) fn last_voxel(size: [u32; 3]) -> Option<[u32; 3]> {
    let [x, y, z] = size.map(|length| length.checked_sub(1));
    Some([x?, y?, z?])
}

/// The box of only this voxel
pub(super) fn only([x, y, z]: [u32; 3]) -> [Range<u32>; 3] {
    [x..x + 1, y..y + 1, z..z + 1]
}
