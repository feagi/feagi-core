pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;

use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleContainer, UserDefinedConnectivityRuleID};
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_all::ConnectivityRuleAllToAll;
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_voxel::ConnectivityRuleAllToVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::single_voxel::ConnectivityRuleSingleVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::voxel_to_all::ConnectivityRuleVoxelToAll;


pub trait ConnectivityRuleTypeVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRule<FIQ,MappingInputLayout=NeuronLayoutVoxel<FIQ>, MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
{}

#[derive(Clone, Debug, Hash, PartialEq, Copy, Serialize, Deserialize)]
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