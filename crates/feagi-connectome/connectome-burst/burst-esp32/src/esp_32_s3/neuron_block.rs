//! The neurons of a cortical area in blocks, and one bit per neuron for what happened to them

use core::ops::{BitAnd, BitOr, BitOrAssign, Not, Range};

/// How many neurons a block has. Only the last one of an area can have fewer
pub const NEURONS_PER_BLOCK: usize = u32::BITS as usize;

/// One bit for each neuron of a block, the first neuron in the lowest bit
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
#[repr(transparent)]
pub struct NeuronMask(u32);

impl NeuronMask {
    pub const NONE: Self = Self(0);

    /// The first neurons of a block, or all of it if there are more
    pub const fn first(neurons: usize) -> Self {
        if neurons >= NEURONS_PER_BLOCK {
            Self(u32::MAX)
        } else {
            Self((1 << neurons) - 1)
        }
    }

    /// Those of up to a block of items that `is_in` is true for. It is asked for every item and in order, and may change them
    #[inline(always)]
    pub fn of<T>(items: impl Iterator<Item = T>, mut is_in: impl FnMut(T) -> bool) -> Self {
        let mut bits = 0;
        for (neuron, item) in items.take(NEURONS_PER_BLOCK).enumerate() {
            bits |= u32::from(is_in(item)) << neuron;
        }
        Self(bits)
    }

    #[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
    pub(super) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    #[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
    pub(super) const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, neuron: usize) -> bool {
        neuron < NEURONS_PER_BLOCK && self.0 >> neuron & 1 == 1
    }

    /// Sets the bit of a neuron of the block
    #[inline(always)]
    pub fn insert(&mut self, neuron: usize) {
        debug_assert!(neuron < NEURONS_PER_BLOCK);
        self.0 |= 1 << neuron;
    }

    /// Those of the mask that `is_in` is true for
    #[inline(always)]
    pub fn only(self, mut is_in: impl FnMut(usize) -> bool) -> Self {
        let mut mask = Self::NONE;
        for neuron in self.neurons() {
            mask.0 |= u32::from(is_in(neuron)) << neuron;
        }
        mask
    }

    /// The neurons whose bit is set, from the first to the last
    pub fn neurons(self) -> impl Iterator<Item = usize> {
        let mut left = self.0;
        core::iter::from_fn(move || {
            if left == 0 {
                return None;
            }
            let neuron = lowest_bit(left);
            left &= left - 1;
            Some(neuron as usize)
        })
    }
}

impl BitAnd for NeuronMask {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl BitOr for NeuronMask {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for NeuronMask {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Also sets the bits behind the last neuron of a block that isn't full, so combine it with one that hasn't got them
impl Not for NeuronMask {
    type Output = Self;
    fn not(self) -> Self {
        Self(!self.0)
    }
}

/// Where the lowest bit is that is set. `bits` must not be 0. The chip has an instruction for it that Rust doesn't use there, so
/// `trailing_zeros` takes about 25
#[inline(always)]
pub(super) fn lowest_bit(bits: u32) -> u32 {
    debug_assert!(bits != 0);
    #[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
    return super::vector_instructions::lowest_bit(bits);
    #[cfg(not(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa")))]
    bits.trailing_zeros()
}

/// Sets the bit of one neuron of an area, given one mask per block of it
#[inline(always)]
pub fn mark_neuron(area: &mut [NeuronMask], neuron: usize) {
    area[neuron / NEURONS_PER_BLOCK].insert(neuron % NEURONS_PER_BLOCK);
}

/// Sets the bits of neurons in a row of an area, given one mask per block of it
pub fn mark_neurons(area: &mut [NeuronMask], neurons: Range<usize>) {
    let mut start = neurons.start;
    while start < neurons.end {
        let block = start / NEURONS_PER_BLOCK;
        let block_start = block * NEURONS_PER_BLOCK;
        let end = neurons.end.min(block_start + NEURONS_PER_BLOCK);
        area[block] |= NeuronMask::first(end - block_start) & !NeuronMask::first(start - block_start);
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_gives_back_the_neurons_it_was_made_of() {
        for length in 0..=NEURONS_PER_BLOCK {
            let mask = NeuronMask::of(0..length, |neuron| neuron % 3 != 1);
            assert!(mask.neurons().eq((0..length).filter(|neuron| neuron % 3 != 1)), "{length}");
            assert!(
                (0..40).all(|neuron| mask.contains(neuron) == (neuron < length && neuron % 3 != 1)),
                "{length}"
            );
            assert!(NeuronMask::first(length).neurons().eq(0..length), "{length}");
            assert_eq!(NeuronMask::first(length).only(|neuron| neuron % 3 != 1), mask, "{length}");
        }
    }

    /// Every range within 3 blocks, against marking its neurons one by one
    #[test]
    fn neurons_in_a_row_are_marked_like_single_ones() {
        const NEURONS: usize = 3 * NEURONS_PER_BLOCK;
        for start in 0..=NEURONS {
            for end in start..=NEURONS {
                let (mut in_a_row, mut one_by_one) = ([NeuronMask::NONE; 3], [NeuronMask::NONE; 3]);
                mark_neurons(&mut in_a_row, start..end);
                (start..end).for_each(|neuron| mark_neuron(&mut one_by_one, neuron));
                assert_eq!(in_a_row, one_by_one, "{start}..{end}");
            }
        }
    }
}
