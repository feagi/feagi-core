//! A link a memory area makes while a brain runs. The engine keeps the links of each source in a list
use crate::synapse_models::plasticity::SynapseLearning;
use serde::{Deserialize, Serialize};

/// The next link of the last link of a list
pub const NO_NEXT_LINK: u32 = u32::MAX;

/// A link made while the brain runs. 20 bytes
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LearnedLink {
    /// The neuron of the destination area
    pub destination: u32,
    /// Its birth number, if the destination is a memory area
    pub destination_birth: u32,
    pub learning: SynapseLearning<f32>,
    /// The next link of the same source, or of the free list
    next: u32,
}

impl LearnedLink {
    /// A link that holds nothing and links nowhere
    pub const EMPTY: Self = Self {
        destination: 0,
        destination_birth: 0,
        learning: SynapseLearning { weight: 0.0, trace: 0.0 },
        next: NO_NEXT_LINK,
    };

    /// A new link, not in any list yet
    pub const fn new(destination: u32, destination_birth: u32, learning: SynapseLearning<f32>) -> Self {
        Self {
            destination,
            destination_birth,
            learning,
            next: NO_NEXT_LINK,
        }
    }

    pub const fn next(&self) -> u32 {
        self.next
    }

    pub fn set_next(&mut self, next: u32) {
        self.next = next;
    }
}
