pub mod voxel_to_voxel;

use std::fmt::Debug;
use std::hash::Hash;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError};
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::NeuronLayout;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleVoxelIdentifierEnum, ConnectivityRuleVoxelToVoxelEnum, UserDefinedConnectivityRuleVoxelToVoxelEnum};
use crate::genome::containers::GenomeObjectMetadata;

/// A defines how neurons map to each other between cortical areas within a mapping entry
pub trait ConnectivityRule<FIQ: FeagiIndexQuantization>:
Clone + Debug + Serialize + DeserializeOwned + Sized {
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

/// For Connectivity Rules that take no parameters, that are part of the source code and need no
/// user definition
pub trait InnateConnectivityRuleType<FIQ: FeagiIndexQuantization>: ConnectivityRule<FIQ> + Default {

    /// Name and description of a connectivity rule, cannot be edited
    fn get_metadata() -> GenomeObjectMetadata;

    /// Create a new type directly
    fn innate_new() -> Self {
        Self::default()
    }
}

/// Defines the parameters and type for a connectivity rule
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(ConnectivityRuleVoxelToVoxelEnum<FIQ>)
}

/// Defines the parameters and type for a user defined connectivity rule
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum UserDefinedConnectivityRuleEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(UserDefinedConnectivityRuleVoxelToVoxelEnum<FIQ>)
}


//region Identifier

feagi_id! {
    /// Specifies a user defined connectivity mapping rule that describes the pattern of how
    /// synapses are connected between cortical areas in a mapping entry. Unique across all
    /// connectivity mapping ina  genome, regardless of type
    pub UserDefinedConnectivityRuleID: 8,
    random,
    base64 = Base64UserDefinedConnectivityRuleID,
}

/// Specifies some form of connectivity rule, either an innate one or a user defined one
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ConnectivityRuleIdentifierEnum
{
    VoxelToVoxel(ConnectivityRuleVoxelIdentifierEnum)
}

//endregion