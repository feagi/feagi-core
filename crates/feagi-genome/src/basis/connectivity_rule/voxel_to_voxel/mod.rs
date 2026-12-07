pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;

use feagi_basis::collections::spatial_helpers::axis_order::AxisOrderDecrementing;
use feagi_basis::collections::spatial_helpers::spatial_index_context::SpatialHelper;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions, DimensionalCorticalAreaNeuronCoordinates};
use feagi_basis::prelude::{QuantizedUnsignedIntegerTrait, SpatialCoordinate};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::ConnectivityRule;
use crate::basis::connectivity_rule::voxel_to_voxel::single_voxel::ConnectivityRuleSingleVoxel;

pub trait ConnectivityRuleVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRule<FIQ,MappingInputLayout=NeuronLayoutVoxel<FIQ>, MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
+ Into<ConnectivityRuleVoxelToVoxelEnum<FIQ>>
{

}



pub enum ConnectivityRuleVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    SingleVoxel(ConnectivityRuleSingleVoxel<FIQ>)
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

/// Adds a density position to a voxel, giving the coordinates of one neuron within it
fn neuron_coordinates<FIQ: FeagiIndexQuantization>(
    voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    density_position: usize,
) -> DimensionalCorticalAreaNeuronCoordinates<FIQ::NeuronIndexQuant> {
    let [x, y, z] = voxel.as_slice();
    SpatialCoordinate::new_coordinate([
        x.deref(),
        y.deref(),
        z.deref(),
        FIQ::NeuronIndexQuant::quant_from_usize_unchecked(density_position),
    ])
}

/// Spatial helper matching the index ordering of [`NeuronLayoutVoxel`]
type VoxelIndexHelper<FIQ> = SpatialHelper<
    <FIQ as FeagiIndexQuantization>::NeuronIndexQuant,
    AxisOrderDecrementing<4>,
    4,
>;

fn voxel_index_helper<FIQ: FeagiIndexQuantization>(
    dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
) -> VoxelIndexHelper<FIQ> {
    SpatialHelper::new(dims)
}

/// Local index of the neuron at the given density position within a voxel.
/// Does NOT check that the voxel fits the helper's dimensions!
fn neuron_index<FIQ: FeagiIndexQuantization>(
    helper: &VoxelIndexHelper<FIQ>,
    voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    density_position: usize,
) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexQuant> {
    let coordinates = neuron_coordinates::<FIQ>(voxel, density_position);
    CorticalAreaNeuronLocalIndex::new(helper.coordinate_to_linear(&coordinates))
}

//endregion