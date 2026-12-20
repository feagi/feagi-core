use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::projector::{scaled_blocks, scaled_pair_count};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// The axis (0 to 2 for X to Z) of the other area that each axis is paired with. Works in both directions, as at
/// most 2 axes are swapped
const OTHER_AXIS: [usize; 3] = [0, 2, 1];

/// Connectivity Generator (Voxel to Voxel) that scales the source area onto the destination area,
/// with Y and Z swapped. Several source voxels share a destination voxel along an axis that gets
/// smaller, and a source voxel connects to several along one that gets larger. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperTransposeYZ<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperTransposeYZ<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let number_pairs = scaled_pair_count(&source_layout, &destination_layout, OTHER_AXIS)?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperTransposeYZ<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperTransposeYZ<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::TransposeYZ(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperTransposeYZ<FIQ> {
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
        ConnectivityRuleMapperEnum::TransposeYZ(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let blocks = scaled_blocks(&self.source_layout, &self.destination_layout, OTHER_AXIS);
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}
