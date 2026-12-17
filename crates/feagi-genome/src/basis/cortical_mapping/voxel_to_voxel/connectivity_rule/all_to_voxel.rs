use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, ConnectivityRuleParameters, UserDefinedConnectivityRuleParameters};
use crate::data::containers::GenomeObjectMetadata;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{ConnectivityRuleAllToVoxel as ConnectivityRuleAllToVoxelMapper, ConnectivityRuleAllToVoxelParameters};
use serde::{Deserialize, Serialize};

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron of a single given voxel in the destination area
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleAllToVoxel<FIQ: FeagiIndexQuantization> {
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleAllToVoxel<FIQ> {
    pub fn new(destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>) -> Self {
        Self { destination }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleParameters<FIQ> for ConnectivityRuleAllToVoxel<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type Mapper = ConnectivityRuleAllToVoxelMapper<FIQ>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_mapper(
        &self,
        input_layout: &NeuronLayoutVoxel<FIQ>,
        output_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleAllToVoxelMapper::init_generator(
            input_layout.clone(),
            output_layout.clone(),
            ConnectivityRuleAllToVoxelParameters(self.destination),
        )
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

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRuleParameters<FIQ> for ConnectivityRuleAllToVoxel<FIQ> {}
