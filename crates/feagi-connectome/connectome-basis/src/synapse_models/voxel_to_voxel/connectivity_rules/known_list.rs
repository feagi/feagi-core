use serde::{Deserialize, Serialize};
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters, ConnectivityRuleMapperUserDefined};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects an explicitly given list of neuron pairs,
/// in the given order. Pairs with a neuron outside its area are skipped and generate nothing
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperKnownList<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    /// Only the pairs that fit both layouts, so iterating never needs to check
    known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
    number_skipped: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityRuleKnownListParameters<FIQ: FeagiIndexQuantization>(
    pub Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleKnownListParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperKnownList<FIQ> {
    /// Drops the pairs with a neuron outside its layout (counting them as skipped), and validates
    /// that the number of remaining neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        mut known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        let source_neurons = source_layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let destination_neurons = destination_layout.get_number_neurons_to_allocate_for().quant_to_usize();

        let given_pairs = known.len();
        known.retain(|(source, destination)| {
            source.quant_to_usize() < source_neurons && destination.quant_to_usize() < destination_neurons
        });
        let number_skipped = SynapseCount::quant_from_usize_unchecked(given_pairs - known.len());
        let number_pairs = checked_pair_count::<FIQ>(&[known.len()])?;

        Ok(Self {
            source_layout,
            destination_layout,
            known,
            number_pairs,
            number_skipped,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperKnownList<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperKnownList<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::KnownList(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperKnownList<FIQ> {
    type InitParameters = ConnectivityRuleKnownListParameters<FIQ>;

    fn init_generator(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>, parameters: Self::InitParameters) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(
            source_layout,
            destination_layout,
            parameters.0
        )
    }

    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.source_layout
    }

    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.destination_layout
    }

    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.number_pairs
    }

    fn number_skipped_synapses(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        self.number_skipped
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::KnownList(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        numbered_synapses(self.known.iter().copied())
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined for ConnectivityRuleMapperKnownList<FIQ> {}