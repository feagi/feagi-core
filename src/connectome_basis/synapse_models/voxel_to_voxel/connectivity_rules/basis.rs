//! What the built-in rules that work on single voxels share

use core::ops::Range;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

/// The positions of a range, which a quantized type cannot be stepped through itself
pub(super) fn positions<N: QuantizedUnsignedIntegerTrait>(range: Range<N>) -> impl Iterator<Item = N> + Clone {
    (range.start.quant_to_u64_unchecked()..range.end.quant_to_u64_unchecked()).map(N::from_quantization_unchecked)
}

/// Every position along an axis of the given length
pub(super) fn positions_below<N: QuantizedUnsignedIntegerTrait>(length: N) -> impl Iterator<Item = N> + Clone {
    positions(N::QUANT_ZERO..length)
}

/// None if there are more than the count type holds
pub(super) fn voxel_count<N: QuantizedUnsignedIntegerTrait, C: QuantizedUnsignedIntegerTrait>(size: [N; 3]) -> Option<C> {
    let [x, y, z] = size.map(N::quant_to_u64_unchecked);
    C::try_from_quantization(x.checked_mul(y)?.checked_mul(z)?).ok()
}

/// Every voxel of an area, along X first, then Y, then Z
pub(super) fn every_voxel<N: QuantizedUnsignedIntegerTrait>([size_x, size_y, size_z]: [N; 3]) -> impl Iterator<Item = [N; 3]> {
    positions_below(size_z).flat_map(move |z| positions_below(size_y).flat_map(move |y| positions_below(size_x).map(move |x| [x, y, z])))
}

/// The voxel furthest along all axes. None if the area has no voxels
pub(super) fn last_voxel<N: QuantizedUnsignedIntegerTrait>(size: [N; 3]) -> Option<[N; 3]> {
    (!size.contains(&N::QUANT_ZERO)).then(|| size.map(|length| length - N::QUANT_ONE))
}

/// The box of only this voxel
pub(super) fn only<N: QuantizedUnsignedIntegerTrait>(voxel: [N; 3]) -> [Range<N>; 3] {
    voxel.map(|position| position..position + N::QUANT_ONE)
}
