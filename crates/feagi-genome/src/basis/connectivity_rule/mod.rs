pub mod voxel_to_voxel;

use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::Serialize;
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError};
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

    
    
    /// Spawns this rule's generator, which validates the rule against the given layouts. The layouts are
    /// passed whole (not just their cortical context) due to neuron index ordering
    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError>;


    fn spawn_generator_enum(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<ConnectivityGeneratorEnum<FIQ>, ConnectivityGeneratorInitError> {
        Ok(self.spawn_generator(input_layout, output_layout)?.into())
    }
}

/// A genome storable rule for how a source area connects its neurons to a destination area
pub enum ConnectivityRuleEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(ConnectivityRuleVoxelToVoxelEnum<FIQ>)
}
