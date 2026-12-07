pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;

use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions, DimensionalCorticalAreaNeuronCoordinates};
use feagi_basis::prelude::{QuantizedUnsignedIntegerTrait, SpatialCoordinate};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use crate::connectivity_generator::{ConnectivityGenerator, LocalNeuronIndexPair};
use crate::neuron_model::neuron_layout::NeuronLayout;
use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;

/// Connectivity generator that connects a voxel layout area to a voxel layout area.
/// Validation must be done by the constructor, the generator functions must never fail
pub trait ConnectivityGeneratorVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityGenerator<FIQ, MappingInputLayout=NeuronLayoutVoxel<FIQ>,MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
{
    /// The layout of the source area, which owns its dimensions and index ordering
    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// The layout of the destination area, which owns its dimensions and index ordering
    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    fn source_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant> {
        self.source_layout().get_cortical_layout_context()
    }

    fn destination_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant> {
        self.destination_layout().get_cortical_layout_context()
    }

    fn number_of_neuron_pairs(&self) -> &AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>;

    /// How many of the rule's elements do not fit the given dimensions, and so generate no pairs
    fn number_of_skipped_elements(&self) -> usize;

    fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item=LocalNeuronIndexPair<FIQ>>;
}


//region Internal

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

/// Local index of the neuron at the given density position within a voxel, using the layout's
/// own index ordering. Does NOT check that the voxel fits the layout's dimensions!
fn neuron_index<FIQ: FeagiIndexQuantization>(
    layout: &NeuronLayoutVoxel<FIQ>,
    voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    density_position: usize,
) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexQuant> {
    layout.neuron_coordinates_to_index(&neuron_coordinates::<FIQ>(voxel, density_position))
}

//endregion