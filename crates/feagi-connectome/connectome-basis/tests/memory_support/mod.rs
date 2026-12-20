//! Helpers the memory tests share. Not a test of its own, because it is in a folder
#![allow(dead_code)]

use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{
    MemoryArea, MemoryCounters, MemoryNeuron, MemoryNeuronRemoved, MemorySettings,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{
    BurstFingerprint, FiringFingerprint, PatternId, PatternWindow, PatternWindowPosition, SourceKey,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use core::num::NonZeroU32;

/// The key of the one source most tests use
pub const SOURCE_KEY: SourceKey = SourceKey::new(0x5EED_0001);

/// One burst of one source, from the neurons that fired
pub fn burst_of(tokens: &[u32]) -> BurstFingerprint {
    let mut fires = FiringFingerprint::default();
    for &token in tokens {
        fires.add(token);
    }
    let mut burst = BurstFingerprint::default();
    burst.add_source(SOURCE_KEY, fires);
    burst
}

/// The pattern of a window of depth 1 that saw these neurons fire. A way to get a `PatternId` for a number through the public parts only
pub fn pattern_of(tokens: &[u32]) -> PatternId {
    let mut ring = [0u64; 1];
    let mut position = PatternWindowPosition::default();
    PatternWindow::new(&mut ring, &mut position).push(burst_of(tokens)).expect("a burst with fires gives a pattern")
}

pub fn non_zero(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("a non-zero number")
}

pub fn settings(initial: u32, growth: u32, threshold: u32, most: Option<u32>, makes_room: bool) -> MemorySettings {
    MemorySettings {
        initial_lifespan: non_zero(initial),
        lifespan_growth: growth,
        longterm_threshold: non_zero(threshold),
        most_neurons: most.map(non_zero),
        makes_room,
    }
}

/// The storage of one area, owned by the test, as the parts of `MemoryArea` borrow it
#[derive(Clone)]
pub struct AreaStorage {
    pub neurons: Vec<MemoryNeuron>,
    pub table: Vec<u32>,
    pub short_term: Vec<u32>,
    pub counters: MemoryCounters,
}

impl AreaStorage {
    pub fn new(slots: usize) -> Self {
        Self {
            neurons: vec![MemoryNeuron::default(); slots],
            table: vec![PatternIndex::EMPTY; PatternIndex::table_length(slots)],
            short_term: vec![0; slots],
            counters: MemoryCounters::default(),
        }
    }

    pub fn area(&mut self) -> MemoryArea<'_, [MemoryNeuron]> {
        MemoryArea::new(
            &mut self.neurons[..],
            PatternIndex::new(&mut self.table).expect("a power of two"),
            &mut self.short_term,
            &mut self.counters,
        )
        .expect("the storage fits")
    }

    /// How many short-term slots the area lists
    pub fn short_term_listed_count(&self) -> u32 {
        self.counters.short_term_listed()
    }

    /// The slot that holds `pattern`, found by walking the slots (not through the index, so it can check the index)
    pub fn slot_of(&self, pattern: PatternId) -> Option<u32> {
        self.neurons.iter().position(|neuron| neuron.is_in_use() && neuron.pattern() == pattern).map(|slot| slot as u32)
    }

    /// The slot of the neuron with this birth number
    pub fn slot_of_birth(&self, birth_number: u32) -> Option<u32> {
        self.neurons.iter().position(|neuron| neuron.is_in_use() && neuron.birth_number() == birth_number).map(|slot| slot as u32)
    }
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

/// The strings of the old trace files, like `m1 long_term=false lifespan=4 activations=1`, as numbers
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OldMemoryLine {
    pub label: u32,
    pub long_term: bool,
    pub lifespan: u32,
    pub activations: u32,
}

pub fn parse_old_memory_line(line: &str) -> OldMemoryLine {
    let mut parts = line.split(' ');
    let label = parts.next().and_then(|part| part.strip_prefix('m')).and_then(|n| n.parse().ok()).expect("label");
    let mut value = |name: &str| -> String {
        let part = parts.next().expect("a field");
        part.strip_prefix(name).and_then(|rest| rest.strip_prefix('=')).expect("the expected field").to_string()
    };
    let long_term = value("long_term") == "true";
    let lifespan = value("lifespan").parse().expect("lifespan");
    let activations = value("activations").parse().expect("activations");
    OldMemoryLine { label, long_term, lifespan, activations }
}

pub type Removed = MemoryNeuronRemoved;
