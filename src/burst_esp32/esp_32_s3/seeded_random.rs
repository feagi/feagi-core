//! What is left to chance. The numbers have to be those of `burst-cpu`, or other neurons fire here than there

/// A number computed from a seed and what follows it (order matters): same on every platform, no state.
/// Not for anything secret!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeededRandom(u32);

// The numbers of the PCG hash (RXS-M-XS, 32 bit), as earlier FEAGI versions used them. All numbers here are
// part of every result: changing one changes what a run seed does!
const PCG_MULTIPLIER: u32 = 747_796_405;
const PCG_INCREMENT: u32 = 2_891_336_453;
const PCG_OUTPUT_MULTIPLIER: u32 = 277_803_737;
/// Added before each number, so that a 0 changes the result as well
const STEP: u32 = 0x9E37_79B9;
/// How many different numbers there are
const HOW_MANY: f32 = 4_294_967_296.0;

impl SeededRandom {
    pub const fn from_seed(seed: u64) -> Self {
        Self(pcg_hash(pcg_hash(low_half(seed)) ^ high_half(seed)))
    }

    /// Another number for every value
    pub const fn with(self, value: u32) -> Self {
        Self(pcg_hash(self.0.wrapping_add(STEP) ^ value))
    }

    /// Another number for every position, such as that of a neuron. The same as [`Self::with`] if it
    /// fits 32 bits
    pub const fn with_position(self, position: usize) -> Self {
        let position = position as u64;
        let random = self.with(low_half(position));
        if high_half(position) == 0 {
            random
        } else {
            random.with(high_half(position))
        }
    }

    /// True with the given chance, from 0 (never) to 1 (always)
    pub fn happens(self, chance: f32) -> bool {
        // The highest numbers round up to 1, so without the first part 1 would not be always
        chance >= 1.0 || (self.0 as f32 / HOW_MANY) < chance
    }
}

const fn pcg_hash(input: u32) -> u32 {
    let state = input.wrapping_mul(PCG_MULTIPLIER).wrapping_add(PCG_INCREMENT);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(PCG_OUTPUT_MULTIPLIER);
    (word >> 22) ^ word
}

const fn low_half(value: u64) -> u32 {
    value as u32
}

const fn high_half(value: u64) -> u32 {
    (value >> 32) as u32
}
