use std::fmt::Debug;
use std::task::Context;
use serde::de::DeserializeOwned;
use serde::Serialize;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_connectome::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutChangePolicy};
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Genome level property that defines how a cortical area lays out its neurons
pub trait CorticalArrangement<FIQ: FeagiIndexQuantization>:
Sized + Debug + Clone + Serialize + DeserializeOwned + PartialEq + Send
{
    /// What type of neuron layout for the neuron model gets generated as a result
    type ToNeuronLayout: NeuronLayoutParameters<FIQ>;



    fn generate_neuron_layout(&self) -> Self::ToNeuronLayout;

    /// Get how the neurons layout / arrangement may prompt its own change
    fn get_neuron_layout_change_policy() -> NeuronLayoutChangePolicy {
        Self::ToNeuronLayout::CHANGE_POLICY
    }
}



/// A subset of `CorticalArrangement` where neurons are arranged in some 3D voxel pattern
pub trait DimensionalCorticalArrangement<FIQ: FeagiIndexQuantization>:
CorticalArrangement<FIQ, ToNeuronLayout=NeuronLayoutVoxel<FIQ>>
{
    /// What are the dimensions of the cortical area being represented
    fn get_cortical_dimensions(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>;
}
