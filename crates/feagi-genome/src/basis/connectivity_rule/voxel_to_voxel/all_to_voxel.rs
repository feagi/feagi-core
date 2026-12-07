use serde::{Deserialize, Serialize};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleGeneratorInitError};
use crate::basis::connectivity_rule::voxel_to_voxel::voxel_fits_within;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron of a single given voxel in the destination area
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleAllToVoxel<FIQ: FeagiIndexQuantization> {
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleAllToVoxel<FIQ> {
    pub fn new(destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>) -> Self {
        Self { destination }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ, MappingInputLayout = NeuronLayoutVoxel<FIQ>, MappingOutputLayout = NeuronLayoutVoxel<FIQ>>
for ConnectivityRuleAllToVoxel<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorAllToVoxel<FIQ>;

    fn spawn_generator(&self, input_layout: &<Self::MappingInputLayout as NeuronLayout<FIQ>>::CorticalLevelContext, output_layout: &<Self::MappingOutputLayout as NeuronLayout<FIQ>>::CorticalLevelContext) -> Result<Self::Generator, ConnectivityRuleGeneratorInitError> {
        if !voxel_fits_within::<FIQ>(&self.destination, &output_layout) {
            return Err(ConnectivityRuleGeneratorInitError::DestinationOutOfBounds);
        }
        let destination_density = output_layout.as_slice()[3].quant_to_usize();


        let source_neurons_count = input_layout.spatial_element_count();

        let total_pairs = source_neurons_count.checked_mul(destination_density)
            .ok_or(ConnectivityRuleGeneratorInitError::TooManySynapses)?;

        let number_pairs = AxonBundleSynapseLocalCount::quant_try_from_usize(total_pairs)
            .map_err(|_| ConnectivityRuleGeneratorInitError::TooManySynapses)?;

        Ok(ConnectivityGeneratorAllToVoxel {
            source_dims,
            destination_dims,
            destination: self.destination,
            source_neurons_count,
            number_pairs,
        })
    }
}

