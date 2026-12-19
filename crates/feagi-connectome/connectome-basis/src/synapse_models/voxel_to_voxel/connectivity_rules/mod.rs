pub mod single_voxel_map;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;
pub mod vector;
pub mod pattern;
pub mod known_list;

// NOTE: Assume this module always has alloc enabled

use core::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::Serialize;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::ConnectivityRuleMapperAllToVoxel;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::pattern::ConnectivityRuleMapperPattern;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::known_list::ConnectivityRuleMapperKnownList;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::ConnectivityRuleMapperSingleVoxelMap;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::vector::ConnectivityRuleMapperVector;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::ConnectivityRuleMapperVoxelToAll;
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// Connectivity Mapper that connects a voxel layout area to a voxel layout area.
/// Validation must be done by the constructor, the generator functions must never fail
pub trait ConnectivityRuleMapper<FIQ: FeagiIndexQuantization>:
Sized + Clone + Debug + Send + Into<ConnectivityRuleMapperEnum<FIQ>>
{    
    /// What is needed to init this generator
    type InitParameters: ConnectivityRuleMapperInitParameters<FIQ>;
    
    /// Verify the parameters, source, and destination layouts are sensible, and if so, spawn this generator
    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: Self::InitParameters
    ) -> Result<Self, ConnectivityRuleMapperInitError>;
    
    /// The layout of the source area, which owns its dimensions and index ordering
    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// The layout of the destination area, which owns its dimensions and index ordering
    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// How many neuron pairs to allocate for
    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;

    /// How many synapses (neurons pairs) were skipped as their source or destination voxel does not fit the
    /// given layouts, and so generate no neuron pairs
    fn number_skipped_synapses(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant>;
    
    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ>;
    
    /// Every synapse to generate, in order. The synapse index of each is its position in the
    /// iteration
    fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>>;

    fn source_dims(&self) -> DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.source_layout().get_cortical_layout_context()
    }

    fn destination_dims(&self) -> DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.destination_layout().get_cortical_layout_context()
    }
    
    /// An innate connectivity rule (previously known as a function type) is a connectivity rule with
    /// no parameters, and is always available within a genome for use
    fn is_innate(&self) -> bool {Self::InitParameters::IS_INNATE}
    
    // TODO optional way to verify that the used layouts match the destination for the burst engine to further verify
}

/// The parameters needed to init a ConnectivityRuleGenerator implementation
pub trait ConnectivityRuleMapperInitParameters<FIQ: FeagiIndexQuantization>:
Sized + Clone + Debug + Send + Serialize + DeserializeOwned
{
    /// This is true only if the parameters is a unit '()', which means there are no parameters.
    /// Otherwise this is false
    const IS_INNATE: bool = false;
}

/// Innate case
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for () {
    const IS_INNATE: bool = true;
}

#[derive(Clone, Debug)]
pub enum ConnectivityRuleMapperEnum<FIQ: FeagiIndexQuantization> {
    KnownList(ConnectivityRuleMapperKnownList<FIQ>),
    AllToAll(ConnectivityRuleMapperAllToAll<FIQ>),
    AllToVoxel(ConnectivityRuleMapperAllToVoxel<FIQ>),
    Pattern(ConnectivityRuleMapperPattern<FIQ>),
    SingleVoxelMap(ConnectivityRuleMapperSingleVoxelMap<FIQ>),
    VoxelToAll(ConnectivityRuleMapperVoxelToAll<FIQ>),
    Vector(ConnectivityRuleMapperVector<FIQ>)
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperEnum<FIQ> {
    pub fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>  {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::AllToAll(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::AllToVoxel(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::Pattern(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::SingleVoxelMap(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::VoxelToAll(a) => {a.source_layout()}
            ConnectivityRuleMapperEnum::Vector(a) => {a.source_layout()}
        }
    }

    pub fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::AllToAll(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::AllToVoxel(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::Pattern(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::SingleVoxelMap(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::VoxelToAll(a) => {a.destination_layout()}
            ConnectivityRuleMapperEnum::Vector(a) => {a.destination_layout()}
        }
    }

    pub fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::AllToAll(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::AllToVoxel(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::Pattern(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::SingleVoxelMap(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::VoxelToAll(a) => {a.number_of_neuron_pairs()}
            ConnectivityRuleMapperEnum::Vector(a) => {a.number_of_neuron_pairs()}
        }
    }

    /// Calls `f` with every synapse to generate, in the order of [`ConnectivityRuleMapper::iter`].
    /// Takes a closure instead of returning an iterator, as each mapper has its own iterator type
    pub fn for_each_synapse(&self, f: impl FnMut(VoxelToVoxelGeneratedSynapseMapping<FIQ>)) {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::AllToAll(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::AllToVoxel(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::Pattern(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::SingleVoxelMap(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::VoxelToAll(a) => {a.iter().for_each(f)}
            ConnectivityRuleMapperEnum::Vector(a) => {a.iter().for_each(f)}
        }
    }

    pub fn number_skipped_neuron_pairs(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::AllToAll(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::AllToVoxel(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::Pattern(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::SingleVoxelMap(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::VoxelToAll(a) => {a.number_skipped_synapses()}
            ConnectivityRuleMapperEnum::Vector(a) => {a.number_skipped_synapses()}
        }
    }
    
    pub fn source_dims(&self) -> DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.source_layout().get_cortical_layout_context()
    }

    pub fn destination_dims(&self) -> DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.destination_layout().get_cortical_layout_context()
    }

    pub fn is_innate(&self) -> bool {
        match &self {
            ConnectivityRuleMapperEnum::KnownList(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::AllToAll(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::AllToVoxel(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::Pattern(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::SingleVoxelMap(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::VoxelToAll(r) => {r.is_innate()}
            ConnectivityRuleMapperEnum::Vector(r) => {r.is_innate()}
        }
    }
}



/// Represents a synapse neuron to neuron mapping
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelToVoxelGeneratedSynapseMapping<FIQ: FeagiIndexQuantization> {
    /// Index of the synapse within its axon bundle
    pub synapse_index: AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
    /// Local index of the source neuron the synapse connects from
    pub source_neuron_index: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    /// Local index of the destination neuron the synapse connects to
    pub destination_neuron_index: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
}

/// Why a connectivity generator could not be constructed for the given layouts
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectivityRuleMapperInitError {
    #[error("Number of synapses to generate exceeds the synapse index quantization")]
    TooManySynapses,
    // TODO add more
}


//region Internal

/// Numbers the given (source, destination) neuron indexes by their position, as the synapses to
/// generate. The position MUST fit the synapse index quantization, which the constructors check
/// through `checked_pair_count`
fn numbered_synapses<FIQ: FeagiIndexQuantization>(
    neuron_pairs: impl ExactSizeIterator<Item=(
        CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    )>,
) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
    neuron_pairs.enumerate().map(|(synapse_index, (source_neuron_index, destination_neuron_index))| {
        VoxelToVoxelGeneratedSynapseMapping {
            synapse_index: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(synapse_index),
            source_neuron_index,
            destination_neuron_index,
        }
    })
}

/// Multiplies the given factors into the number of neuron pairs a generator will create, failing
/// if the result does not fit the synapse index quantization
fn checked_pair_count<FIQ: FeagiIndexQuantization>(
    factors: &[usize],
) -> Result<AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>, ConnectivityRuleMapperInitError> {
    let total_pairs = factors.iter()
        .try_fold(1usize, |total, factor| total.checked_mul(*factor))
        .ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?;
    AxonBundleLocalSynapseCount::quant_try_from_usize(total_pairs)
        .map_err(|_| ConnectivityRuleMapperInitError::TooManySynapses)
}

//endregion
