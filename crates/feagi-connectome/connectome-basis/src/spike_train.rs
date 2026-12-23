//! What a neuron did in its last bursts, as the engine keeps it for whoever asked. The newest burst first, and
//! never a burst index, so nothing that reads it has to know when burst indexes start over

use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

/// Bursts per word of a spike train
pub const BURSTS_PER_WORD: u32 = u32::BITS;

/// The last bursts of one neuron: bit 0 of the first word is the burst that ran last, bit 31 the burst 31
/// before it, and bit 0 of the next word the one before that. Bursts further back than its words reach
/// count as silent
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpikeTrain<'a> {
    words: &'a [u32],
}

impl<'a> SpikeTrain<'a> {
    pub const fn new(words: &'a [u32]) -> Self {
        Self { words }
    }

    /// Its words, the newest bursts first
    pub const fn words(&self) -> &'a [u32] {
        self.words
    }

    /// How many bursts it reaches back
    pub const fn bursts(&self) -> u32 {
        let words = self.words.len();
        // More words than 32 bits count bursts are counted as the most
        if words > (u32::MAX / BURSTS_PER_WORD) as usize {
            u32::MAX
        } else {
            words as u32 * BURSTS_PER_WORD
        }
    }

    /// If the neuron fired that many bursts before the newest one, 0 being the newest
    pub fn fired_ago(&self, bursts: u32) -> bool {
        self.words.get((bursts / BURSTS_PER_WORD) as usize).is_some_and(|word| word >> (bursts % BURSTS_PER_WORD) & 1 == 1)
    }

    /// If the neuron fired in any of the last `window` bursts, the newest one included. Only those bursts
    /// count, not all that the train holds
    pub fn fired_within(&self, window: u32) -> bool {
        debug_assert!(window <= self.bursts(), "a train is kept for as far back as anyone asked");
        let whole = window / BURSTS_PER_WORD;
        let rest = window % BURSTS_PER_WORD;
        self.words.iter().take(whole as usize).any(|word| *word != 0)
            || (rest > 0 && self.words.get(whole as usize).is_some_and(|word| word & ((1u32 << rest) - 1) != 0))
    }

    /// How many times in a row the neuron fired exactly `spacing` bursts apart, seen from the burst after the newest
    /// one: it looks `spacing` bursts back from there, counts one if the neuron fired then, and looks another
    /// `spacing` bursts back. Stops at the first gap, or at `at_most`. A fire closer than `spacing` bursts is never
    /// where it starts, so a run that ended long ago doesn't count. `spacing` is at least 1
    pub fn fires_in_a_row<P: QuantizedDecimalTrait, C: QuantizedUnsignedIntegerTrait>(&self, spacing: P, at_most: C) -> C {
        // A whole number of bursts, and no train reaches further than 32 bits count
        let spacing = spacing.quant_to_f32() as u32;
        let at_most = u32::try_from(at_most.quant_to_u64_unchecked()).unwrap_or(u32::MAX);
        debug_assert!(spacing >= 1, "fires are at least one burst apart");
        debug_assert!(u64::from(spacing) * u64::from(at_most) <= u64::from(self.bursts()), "a train is kept for as far back as anyone asked");
        if spacing == 1 {
            // Fires in every burst: the ones at the start of the words, word after word
            let mut count = 0;
            for word in self.words {
                count += word.trailing_ones();
                if *word != u32::MAX || count >= at_most {
                    break;
                }
            }
            return C::from_quantization_unchecked(count.min(at_most));
        }
        let mut fires = 0;
        while fires < at_most && self.fired_ago((fires + 1).saturating_mul(spacing) - 1) {
            fires += 1;
        }
        C::from_quantization_unchecked(fires)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The neuron fired 0, 31, 32, 33 and 70 bursts ago
    const WORDS: [u32; 3] = [1 | 1 << 31, 0b11, 1 << 6];

    #[test]
    fn bursts_are_found_by_how_long_ago_they_were() {
        let train = SpikeTrain::new(&WORDS);
        let fired: Vec<u32> = (0..100).filter(|bursts| train.fired_ago(*bursts)).collect();
        assert_eq!(fired, [0, 31, 32, 33, 70]);
        assert_eq!(train.bursts(), 96);
    }

    /// Windows that end right before, on and after each fire, and at the edges of words
    #[test]
    fn a_window_holds_exactly_its_own_bursts() {
        let words = [0, 0b10, 1 << 6];
        let train = SpikeTrain::new(&words);
        for window in 0..=96 {
            assert_eq!(train.fired_within(window), window > 33, "window {window}");
        }
        let train = SpikeTrain::new(&WORDS[2..]);
        assert!(!train.fired_within(6) && train.fired_within(7));
    }

    /// Against a plain list of fires: runs of every length up to 3 words, with every spacing up to 5 and a fire
    /// in the gap after the run or none, counted up to every limit
    #[test]
    fn fires_in_a_row_are_counted_from_exactly_one_spacing_back() {
        for spacing in 1..=5 {
            for run in 0..=96 / spacing {
                for stray in [None, Some(0), Some(spacing / 2)] {
                    let mut words = [0u32; 3];
                    let mut set = |ago: u32| {
                        if ago < 96 {
                            words[(ago / 32) as usize] |= 1 << (ago % 32);
                        }
                    };
                    (1..=run).for_each(|fire| set(fire * spacing - 1));
                    // A fire after the gap that ends the run, or one closer than the spacing
                    set((run + 1) * spacing);
                    if let Some(ago) = stray.filter(|ago| *ago + 1 < spacing) {
                        set(ago);
                    }
                    let train = SpikeTrain::new(&words);
                    for at_most in 0..=96 / spacing {
                        assert_eq!(
                            train.fires_in_a_row(spacing as f32, at_most as u32),
                            run.min(at_most) as u32,
                            "spacing {spacing}, run {run}, at most {at_most}"
                        );
                    }
                }
            }
        }
    }

    /// A run that ended before the burst just gone doesn't count, even if it was long
    #[test]
    fn an_old_run_doesnt_count() {
        let words = [!0b11u32, u32::MAX];
        assert_eq!(SpikeTrain::new(&words).fires_in_a_row(1.0f32, 64u32), 0);
        assert_eq!(SpikeTrain::new(&words).fires_in_a_row(2.0f32, 32u32), 0);
    }
}
