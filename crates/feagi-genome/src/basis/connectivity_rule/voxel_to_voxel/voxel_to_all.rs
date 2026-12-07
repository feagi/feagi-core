use serde::{Deserialize, Serialize};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::voxel_to_all::ConnectivityGeneratorVoxelToAll;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleGeneratorInitError};
use crate::basis::connectivity_rule::voxel_to_voxel::voxel_fits_within;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of a single given voxel in the
/// source area to every neuron of the destination area.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleVoxelToAll<FIQ: FeagiIndexQuantization> {
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVoxelToAll<FIQ> {
    pub fn new(source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>) -> Self {
        Self { source }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ>
for ConnectivityRuleVoxelToAll<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelToAll<FIQ>;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityRuleGeneratorInitError> {
        let source_dims = input_layout.get_cortical_layout_context();
        let destination_dims = output_layout.get_cortical_layout_context();

        if !voxel_fits_within::<FIQ>(&self.source, source_dims) {
            return Err(ConnectivityRuleGeneratorInitError::SourceOutOfBounds);
        }

        let source_density = source_dims.as_slice()[3].quant_to_usize();
        let destination_neurons = destination_dims.spatial_element_count();
        let total_pairs = source_density.checked_mul(destination_neurons)
            .ok_or(ConnectivityRuleGeneratorInitError::TooManySynapses)?;
        let number_pairs = AxonBundleSynapseLocalCount::quant_try_from_usize(total_pairs)
            .map_err(|_| ConnectivityRuleGeneratorInitError::TooManySynapses)?;

        Ok(ConnectivityGeneratorVoxelToAll::new_validated(
            *input_layout,
            *output_layout,
            self.source,
            number_pairs,
        ))
    }
}

