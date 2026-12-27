use serde::{Deserialize, Serialize};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};


/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single source voxel to
/// every neuron of a single destination voxel. If either voxel does not fit its area, every
/// neuron pair is skipped and nothing is generated
#[derive(Clone, Debug)]
pub struct ConnectivityRuleMapperSingleVoxelMap<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityRuleSingleVoxelMapParameters<FIQ: FeagiIndexQuantization> {
    pub source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    pub destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleSingleVoxelMapParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperSingleVoxelMap<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        // A voxel outside its area leaves no valid voxel pair
        let is_valid = source_layout.contains_voxel(&source) && destination_layout.contains_voxel(&destination);
        let number_pairs = checked_pair_count::<FIQ, _>(&[
            u64::from(is_valid),
            source_layout.get_cortical_layout_context().as_slice()[3].quant_to_u64_unchecked(),
            destination_layout.get_cortical_layout_context().as_slice()[3].quant_to_u64_unchecked(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            source,
            destination,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperSingleVoxelMap<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperSingleVoxelMap<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::SingleVoxelMap(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperSingleVoxelMap<FIQ> {
    type InitParameters = ConnectivityRuleSingleVoxelMapParameters<FIQ>;

    fn init_generator(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>, parameters: Self::InitParameters) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(
            source_layout,
            destination_layout,
            parameters.source,
            parameters.destination,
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
        // There is only the one voxel pair. If either voxel does not fit its area, every pair of
        // a neuron in the source voxel with a neuron in the destination voxel is skipped
        if self.source_layout.contains_voxel(&self.source)
            && self.destination_layout.contains_voxel(&self.destination) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_density = self.source_dims().as_slice()[3].quant_to_u64_unchecked();
            let destination_density = self.destination_dims().as_slice()[3].quant_to_u64_unchecked();
            SynapseCount::from_quantization_clamped(source_density.saturating_mul(destination_density))
        }
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::SingleVoxelMap(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_layout, destination_layout) = (&self.source_layout, &self.destination_layout);
        let destination_density = self.destination_dims().as_slice()[3].quant_to_u64_unchecked();
        let (source_voxel, destination_voxel) = (self.source, self.destination);

        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let pair_index = pair_index as u64;
            (
                source_layout.voxel_neuron_to_index(&source_voxel, QuantizedUnsignedIntegerTrait::from_quantization_unchecked(pair_index / destination_density)),
                destination_layout.voxel_neuron_to_index(
                    &destination_voxel,
                    QuantizedUnsignedIntegerTrait::from_quantization_unchecked(pair_index % destination_density),
                ),
            )
        }))
    }
}
