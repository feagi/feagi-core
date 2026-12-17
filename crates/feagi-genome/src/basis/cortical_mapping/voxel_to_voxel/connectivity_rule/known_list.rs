use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, ConnectivityRuleParameters, UserDefinedConnectivityRuleParameters};
use crate::data::containers::GenomeObjectMetadata;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownList as ConnectivityRuleKnownListMapper, ConnectivityRuleKnownListParameters};
use serde::{Deserialize, Serialize};

/// Connectivity Rule (Voxel to Voxel) that connects an explicitly given list of
/// (source, destination) neuron pairs, in the given order
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleKnownList<FIQ: FeagiIndexQuantization> {
    known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleKnownList<FIQ> {
    pub fn new(known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>) -> Self {
        Self { known }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleParameters<FIQ> for ConnectivityRuleKnownList<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type Mapper = ConnectivityRuleKnownListMapper<FIQ>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_mapper(
        &self,
        input_layout: &NeuronLayoutVoxel<FIQ>,
        output_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleKnownListMapper::init_generator(
            input_layout.clone(),
            output_layout.clone(),
            ConnectivityRuleKnownListParameters(self.known.clone()),
        )
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::KnownList(container)
        )
    }

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &container.metadata
    }
}

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRuleParameters<FIQ> for ConnectivityRuleKnownList<FIQ> {}
