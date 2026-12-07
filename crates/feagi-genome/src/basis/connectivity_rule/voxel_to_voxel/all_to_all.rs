use feagi_connectome::connectome_basis::connectivity_generator::ConnectivityGeneratorInitError;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::connectivity_generator::voxel_to_voxel::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use crate::basis::connectivity_rule::{ConnectivityRule, InnateConnectivityRuleType};
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleTypeVoxelToVoxel, ConnectivityRuleVoxelToVoxelEnum};
use crate::genome::containers::GenomeObjectMetadata;

/// Connectivity Rule (Voxel to Voxel) that connects every neuron of every voxel of a source area
/// to every neuron of every voxel of a destination area. Extremely expensive. No Parameters
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ConnectivityRuleVoxelAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRule<FIQ> for ConnectivityRuleVoxelAllToAll {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
    type Generator = ConnectivityGeneratorVoxelAllToAll<FIQ>;

    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError> {
        ConnectivityGeneratorVoxelAllToAll::new(*input_layout, *output_layout)
    }
}

impl<FIQ: FeagiIndexQuantization> InnateConnectivityRuleType<FIQ> for ConnectivityRuleVoxelAllToAll {

    fn get_metadata() -> GenomeObjectMetadata {
        GenomeObjectMetadata {
            name: "All to All".to_string(),
            description: "Maps all neurons from a cortical area to all voxels of another. Very expensive".to_string() }
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>> for ConnectivityRuleVoxelAllToAll {
    fn into(self) -> ConnectivityRuleVoxelToVoxelEnum<FIQ> {
        // The rule has no parameters, so the variant carries nothing
        ConnectivityRuleVoxelToVoxelEnum::AllToAll
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleTypeVoxelToVoxel<FIQ> for ConnectivityRuleVoxelAllToAll {}

