use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::basis::{last_voxel, only};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects only the first voxel of the source, to the last voxel
/// of the destination (the one furthest along all axes). No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperFirstToLast<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperFirstToLast<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);
        let has_voxels = !source_size.iter().chain(&destination_size).any(|length| length.is_zero());
        let voxel_pairs = u64::from(has_voxels);
        // Every neuron of a source voxel connects to every neuron of its destination voxels
        let number_pairs = checked_pair_count::<FIQ, _>(&[voxel_pairs, source_density.quant_to_u64_unchecked(), destination_density.quant_to_u64_unchecked()])?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperFirstToLast<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperFirstToLast<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::FirstToLast(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperFirstToLast<FIQ> {
    type InitParameters = ();

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        _parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(source_layout, destination_layout)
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
        // None are ever skipped, as it names no voxels that could be outside an area
        SynapseCount::QUANT_ZERO
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::FirstToLast(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_size, _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        let blocks = last_voxel(destination_size)
            .filter(|_| !source_size.iter().any(|length| length.is_zero()))
            .map(|destination| ConnectedBlock { source: [FIQ::NeuronIndexCountQuant::QUANT_ZERO; 3], destination: only(destination) })
            .into_iter();
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}
