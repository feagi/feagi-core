pub mod single_voxel_map;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;
pub mod vector;
pub mod pattern;
pub mod known_list;

// NOTE: Assume this module always has alloc enabled

use core::fmt::Debug;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::pattern::ConnectivityGeneratorVoxelPattern;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::known_list::ConnectivityGeneratorVoxelKnownList;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::single_voxel_map::ConnectivityGeneratorSingleVoxelMap;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::vector::ConnectivityGeneratorVoxelVector;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::voxel_to_all::ConnectivityGeneratorVoxelToAll;
use crate::synapse_models::wrapped_indexing::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};


/// Connectivity generator that connects a voxel layout area to a voxel layout area.
/// Validation must be done by the constructor, the generator functions must never fail
pub trait VoxelToVoxelConnectivityRuleGenerator<FIQ: FeagiIndexQuantization>: Clone + Debug + Send
{
    /// The layout of the source area, which owns its dimensions and index ordering
    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// The layout of the destination area, which owns its dimensions and index ordering
    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// How many neuron pairs to allocate for
    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;

    /// How many neurons pairs were skipped as their source or destination voxel does not fit the
    /// given layouts, and so generate no neuron pairs
    fn number_skipped_neuron_pairs(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant>;
    
    fn into_enum(self) -> VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>;
    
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
    
    // TODO optional way to verify that the used layouts match the destination for the burst engine to further verify
}


#[derive(Clone, Debug)]
pub enum VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ: FeagiIndexQuantization> {
    KnownList(ConnectivityGeneratorVoxelKnownList<FIQ>),
    AllToAll(ConnectivityGeneratorVoxelAllToAll<FIQ>),
    AllToVoxel(ConnectivityGeneratorAllToVoxel<FIQ>),
    Pattern(ConnectivityGeneratorVoxelPattern<FIQ>),
    SingleVoxelMap(ConnectivityGeneratorSingleVoxelMap<FIQ>),
    VoxelToAll(ConnectivityGeneratorVoxelToAll<FIQ>),
    Vector(ConnectivityGeneratorVoxelVector<FIQ>)
}

impl<FIQ: FeagiIndexQuantization> VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ> {
    pub fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>  {
        match &self {
            VoxelToVoxelConnectivityRuleGeneratorEnum::KnownList(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToAll(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToVoxel(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Pattern(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::SingleVoxelMap(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::VoxelToAll(a) => {a.source_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Vector(a) => {a.source_layout()}
        }
    }

    pub fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        match &self {
            VoxelToVoxelConnectivityRuleGeneratorEnum::KnownList(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToAll(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToVoxel(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Pattern(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::SingleVoxelMap(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::VoxelToAll(a) => {a.destination_layout()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Vector(a) => {a.destination_layout()}
        }
    }

    pub fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        match &self {
            VoxelToVoxelConnectivityRuleGeneratorEnum::KnownList(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToAll(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToVoxel(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Pattern(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::SingleVoxelMap(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::VoxelToAll(a) => {a.number_of_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Vector(a) => {a.number_of_neuron_pairs()}
        }
    }

    pub fn number_skipped_neuron_pairs(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        match &self {
            VoxelToVoxelConnectivityRuleGeneratorEnum::KnownList(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToAll(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::AllToVoxel(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Pattern(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::SingleVoxelMap(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::VoxelToAll(a) => {a.number_skipped_neuron_pairs()}
            VoxelToVoxelConnectivityRuleGeneratorEnum::Vector(a) => {a.number_skipped_neuron_pairs()}
        }
    }
}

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
pub enum ConnectivityGeneratorInitError {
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
) -> Result<AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>, ConnectivityGeneratorInitError> {
    let total_pairs = factors.iter()
        .try_fold(1usize, |total, factor| total.checked_mul(*factor))
        .ok_or(ConnectivityGeneratorInitError::TooManySynapses)?;
    AxonBundleLocalSynapseCount::quant_try_from_usize(total_pairs)
        .map_err(|_| ConnectivityGeneratorInitError::TooManySynapses)
}

//endregion
