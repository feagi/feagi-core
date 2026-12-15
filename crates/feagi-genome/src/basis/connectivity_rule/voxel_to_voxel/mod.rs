pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;

use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::model_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::{ConnectivityRuleParameters, ConnectivityRuleContainer, UserDefinedConnectivityRuleID};
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_all::ConnectivityRuleAllToAll;
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_voxel::ConnectivityRuleAllToVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::single_voxel::ConnectivityRuleSingleVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::voxel_to_all::ConnectivityRuleVoxelToAll;
use crate::data::containers::GenomeObjectMetadata;

pub trait ConnectivityRuleTypeVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRuleParameters<FIQ,MappingInputLayout=NeuronLayoutVoxel<FIQ>, MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
{}

#[derive(Clone, Debug, Hash, PartialEq, Eq, Copy, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleIdentifierVoxelToVoxelEnum {
    AllToAll,
    AllToVoxel(UserDefinedConnectivityRuleID),
    SingleVoxel(UserDefinedConnectivityRuleID),
    VoxelToAll(UserDefinedConnectivityRuleID),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    AllToAll,
    AllToVoxel(ConnectivityRuleAllToVoxel<FIQ>),
    SingleVoxel(ConnectivityRuleSingleVoxel<FIQ>),
    VoxelToAll(ConnectivityRuleVoxelToAll<FIQ>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleContainerVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    AllToAll(ConnectivityRuleContainer<FIQ, ConnectivityRuleAllToAll>),
    AllToVoxel(ConnectivityRuleContainer<FIQ, ConnectivityRuleAllToVoxel<FIQ>>),
    SingleVoxel(ConnectivityRuleContainer<FIQ, ConnectivityRuleSingleVoxel<FIQ>>),
    VoxelToAll(ConnectivityRuleContainer<FIQ, ConnectivityRuleVoxelToAll<FIQ>>),
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainerVoxelToVoxelEnum<FIQ> {

    pub fn get_metadata(&self) -> &GenomeObjectMetadata {
        match &self {
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(r) => r.get_metadata(),
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToVoxel(r) => r.get_metadata(),
            ConnectivityRuleContainerVoxelToVoxelEnum::SingleVoxel(r) => r.get_metadata(),
            ConnectivityRuleContainerVoxelToVoxelEnum::VoxelToAll(r) => r.get_metadata(),
        }
    }

    pub fn copy_out_parameters(&self) -> ConnectivityRuleVoxelToVoxelEnum<FIQ> {
        match &self {
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(r) => ConnectivityRuleVoxelToVoxelEnum::AllToAll,
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToVoxel(r) => ConnectivityRuleVoxelToVoxelEnum::AllToVoxel(r.get_connectivity_rule_parameters().clone()),
            ConnectivityRuleContainerVoxelToVoxelEnum::SingleVoxel(r) => ConnectivityRuleVoxelToVoxelEnum::SingleVoxel(r.get_connectivity_rule_parameters().clone()),
            ConnectivityRuleContainerVoxelToVoxelEnum::VoxelToAll(r) => ConnectivityRuleVoxelToVoxelEnum::VoxelToAll(r.get_connectivity_rule_parameters().clone()),
        }
    }

}

/*
//region Type

pub trait ConnectivityRuleTypeVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRule<FIQ,MappingInputLayout=NeuronLayoutVoxel<FIQ>, MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
+ Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>>
{}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    AllToAll,
    AllToVoxel(ConnectivityRuleAllToVoxel<FIQ>),
    SingleVoxel(ConnectivityRuleSingleVoxel<FIQ>),
    VoxelToAll(ConnectivityRuleVoxelToAll<FIQ>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum UserDefinedConnectivityRuleVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    AllToVoxel(ConnectivityRuleAllToVoxel<FIQ>),
    SingleVoxel(ConnectivityRuleSingleVoxel<FIQ>),
    VoxelToAll(ConnectivityRuleVoxelToAll<FIQ>),
}

//endregion


//region Identifier

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ConnectivityRuleVoxelIdentifierEnum {
    AllToAll, // No parameters
    AllToVoxel(UserDefinedConnectivityRuleID),
    SingleVoxel(UserDefinedConnectivityRuleID),
    VoxelToAll(UserDefinedConnectivityRuleID),
}

//endregion


 */