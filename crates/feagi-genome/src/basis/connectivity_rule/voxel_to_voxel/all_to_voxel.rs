use serde::{Deserialize, Serialize};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::ConnectivityRule;
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleTypeVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};
use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;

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
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorAllToVoxel<FIQ>;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorAllToVoxel::new(*input_layout, *output_layout, self.destination)
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>> for ConnectivityRuleAllToVoxel<FIQ> {
    fn into(self) -> ConnectivityRuleVoxelToVoxelEnum<FIQ> {
        ConnectivityRuleVoxelToVoxelEnum::AllToVoxel(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleTypeVoxelToVoxel<FIQ> for ConnectivityRuleAllToVoxel<FIQ> {}

