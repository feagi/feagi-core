use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleFlags, ConnectivityRuleIdentifier, ConnectivityRuleLegacyType, ConnectivityRuleParameters, InnateConnectivityRuleParameters};
use crate::data::containers::GenomeObjectMetadata;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleAllToAll as ConnectivityRuleAllToAllMapper;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of every voxel of a source area
/// to every neuron of every voxel of a destination area. Extremely expensive. No Parameters
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ConnectivityRuleAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleParameters<FIQ> for ConnectivityRuleAllToAll {
    const IS_INNATE: bool = true;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type Mapper = ConnectivityRuleAllToAllMapper<FIQ>;
    type SavedMetadata = ();

    fn spawn_mapper(
        &self,
        input_layout: &NeuronLayoutVoxel<FIQ>,
        output_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleAllToAllMapper::init_generator(input_layout.clone(), output_layout.clone(), ())
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(container)
        )
    }

    fn get_metadata(_: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &INNATE_METADATA
    }
}

impl<FIQ: FeagiIndexQuantization> InnateConnectivityRuleParameters<FIQ> for ConnectivityRuleAllToAll {
    const IDENTIFIER: ConnectivityRuleIdentifier = ConnectivityRuleIdentifier::AllToAll;
}

static INNATE_METADATA: LazyLock<GenomeObjectMetadata> = LazyLock::new(|| GenomeObjectMetadata {
    name: "All To All".to_string(),
    description: "Connects every neuron from a source dimensional cortical area to every neuron in a dimensional cortical area. Very Expensive.".to_string(),
});