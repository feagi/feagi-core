use crate::basis::connectivity_rule::voxel_to_voxel::{voxel_fits_within, ConnectivityRuleVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleGeneratorInitError};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Debug};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::single_voxel::ConnectivityGeneratorSingleVoxel;
use feagi_connectome::connectome_basis::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of a single given voxel in the
/// source area to every neuron of a single given voxel in the destination area.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleSingleVoxel<FIQ: FeagiIndexQuantization> {
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleSingleVoxel<FIQ> {
    pub fn new(
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    ) -> Self {
        Self { source, destination }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ, MappingInputLayout = NeuronLayoutVoxel<FIQ>, MappingOutputLayout = NeuronLayoutVoxel<FIQ>>
    for ConnectivityRuleSingleVoxel<FIQ>
{
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorSingleVoxel<FIQ>;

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
        if !voxel_fits_within::<FIQ>(&self.destination, destination_dims) {
            return Err(ConnectivityRuleGeneratorInitError::DestinationOutOfBounds);
        }

        let source_density = source_dims.as_slice()[3].quant_to_usize();
        let destination_density = destination_dims.as_slice()[3].quant_to_usize();
        let total_pairs = source_density.checked_mul(destination_density)
            .ok_or(ConnectivityRuleGeneratorInitError::TooManySynapses)?;
        let number_pairs = AxonBundleSynapseLocalCount::quant_try_from_usize(total_pairs)
            .map_err(|_| ConnectivityRuleGeneratorInitError::TooManySynapses)?;

        Ok(ConnectivityGeneratorSingleVoxel::new_validated(
            *input_layout,
            *output_layout,
            self.source,
            self.destination,
            number_pairs,
        ))
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>> for ConnectivityRuleSingleVoxel<FIQ> {
    fn into(self) -> ConnectivityRuleVoxelToVoxelEnum<FIQ> {
        todo!()
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVoxelToVoxel<FIQ> for ConnectivityRuleSingleVoxel<FIQ> {}
