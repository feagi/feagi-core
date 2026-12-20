//! What a neuron did in its last bursts, as the engine keeps it for whoever asked. The newest burst first, and
//! never a burst index, so nothing that reads it has to know when burst indexes start over

/// Bursts per word of a spike train
pub const BURSTS_PER_WORD: usize = u32::BITS as usize;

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
    pub const fn bursts(&self) -> usize {
        self.words.len() * BURSTS_PER_WORD
    }

    /// If the neuron fired that many bursts before the newest one, 0 being the newest
    pub fn fired_ago(&self, bursts: usize) -> bool {
        self.words.get(bursts / BURSTS_PER_WORD).is_some_and(|word| word >> (bursts % BURSTS_PER_WORD) & 1 == 1)
    }

    /// If the neuron fired in any of the last `window` bursts, the newest one included. Only those bursts
    /// count, not all that the train holds
    pub fn fired_within(&self, window: usize) -> bool {
        debug_assert!(window <= self.bursts(), "a train is kept for as far back as anyone asked");
        let whole = window / BURSTS_PER_WORD;
        let rest = window % BURSTS_PER_WORD;
        self.words.iter().take(whole).any(|word| *word != 0)
            || (rest > 0 && self.words.get(whole).is_some_and(|word| word & ((1u32 << rest) - 1) != 0))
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
        let fired: Vec<usize> = (0..100).filter(|bursts| train.fired_ago(*bursts)).collect();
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
}
