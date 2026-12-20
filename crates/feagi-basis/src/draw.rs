/// A random looking number that is not drawn but worked out, from the numbers that say what it is for (such
/// as a seed, a burst and a neuron). The same ones always give the same number, on every platform and
/// whatever runs at the same time. Needs no source of random numbers, no state to keep and no memory.
///
/// Start with a seed, then add what sets this draw apart from all others. The order matters. Not for
/// anything that has to be secret!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw(u32);

// The numbers of the PCG hash (RXS-M-XS, 32 bit), as earlier FEAGI versions used them. All numbers here are
// part of every result: changing one wires the genomes that use the randomizer anew!
const PCG_MULTIPLIER: u32 = 747_796_405;
const PCG_INCREMENT: u32 = 2_891_336_453;
const PCG_OUTPUT_MULTIPLIER: u32 = 277_803_737;
/// Added before each number, so that a 0 changes the draw as well
const STEP: u32 = 0x9E37_79B9;
/// How many different numbers there are
const NUMBER_OF_DRAWS: f32 = 4_294_967_296.0;

impl Draw {
    pub const fn from_seed(seed: u64) -> Self {
        Self(pcg_hash(pcg_hash(low_half(seed)) ^ high_half(seed)))
    }

    /// Another draw for every value
    pub const fn with(self, value: u32) -> Self {
        Self(pcg_hash(self.0.wrapping_add(STEP) ^ value))
    }

    /// Another draw for every ID of 64 bits
    pub const fn with_id(self, id: u64) -> Self {
        self.with(low_half(id)).with(high_half(id))
    }

    /// Another draw for every position, such as that of a neuron in its area. The same as [`Self::with`] if it
    /// fits 32 bits
    pub const fn with_position(self, position: usize) -> Self {
        let position = position as u64;
        let draw = self.with(low_half(position));
        if high_half(position) == 0 { draw } else { draw.with(high_half(position)) }
    }

    /// From 0 to just below the given length, each as likely. Always 0 for a length of 0
    pub const fn below(self, length: usize) -> usize {
        // This is draw * length / 2^32, in halves so that it cannot overflow
        let (draw, length) = (self.0 as u64, length as u64);
        (draw * high_half(length) as u64 + ((draw * low_half(length) as u64) >> 32)) as usize
    }

    /// True with the given chance, from 0 (never) to 1 (always)
    pub fn happens(self, chance: f32) -> bool {
        // The highest draws round up to 1, so without the first part 1 would not be always
        chance >= 1.0 || (self.0 as f32 / NUMBER_OF_DRAWS) < chance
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Saved genomes are wired by these numbers, so they must never change
    #[test]
    fn draws_never_change() {
        assert_eq!(Draw::from_seed(0), Draw(817_759_070));
        assert_eq!(Draw::from_seed(u64::MAX - 1).with(7), Draw(2_970_023_819));
        assert_eq!(Draw::from_seed(1).with_id(0x0102_0304_0506_0708).with_position(9), Draw(2_056_679_925));
    }

    #[test]
    fn every_part_gives_another_draw() {
        let draw = Draw::from_seed(5);
        let others = [draw.with(0), draw.with(1), draw.with(0).with(1), draw.with(1).with(0), draw.with_id(2), draw.with_id(2 << 32), Draw::from_seed(5 + (1 << 32))];
        for (position, other) in others.iter().enumerate() {
            assert_ne!(*other, draw);
            assert!(!others[..position].contains(other), "{other:?}");
        }
    }

    /// Positions and lengths above 32 bits, which no area in a test can have
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn both_halves_of_positions_and_lengths_count() {
        let draw = Draw::from_seed(1);
        assert_eq!(draw.with_position(7), draw.with(7));
        assert_eq!(draw.with_position((3 << 32) + 7), draw.with(7).with(3));

        for length in [0, 1, 10, u32::MAX as usize, 1 << 32, (1 << 32) + 1, (1 << 40) + 12_345, usize::MAX] {
            for draw in [0, 1, 1 << 31, 0xDEAD_BEEF, u32::MAX] {
                let exact = (draw as u128 * length as u128) >> 32;
                assert_eq!(Draw(draw).below(length) as u128, exact, "{draw} onto {length}");
            }
        }
    }

    #[test]
    fn never_and_always_hold_for_every_draw() {
        for draw in [0, 1, u32::MAX / 2, u32::MAX - 1, u32::MAX] {
            assert!(!Draw(draw).happens(0.0) && !Draw(draw).happens(-1.0) && !Draw(draw).happens(f32::NAN), "{draw}");
            assert!(Draw(draw).happens(1.0) && Draw(draw).happens(2.0), "{draw}");
        }
    }

    /// Within 4 standard deviations of what independent draws would give, for what usually tells two draws
    /// apart: neighbouring neurons, bursts and areas, and seeds that are close to each other
    #[test]
    fn draws_happen_as_often_as_they_should_and_not_together() {
        const SIDE: u32 = 600;
        let of = |seed: u64, burst: u32, area: u64, neuron: u32| Draw::from_seed(seed).with(burst).with_id(area).with(neuron);
        let count = |happens: &dyn Fn(u32, u32) -> bool| (0..SIDE).flat_map(|burst| (0..SIDE).map(move |neuron| (burst, neuron))).filter(|(burst, neuron)| happens(*burst, *neuron)).count() as f64;
        let is_near = |counted: f64, chance: f64| {
            let draws = f64::from(SIDE * SIDE);
            (counted - draws * chance).abs() < 4.0 * (draws * chance * (1.0 - chance)).sqrt()
        };

        for chance in [0.02f32, 0.05, 0.25, 0.5, 0.9] {
            let counted = count(&|burst, neuron| of(1, burst, 2, neuron).happens(chance));
            assert!(is_near(counted, f64::from(chance)), "{counted} for a chance of {chance}");
        }
        // Of two independent draws, both or neither happen half of the time
        type DrawOf<'a> = &'a dyn Fn(u32, u32) -> Draw;
        let other: [(&str, DrawOf); 5] = [
            ("neuron", &|burst, neuron| of(1, burst, 2, neuron + 1)),
            ("burst", &|burst, neuron| of(1, burst + 1, 2, neuron)),
            ("area", &|burst, neuron| of(1, burst, 3, neuron)),
            ("seed", &|burst, neuron| of(2, burst, 2, neuron)),
            // What the burst index of the engine goes round after
            ("round of the burst index", &|burst, neuron| of(1, burst + 32_769, 2, neuron)),
        ];
        for (what, other) in other {
            let same = count(&|burst, neuron| of(1, burst, 2, neuron).happens(0.5) == other(burst, neuron).happens(0.5));
            assert!(is_near(same, 0.5), "{same} of {} alike with another {what}", SIDE * SIDE);
        }
    }
}
