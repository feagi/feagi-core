use serde::{Deserialize, Serialize};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single voxel in the
/// source area to every neuron of the destination area. If the voxel does not fit the source
/// area, every neuron pair is skipped and nothing is generated
#[derive(Clone, Debug)]
pub struct ConnectivityRuleMapperVoxelToAll<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityRuleVoxelToAllParameters<FIQ: FeagiIndexQuantization>(
    pub CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleVoxelToAllParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperVoxelToAll<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        // A source voxel outside the source area leaves no valid voxel pairs
        let number_pairs = checked_pair_count::<FIQ, _>(&[
            u64::from(source_layout.contains_voxel(&source)),
            source_layout.get_cortical_layout_context().as_slice()[3].quant_to_u64_unchecked(),
            destination_layout.get_cortical_layout_context().number_contained_elements().quant_to_u64_unchecked(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            source,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperVoxelToAll<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperVoxelToAll<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::VoxelToAll(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperVoxelToAll<FIQ> {
    type InitParameters = ConnectivityRuleVoxelToAllParameters<FIQ>;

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
        // Either the source voxel fits, or every pair of a neuron of that voxel with a
        // destination neuron is skipped
        if self.source_layout.contains_voxel(&self.source) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_density = self.source_dims().as_slice()[3].quant_to_u64_unchecked();
            let destination_neurons = self.destination_dims().number_contained_elements().quant_to_u64_unchecked();
            SynapseCount::from_quantization_clamped(source_density.saturating_mul(destination_neurons))
        }
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::VoxelToAll(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let source_layout = &self.source_layout;
        let destination_neurons = self.destination_dims().number_contained_elements().quant_to_u64_unchecked();
        let source_voxel = self.source;

        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let pair_index = pair_index as u64;
            (
                source_layout.voxel_neuron_to_index(&source_voxel, QuantizedUnsignedIntegerTrait::from_quantization_unchecked(pair_index / destination_neurons)),
                CorticalAreaNeuronLocalIndex::from_quantization_unchecked(pair_index % destination_neurons),
            )
        }))
    }
}
