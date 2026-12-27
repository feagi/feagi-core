use serde::{Deserialize, Serialize};
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutError, NeuronLayoutTag, NeuronLayoutEnum, CorticalLayoutContextEnum};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// General linear layout
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeuronLayoutLinear<FIQ: FeagiIndexQuantization> {
    neuron_count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutLinear<FIQ> {
    pub fn new(neuron_count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>) -> Self {
        Self { neuron_count }
    }
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutParameters<FIQ> for NeuronLayoutLinear<FIQ> {
    type CorticalLevelContext = CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>;
    type NeuronLevelContext = CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>;

    // yes these are trivial lol
    
    fn get_cortical_layout_context(&self) -> Self::CorticalLevelContext {
        self.neuron_count
    }

    fn get_neuron_layout_context(&self, neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Result<Self::NeuronLevelContext, NeuronLayoutError> {
        Ok(neuron_index.clone())
    }

    fn get_neuron_layout_context_unchecked(&self, neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Self::NeuronLevelContext {
        neuron_index.clone() // nothing to check anyways
    }

    fn get_number_neurons_to_allocate_for(&self) -> CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant> {
        self.neuron_count
    }

    fn into_enum(self) -> NeuronLayoutEnum<FIQ> {
        NeuronLayoutEnum::Linear(self)
    }

    fn ref_from_enum(layout: &NeuronLayoutEnum<FIQ>) -> Option<&Self> {
        layout.as_linear()
    }

    fn copy_cortical_layout_context_as_enum(&self) -> CorticalLayoutContextEnum<FIQ> {
        CorticalLayoutContextEnum::Linear(self.get_cortical_layout_context())
    }
}

impl<FIQ: FeagiIndexQuantization> From<NeuronLayoutLinear<FIQ>> for NeuronLayoutEnum<FIQ> {
    fn from(layout: NeuronLayoutLinear<FIQ>) -> Self {
        layout.into_enum()
    }
}



/// Neuron Layout Type of SingleSteppedDynamic
#[derive(Copy, Clone, Debug)]
pub struct NeuronLayoutTagLinear;

impl NeuronLayoutTag for NeuronLayoutTagLinear {
    type Layout<FIQ: FeagiIndexQuantization> = NeuronLayoutLinear<FIQ>;
}




/*
/// No restrictions for the single stepped dynamic neuron layout. Its already formless
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeuronLayoutRestrictorSingleSteppedDynamicUnbound<FIQ: FeagiIndexQuantization>(core::marker::PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> NeuronLayoutRestrictor<FIQ> for NeuronLayoutRestrictorSingleSteppedDynamicUnbound<FIQ>
{
    type NeuronLayout = NeuronLayoutLinear<FIQ>;

    fn validate_cortical_context(context: &<Self::NeuronLayout as NeuronLayoutParameters<FIQ>>::CorticalLevelContext) -> Result<(), NeuronLayoutError> {
        if context.is_zero() {
            Err(NeuronLayoutError::EmptyNeuronLayout)
        } else {
            Ok(())
        }

    }
    
    fn validate_and_create_neuron_layout(context: <Self::NeuronLayout as NeuronLayoutParameters<FIQ>>::CorticalLevelContext) -> Result<Self::NeuronLayout, NeuronLayoutError> {
        Self::validate_cortical_context(&context)?;
        Ok(NeuronLayoutLinear {neuron_count: context})
    }
}


 */


