//! The links memory areas learned, as they are read out of an engine and put back. Data only, and the same however an engine stores them
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDefinition;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// The most links a learned mapping holds when the genome sets none. A saved brain with more is damaged
pub const DEFAULT_MOST_LEARNED_LINKS: u32 = 1_000_000;

/// One memory's links in one learned mapping, as saved: the memory by slot and birth number, its links in the order they were made
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")] // only the number types are written
pub struct StoredLearnedSource<N: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    pub source: N,
    pub birth: u32,
    pub links: Vec<StoredLearnedLink<N, W>>,
}

/// One learned link as saved: its destination by slot and birth number (0 outside memory areas), and what it learned
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct StoredLearnedLink<N: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    pub destination: N,
    pub destination_birth: u32,
    pub learning: SynapseLearning<W>,
}

/// The sources of one learned mapping, with the weight type of its plastic synapse definition
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum StoredLearnedSources<N: QuantizedUnsignedIntegerTrait> {
    Float32(Vec<StoredLearnedSource<N, <SMV2VPlasticFloat32Definition as SMV2VPlasticDefinition>::Weight>>),
}
