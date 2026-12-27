use serde::{Deserialize, Serialize};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron of a single voxel in the destination area. If the voxel does not fit the destination
/// area, every neuron pair is skipped and nothing is generated
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperAllToVoxel<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityRuleAllToVoxelParameters<FIQ: FeagiIndexQuantization>(
    pub CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleAllToVoxelParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperAllToVoxel<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        // A destination voxel outside the destination area leaves no valid voxel pairs
        let number_pairs = checked_pair_count::<FIQ, _>(&[
            u64::from(destination_layout.contains_voxel(&destination)),
            source_layout.get_cortical_layout_context().number_contained_elements().quant_to_u64_unchecked(),
            destination_layout.get_cortical_layout_context().as_slice()[3].quant_to_u64_unchecked(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            destination,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperAllToVoxel<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperAllToVoxel<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::AllToVoxel(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperAllToVoxel<FIQ> {
    type InitParameters = ConnectivityRuleAllToVoxelParameters<FIQ>;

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
        // Either the destination voxel fits, or every pair of a source neuron with a neuron of
        // that voxel is skipped
        if self.destination_layout.contains_voxel(&self.destination) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_neurons = self.source_dims().number_contained_elements().quant_to_u64_unchecked();
            let destination_density = self.destination_dims().as_slice()[3].quant_to_u64_unchecked();
            SynapseCount::from_quantization_clamped(source_neurons.saturating_mul(destination_density))
        }
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::AllToVoxel(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let destination_layout = &self.destination_layout;
        let destination_density = self.destination_dims().as_slice()[3].quant_to_u64_unchecked();
        let destination_voxel = self.destination;

        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let pair_index = pair_index as u64;
            (
                CorticalAreaNeuronLocalIndex::from_quantization_unchecked(pair_index / destination_density),
                destination_layout.voxel_neuron_to_index(
                    &destination_voxel,
                    QuantizedUnsignedIntegerTrait::from_quantization_unchecked(pair_index % destination_density),
                ),
            )
        }))
    }
}
