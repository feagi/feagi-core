//! Helpers the memory tests share. Not a test of its own, because it is in a folder
#![allow(dead_code)]

use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::{PatternId, SourceKey};

/// The key of the one source most tests use
pub const SOURCE_KEY: SourceKey = SourceKey::new(0x5EED_0001);

/// One burst of one source, from the neurons that fired
pub fn burst_of(tokens: &[u32]) -> BurstFingerprint {
    let mut fires = FiringFingerprint::default();
    for &token in tokens {
        fires.add(token.into());
    }
    let mut burst = BurstFingerprint::default();
    burst.add_source(SOURCE_KEY, fires);
    burst
}

/// The pattern of a window of depth 1 that saw these neurons fire. A way to get a `PatternId` for a number through the public parts only
pub fn pattern_of(tokens: &[u32]) -> PatternId {
    let mut ring = [0u64; 1];
    let mut position = PatternWindowPosition::default();
    PatternWindow::new(&mut ring, &mut position)
        .push(burst_of(tokens))
        .expect("a burst with fires gives a pattern")
}

/// A small, fixed generator (SplitMix64), so the tests need no crate for it and repeat exactly
pub struct TestRng(pub u64);

impl TestRng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `bound`
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}
