use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainer, ConnectivityRuleContainerEnum, ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleFlags, ConnectivityRuleLegacyType, ConnectivityRuleParameters, UserDefinedConnectivityRuleParameters};
use crate::data::containers::GenomeObjectMetadata;
use feagi_basis::voxels::CorticalAreaVoxelLinearIndex;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::ConnectivityRuleVectorElement;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{ConnectivityRuleVector as ConnectivityRuleVectorMapper, ConnectivityRuleVectorParameters};
use serde::{Deserialize, Serialize};

/// Connectivity Rule (Voxel to Voxel) that connects every source voxel to the destination voxel
/// at each given offset
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleVector<FIQ: FeagiIndexQuantization> {
    offsets: Vec<ConnectivityRuleVectorOffset<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVector<FIQ> {
    pub fn new(offsets: Vec<ConnectivityRuleVectorOffset<FIQ>>) -> Self {
        Self { offsets }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleParameters<FIQ> for ConnectivityRuleVector<FIQ> {
    const IS_INNATE: bool = false;
    const LEGACY_TYPE: ConnectivityRuleLegacyType = ConnectivityRuleLegacyType::Vector;
    const INITIAL_FLAGS: ConnectivityRuleFlags = ConnectivityRuleFlags::new(0);
    type Mapper = ConnectivityRuleVectorMapper<FIQ>;
    type SavedMetadata = GenomeObjectMetadata;

    fn spawn_mapper(
        &self,
        input_layout: &NeuronLayoutVoxel<FIQ>,
        output_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleVectorMapper::init_generator(
            input_layout.clone(),
            output_layout.clone(),
            ConnectivityRuleVectorParameters(self.offsets.iter().map(ConnectivityRuleVectorOffset::to_mapper_element).collect()),
        )
    }

    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ> {
        ConnectivityRuleContainerEnum::VoxelToVoxel(
            ConnectivityRuleContainerVoxelToVoxelEnum::Vector(container)
        )
    }

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata {
        &container.metadata
    }
}

impl<FIQ: FeagiIndexQuantization> UserDefinedConnectivityRuleParameters<FIQ> for ConnectivityRuleVector<FIQ> {}

/// One offset of a vector rule. Each axis is (is positive, distance)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleVectorOffset<FIQ: FeagiIndexQuantization> {
    pub x: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>),
    pub y: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>),
    pub z: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>),
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVectorOffset<FIQ> {
    fn to_mapper_element(&self) -> ConnectivityRuleVectorElement<FIQ> {
        ConnectivityRuleVectorElement { x: self.x, y: self.y, z: self.z }
    }
}
