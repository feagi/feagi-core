use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{
    checked_pair_count, numbered_synapses, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    VoxelToVoxelGeneratedSynapseMapping,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron in the destination area. Yes this is expensive. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperAllToAll<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperAllToAll<FIQ> {

    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let number_pairs = checked_pair_count::<FIQ, _>(&[
            source_layout.get_cortical_layout_context().number_contained_elements().quant_to_u64_unchecked(),
            destination_layout
                .get_cortical_layout_context()
                .number_contained_elements()
                .quant_to_u64_unchecked(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperAllToAll<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperAllToAll<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::AllToAll(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperAllToAll<FIQ> {
    type InitParameters = ();

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        _parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(
            source_layout,
            destination_layout,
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
        // None are ever skipped, its an all to all
        SynapseCount::QUANT_ZERO
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::AllToAll(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let destination_neurons = self.destination_dims().number_contained_elements().quant_to_u64_unchecked();

        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let pair_index = pair_index as u64;
            (
                CorticalAreaNeuronLocalIndex::from_quantization_unchecked(pair_index / destination_neurons),
                CorticalAreaNeuronLocalIndex::from_quantization_unchecked(pair_index % destination_neurons),
            )
        }))
    }
}
