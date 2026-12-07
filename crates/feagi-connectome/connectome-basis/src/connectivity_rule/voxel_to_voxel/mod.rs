use crate::connectivity_rule::{AxonBundleSynapseLocalCount, ConnectivityRule};
use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions, DimensionalCorticalAreaNeuronCoordinates};
use feagi_basis::prelude::{QuantizedUnsignedIntegerTrait, SpatialCoordinate};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_basis::collections::spatial_helpers::axis_order::AxisOrderDecrementing;
use feagi_basis::collections::spatial_helpers::spatial_index_context::SpatialHelper;
use crate::connectivity_rule::voxel_to_voxel::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use crate::connectivity_rule::voxel_to_voxel::single_voxel::{ConnectivityGeneratorSingleVoxel, ConnectivityRuleSingleVoxel};
use crate::connectivity_rule::voxel_to_voxel::voxel_to_all::{ConnectivityGeneratorVoxelToAll, ConnectivityRuleVoxelToAll};

//pub mod vector;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod single_voxel;

/// Connectivity rule that connects a voxel layout area to a voxel layout area
pub trait ConnectivityRuleVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityRule<
    FIQ,
    MappingInputLayout=NeuronLayoutVoxel<FIQ>,
    MappingOutputLayout=NeuronLayoutVoxel<FIQ>
>
{
    type Generator: ConnectivityGeneratorVoxelToVoxel<FIQ>;

    // NOTE: Take ownership (copy) of the dims since it would otherwise have a separate lifetime
    // which would be annoying to deal with

    fn spawn_generator
    (
        &self,
        source_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
        destination_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
    ) -> Result<Self::Generator, ConnectivityGeneratorVoxelToVoxelError>;
}

/// Connectivity generator that connects a voxel layout area to a voxel layout area.
/// Validation must be done by the constructor, the generator functions must never fail
pub trait ConnectivityGeneratorVoxelToVoxel<FIQ: FeagiIndexQuantization> {
    fn source_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>;

    fn destination_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>;

    fn number_of_neuron_pairs(&self) -> &AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>;

    /// How many of the rule's elements do not fit the given dimensions, and so generate no pairs
    fn number_of_skipped_elements(&self) -> usize;

    fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item=LocalNeuronIndexPair<FIQ>>;
}

#[repr(u8)]
pub enum ConnectivityGeneratorVoxelToVoxelEnum<FIQ: FeagiIndexQuantization> {
    SingleVoxel(ConnectivityGeneratorSingleVoxel<FIQ>) = 0,
    AllToVoxel(ConnectivityGeneratorAllToVoxel<FIQ>) = 1,
    VoxelToAll(ConnectivityGeneratorVoxelToAll<FIQ>) = 2,
}


#[derive(Debug, thiserror::Error)]
pub enum ConnectivityGeneratorVoxelToVoxelError {
    #[error("Source voxel lies outside the source area dimensions")]
    SourceOutOfBounds,
    #[error("Destination voxel lies outside the destination area dimensions")]
    DestinationOutOfBounds,
    #[error("Number of synapses to generate exceeds the synapse index quantization")]
    TooManySynapses,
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