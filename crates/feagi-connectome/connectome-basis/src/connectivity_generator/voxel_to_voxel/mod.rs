pub mod single_voxel;
pub mod all_to_voxel;
pub mod voxel_to_all;
pub mod all_to_all;
pub mod vector;

use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use crate::connectivity_generator::{ConnectivityGenerator, LocalNeuronIndexPair};
use crate::neuron_models::model_basis::neuron_layout::NeuronLayout;
use crate::neuron_models::model_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::{AxonBundleLocalSynapseCount, SynapseCount};

// TODO check quant checks, as we are crossing between neuron and synapse quants here!

/// Connectivity generator that connects a voxel layout area to a voxel layout area.
/// Validation must be done by the constructor, the generator functions must never fail
pub trait ConnectivityGeneratorVoxelToVoxel<FIQ: FeagiIndexQuantization>:
ConnectivityGenerator<FIQ, MappingInputLayout=NeuronLayoutVoxel<FIQ>,MappingOutputLayout=NeuronLayoutVoxel<FIQ>>
{
    /// The layout of the source area, which owns its dimensions and index ordering
    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    /// The layout of the destination area, which owns its dimensions and index ordering
    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ>;

    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;

    /// How many neurons pairs were skipped as their source or destination voxel does not fit the
    /// given layouts, and so generate no neuron pairs
    fn number_skipped_neuron_pairs(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant>;

    fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item=LocalNeuronIndexPair<FIQ>>;

    fn source_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.source_layout().get_cortical_layout_context()
    }

    fn destination_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        self.destination_layout().get_cortical_layout_context()
    }
}
