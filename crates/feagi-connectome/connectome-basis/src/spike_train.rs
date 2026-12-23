//! What a neuron did in its last bursts, as the engine keeps it for whoever asked. The newest burst first, and
//! never a burst index, so nothing that reads it has to know when burst indexes start over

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
}
