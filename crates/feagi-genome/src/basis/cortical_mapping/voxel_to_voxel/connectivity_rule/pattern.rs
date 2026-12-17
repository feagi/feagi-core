use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, ConnectivityRuleParameters, UserDefinedConnectivityRuleParameters};
use crate::data::containers::GenomeObjectMetadata;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{ConnectivityRulePattern as ConnectivityRulePatternMapper, ConnectivityRulePatternParameters};
use serde::{Deserialize, Serialize};

/// Connectivity Rule (Voxel to Voxel) that connects neurons by a pattern. Mirrors the connectome
/// side, which for now is a placeholder holding a single (source, destination) neuron pair
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRulePattern<FIQ: FeagiIndexQuantization> {
    pair: (CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRulePattern<FIQ> {
    pub fn new(pair: (CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)) -> Self {
        Self { pair }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleParameters<FIQ> for ConnectivityRulePattern<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Pattern;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type Mapper = ConnectivityRulePatternMapper<FIQ>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_mapper(
        &self,
        input_layout: &NeuronLayoutVoxel<FIQ>,
        output_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRulePatternMapper::init_generator(
            input_layout.clone(),
            output_layout.clone(),
            ConnectivityRulePatternParameters(self.pair),
        )
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::Pattern(container)
        )
    }

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &container.metadata
    }
}

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRuleParameters<FIQ> for ConnectivityRulePattern<FIQ> {}
