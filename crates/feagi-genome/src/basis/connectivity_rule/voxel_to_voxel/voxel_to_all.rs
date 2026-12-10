use serde::{Deserialize, Serialize};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::voxel_to_all::ConnectivityGeneratorVoxelToAll;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::containers::GenomeObjectMetadata;
use crate::basis::connectivity_rule::{ConnectivityRule, ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, UserDefinedConnectivityRule};
use crate::basis::connectivity_rule::voxel_to_voxel::ConnectivityRuleContainerVoxelToVoxelEnum;
use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of a single given voxel in the
/// source area to every neuron of the destination area.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleVoxelToAll<FIQ: FeagiIndexQuantization> {
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVoxelToAll<FIQ> {
    pub fn new(source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>) -> Self {
        Self { source }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ>
for ConnectivityRuleVoxelToAll<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelToAll<FIQ>;
    type Parameters = CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorVoxelToAll::new(*input_layout, *output_layout, self.source)
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::VoxelToAll(container)
        )
    }

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &container.metadata
    }
}

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRule<FIQ> for ConnectivityRuleVoxelToAll<FIQ> {}
