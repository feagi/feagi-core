pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;

use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::ConnectivityRule;
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_voxel::ConnectivityRuleAllToVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::single_voxel::ConnectivityRuleSingleVoxel;
use crate::basis::connectivity_rule::voxel_to_voxel::voxel_to_all::ConnectivityRuleVoxelToAll;

pub trait ConnectivityRuleVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRule<FIQ,MappingInputLayout=NeuronLayoutVoxel<FIQ>, MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
+ Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>>
{}


pub enum ConnectivityRuleVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    AllToVoxel(ConnectivityRuleAllToVoxel<FIQ>),
    SingleVoxel(ConnectivityRuleSingleVoxel<FIQ>),
    VoxelToAll(ConnectivityRuleVoxelToAll<FIQ>)
}

//region Internal

fn voxel_fits_within<FIQ: FeagiIndexQuantization>(
    voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    dims: &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
) -> bool {
    // Zipping stops after XYZ, since voxels have no density axis
    voxel.as_slice().iter().zip(dims.as_slice().iter())
        .all(|(position, size)| position.quant_to_usize() < size.quant_to_usize())
}

//endregion