use crate::basis::connectivity_rule::ConnectivityRuleType;
use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Debug};
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::single_voxel::ConnectivityGeneratorSingleVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleTypeVoxelToVoxel, UserDefinedConnectivityRuleTypeVoxelToVoxelEnum};

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of a single given voxel in the
/// source area to every neuron of a single given voxel in the destination area.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleSingleVoxel<FIQ: FeagiIndexQuantization> {
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleSingleVoxel<FIQ> {
    pub fn new(
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    ) -> Self {
        Self { source, destination }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleType<FIQ>
    for ConnectivityRuleSingleVoxel<FIQ>
{
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorSingleVoxel<FIQ>;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorSingleVoxel::new(*input_layout, *output_layout, self.source, self.destination)
    }
}

impl<FIQ: FeagiIndexQuantization> Into<UserDefinedConnectivityRuleTypeVoxelToVoxelEnum<FIQ>> for ConnectivityRuleSingleVoxel<FIQ> {
    fn into(self) -> UserDefinedConnectivityRuleTypeVoxelToVoxelEnum<FIQ> {
        UserDefinedConnectivityRuleTypeVoxelToVoxelEnum::SingleVoxel(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleTypeVoxelToVoxel<FIQ> for ConnectivityRuleSingleVoxel<FIQ> {}
