use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleGeneratorInitError};
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of every voxel of a source area
/// to every neuron of every voxel of a destination area. Extremely expensive. No Parameters
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleVoxelAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ> for ConnectivityRuleVoxelAllToAll {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelAllToAll<FIQ>;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityRuleGeneratorInitError> {


        let total_pairs = input_layout.get_number_neurons_to_allocate_for().quant_to_usize() * output_layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let number_pairs = AxonBundleSynapseLocalCount::quant_try_from_usize(total_pairs)
            .map_err(|_| ConnectivityRuleGeneratorInitError::TooManySynapses)?;

        Ok(ConnectivityGeneratorVoxelAllToAll::new(
            *input_layout,
            *output_layout,
            number_pairs
        ))
    }
}
