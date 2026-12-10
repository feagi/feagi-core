use serde::{Deserialize, Serialize};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, UserDefinedConnectivityRule};
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleIdentifierVoxelToVoxelEnum, ConnectivityRuleTypeVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};
use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;
use crate::data::containers::GenomeObjectMetadata;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron of a single given voxel in the destination area
#[derive(Clone, Debug, Serialize, Deserialize)]

pub struct ConnectivityRuleAllToVoxel<FIQ: FeagiIndexQuantization> {
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleAllToVoxel<FIQ> {
    pub fn new(destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>) -> Self {
        Self { destination }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ>
for ConnectivityRuleAllToVoxel<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorAllToVoxel<FIQ>;
    type Parameters = CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorAllToVoxel::new(*input_layout, *output_layout, self.destination)
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToVoxel(container)
        )
    }

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &container.metadata
    }
}

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRule<FIQ> for ConnectivityRuleAllToVoxel<FIQ> {

}



