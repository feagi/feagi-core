//! Helpers the memory tests share. Not a test of its own, because it is in a folder
#![allow(dead_code)]

use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::{MemoryArea, MemoryNeuronRemoved};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::MemoryCounters;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::PatternId;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryTrait;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::basis::prelude::QuantizedDecimalTrait;
use core::num::NonZeroU32;

// The second quantization
mod small;
#[allow(unused_imports)]
pub use small::Small;

// What tests of fingerprints and windows need too
mod stored;
// Each test uses its own few of them
#[allow(unused_imports)]
pub use stored::*;

/// The index quantization most tests use
pub type Fiq = FeagiIndexQuantizationLegacy;

/// The quantization most tests use
pub type Model = NMFeagiLegacyMemoryQuantStandard32Bit;
pub type MemoryNeuron = lifecycle::MemoryNeuron<Model>;
pub type MemorySettings = lifecycle::MemorySettings<Model>;

pub fn lifespan(bursts: u32) -> wrapped::Period<f32> {
    wrapped::Period::new(bursts as f32)
}

pub fn non_zero(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("a non-zero number")
}

pub fn settings(initial: u32, growth: u32, threshold: u32, most: Option<u32>, makes_room: bool) -> MemorySettings {
    settings_of::<Model>(initial, growth, threshold, most, makes_room)
}

/// `settings` for a quantization. The numbers must fit its lifespans, which is not checked
pub fn settings_of<NM: NMFeagiLegacyMemoryTrait>(
    initial: u32,
    growth: u32,
    threshold: u32,
    most: Option<u32>,
    makes_room: bool,
) -> lifecycle::MemorySettings<NM> {
    let lifespan = |bursts: u32| wrapped::Period::new(NM::Period::from_quantization(bursts as f32));
    lifecycle::MemorySettings {
        initial_lifespan: lifespan(non_zero(initial).get()),
        lifespan_growth: lifespan(growth),
        longterm_threshold: lifespan(non_zero(threshold).get()),
        most_neurons: most.map(<NM::NeuronCount as crate::basis::prelude::QuantizedUnsignedIntegerTrait>::from_quantization_unchecked),
        makes_room,
    }
}

/// The storage of one area, owned by the test, as the parts of `MemoryArea` borrow it
#[derive(Clone)]
pub struct AreaStorage<NM: NMFeagiLegacyMemoryTrait = Model> {
    pub neurons: Vec<lifecycle::MemoryNeuron<NM>>,
    pub table: Vec<u32>,
    pub short_term: Vec<u32>,
    pub counters: MemoryCounters<NM::NeuronCount>,
}

impl AreaStorage {
    pub fn new(slots: usize) -> Self {
        Self::of(slots)
    }
}

impl<NM: NMFeagiLegacyMemoryTrait> AreaStorage<NM> {
    pub fn of(slots: usize) -> Self {
        Self {
            neurons: vec![lifecycle::MemoryNeuron::default(); slots],
            table: vec![PatternIndex::<Fiq>::EMPTY; PatternIndex::<Fiq>::table_length(slots)],
            short_term: vec![0; slots],
            counters: MemoryCounters::default(),
        }
    }

    pub fn area(&mut self) -> MemoryArea<'_, Fiq, NM, [lifecycle::MemoryNeuron<NM>]> {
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
        self.counters.short_term_listed
    }

    /// The slot that holds `pattern`, found by walking the slots (not through the index, so it can check the index)
    pub fn slot_of(&self, pattern: PatternId) -> Option<u32> {
        self.neurons
            .iter()
            .position(|neuron| neuron.is_in_use() && neuron.pattern == pattern)
            .map(|slot| slot as u32)
    }

    /// The slot of the neuron with this birth number
    pub fn slot_of_birth(&self, birth_number: u32) -> Option<u32> {
        self.neurons
            .iter()
            .position(|neuron| neuron.is_in_use() && neuron.birth_number == birth_number)
            .map(|slot| slot as u32)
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
    let label = parts
        .next()
        .and_then(|part| part.strip_prefix('m'))
        .and_then(|n| n.parse().ok())
        .expect("label");
    let mut value = |name: &str| -> String {
        let part = parts.next().expect("a field");
        part.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
            .expect("the expected field")
            .to_string()
    };
    let long_term = value("long_term") == "true";
    let lifespan = value("lifespan").parse().expect("lifespan");
    let activations = value("activations").parse().expect("activations");
    OldMemoryLine {
        label,
        long_term,
        lifespan,
        activations,
    }
}

pub type Removed = MemoryNeuronRemoved<Fiq>;
