pub mod pattern_all;
// Holds a heap allocated index list
#[cfg(feature = "alloc")]
pub mod pattern_certain_indexes;

use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::connectome_basis::neuron_layout::NeuronLayoutTag;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Defines which neurons get accessed. Contains the neuron layout and it must be equal to the one
/// in the burst engine of the given cortical index
pub trait NeuronPattern<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    fn get_contained_neuron_layout(&self) -> &<NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>;

    /// Get what neurons to edit. NOTE: We assume that this iterator will not exceed the max neuron count!
    fn iterate_neurons_indexes_to_edit(&self) -> impl Iterator<Item=CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>;
}

#[derive(Debug, thiserror::Error)]
pub enum NeuronPatternError {
    #[error("Neuron Layout of given Neuron Pattern does not match the one define for the engine!")]
    NonMatchingNeuronLayout,
}