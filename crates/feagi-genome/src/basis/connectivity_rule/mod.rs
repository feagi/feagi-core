pub mod voxel_to_voxel;

use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::Serialize;
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum};
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::voxel_to_voxel::ConnectivityRuleVoxelToVoxelEnum;

feagi_id! {
    /// Specifies a unique synapse mapping rule that describes the pattern of how synapses are
    /// connected between cortical areas in a mapping entry
    pub ConnectivityRuleID: 8,
    random,
    base64 = Base64EncodedConnectivityRuleID,
}

/// A genome storable rule for how a source area connects its neurons to a destination area
pub trait ConnectivityRule<FIQ: FeagiIndexQuantization>:
Clone + Debug + Serialize + DeserializeOwned {
    type MappingInputLayout: NeuronLayout<FIQ>;
    type MappingOutputLayout: NeuronLayout<FIQ>;
    type Generator: ConnectivityGenerator<FIQ,MappingInputLayout=Self::MappingInputLayout, MappingOutputLayout=Self::MappingOutputLayout>;

    
    
    /// Validates this rule against the given layouts and spawns its generator. The layouts are
    /// passed whole (not just their cortical context) due to neuron index ordering
    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityRuleGeneratorInitError>;


    fn spawn_generator_enum(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<ConnectivityGeneratorEnum<FIQ>, ConnectivityRuleGeneratorInitError> {
        Ok(self.spawn_generator(input_layout, output_layout)?.into())
    }
}

/// A genome storable rule for how a source area connects its neurons to a destination area
pub enum ConnectivityRuleEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(ConnectivityRuleVoxelToVoxelEnum<FIQ>)
}




#[derive(Debug, thiserror::Error)]
pub enum ConnectivityRuleGeneratorInitError {
    #[error("Source neuron lies outside the source area dimensions")]
    SourceOutOfBounds,
    #[error("Destination neuron lies outside the destination area dimensions")]
    DestinationOutOfBounds,
    #[error("Number of synapses to generate exceeds the synapse index quantization")]
    TooManySynapses,
}