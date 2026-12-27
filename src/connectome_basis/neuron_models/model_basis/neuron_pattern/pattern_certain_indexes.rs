use alloc::vec::Vec;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::connectome_basis::neuron_layout::NeuronLayoutTag;
use crate::connectome_basis::neuron_models::model_basis::neuron_pattern::{NeuronPattern, NeuronPatternError};
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

pub struct NeuronPatternCertainIndexes<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    layout: <NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
    indexes: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>
}

impl<FIQ, NM> NeuronPatternCertainIndexes<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    pub fn new(
        layout: <NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
        indexes: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>) -> Result<Self, NeuronPatternError> {
        // TODO check first that no index is out of range!
        Ok(Self { layout, indexes })
    }
}

impl<FIQ, NM> NeuronPattern<FIQ, NM> for NeuronPatternCertainIndexes<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    fn get_contained_neuron_layout(&self) -> &<NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ> {
        &self.layout
    }

    fn iterate_neurons_indexes_to_edit(&self) -> impl Iterator<Item=CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>> {
        self.indexes.iter().copied()
    }
}