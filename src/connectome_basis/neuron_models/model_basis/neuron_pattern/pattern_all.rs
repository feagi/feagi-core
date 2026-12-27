use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutTag};
use crate::connectome_basis::neuron_models::model_basis::neuron_pattern::NeuronPattern;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

// TODO this may not be correct for all layouts?

/// Iterates over all neurons of a cortical area's layout
pub struct NeuronPatternAll<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    layout: <NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>
}

impl<FIQ, NM> NeuronPatternAll<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    pub fn new(layout: <NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>) -> Self {
        Self { layout }
    }
}

impl<FIQ, NM> NeuronPattern<FIQ, NM> for NeuronPatternAll<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    fn get_contained_neuron_layout(&self) -> &<NM::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ> {
        &self.layout
    }

    fn iterate_neurons_indexes_to_edit(&self) -> impl Iterator<Item=CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>> {
        let number_neurons = self.layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let range = 0..number_neurons;
        range.map(move |i | {
            let index= &CorticalAreaNeuronLocalIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(i);
            *index
        })
    }
}

