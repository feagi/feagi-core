//! A link a memory area makes while a brain runs. The engine keeps the links of each source in a list
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use serde::{Deserialize, Serialize};

/// A link made while the brain runs: `N` counts neurons, `S` synapses, and `W` is the weight. 20 bytes with 32 bit indexes and `f32`
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")] // only the number types are written
pub struct LearnedLink<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    /// The neuron of the destination area
    pub destination: N,
    /// Its birth number, if the destination is a memory area. A running total, so 32 bits at every level
    pub destination_birth: u32,
    pub learning: SynapseLearning<W>,
    /// The next link of the same source, or of the free list
    next: S,
}

impl<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> LearnedLink<N, S, W> {
    /// The next link of the last link of a list
    pub const NO_NEXT: S = S::QUANT_MAX;

    /// A link that holds nothing and links nowhere
    pub const EMPTY: Self = Self {
        destination: N::QUANT_ZERO,
        destination_birth: 0,
        learning: SynapseLearning {
            weight: W::QUANT_ZERO,
            trace: W::QUANT_ZERO,
        },
        next: Self::NO_NEXT,
    };

    /// A new link, not in any list yet
    pub const fn new(destination: N, destination_birth: u32, learning: SynapseLearning<W>) -> Self {
        Self {
            destination,
            destination_birth,
            learning,
            next: Self::NO_NEXT,
        }
    }

    pub const fn next(&self) -> S {
        self.next
    }

    pub fn set_next(&mut self, next: S) {
        self.next = next;
    }
}
