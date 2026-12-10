use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleFlags, ConnectivityRuleIdentifierEnum, ConnectivityRuleLegacyType, InnateConnectivityRule};
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleIdentifierVoxelToVoxelEnum, ConnectivityRuleTypeVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};


/// Connectivity Rule (Voxel to Voxel) that connects every neuron of every voxel of a source area
/// to every neuron of every voxel of a destination area. Extremely expensive. No Parameters
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ConnectivityRuleAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ> for ConnectivityRuleAllToAll {
    const IS_INNATE: bool = true;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = Default::default();
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelAllToAll<FIQ>;
    type Parameters = ();

    fn spawn_generator(&self, input_layout: &Self::MappingInputLayout, output_layout: &Self::MappingOutputLayout) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorVoxelAllToAll::new(*input_layout, *output_layout)
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(container)
        )
    }
}

impl<FIQ: FeagiIndexQuantization> InnateConnectivityRule<FIQ> for ConnectivityRuleAllToAll { 
    const IDENTIFIER: ConnectivityRuleIdentifierEnum = ConnectivityRuleIdentifierEnum::VoxelToVoxel(
        ConnectivityRuleIdentifierVoxelToVoxelEnum::AllToAll
    ); }