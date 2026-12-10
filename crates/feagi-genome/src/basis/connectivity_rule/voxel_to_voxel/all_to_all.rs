use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleFlags, ConnectivityRuleIdentifier, ConnectivityRuleLegacyType, InnateConnectivityRule};
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleIdentifierVoxelToVoxelEnum, ConnectivityRuleTypeVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};
use crate::data::containers::GenomeObjectMetadata;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of every voxel of a source area
/// to every neuron of every voxel of a destination area. Extremely expensive. No Parameters
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ConnectivityRuleAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ> for ConnectivityRuleAllToAll {
    const IS_INNATE: bool = true;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelAllToAll<FIQ>;
    type Parameters = ();
    type SavedMetadata = ();

    fn spawn_generator(&self, input_layout: &Self::MappingInputLayout, output_layout: &Self::MappingOutputLayout) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorVoxelAllToAll::new(*input_layout, *output_layout)
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(container)
        )
    }

    fn get_metadata(_: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &<Self as InnateConnectivityRule<FIQ>>::get_innate_metadata()
    }
}

impl<FIQ: FeagiIndexQuantization> InnateConnectivityRule<FIQ> for ConnectivityRuleAllToAll {
    const IDENTIFIER: ConnectivityRuleIdentifier = ConnectivityRuleIdentifier::VoxelToVoxel(
        ConnectivityRuleIdentifierVoxelToVoxelEnum::AllToAll
    );

    fn get_innate_metadata() -> GenomeObjectMetadata {
        GenomeObjectMetadata {
            name: "All To All".to_string(),
            description: "Connects every neuron from a source dimensional cortical area to every neuron in a dimensional cortical area. Very Expensive.".to_string(),
        }
    }
}