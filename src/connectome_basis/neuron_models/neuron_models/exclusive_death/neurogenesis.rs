//! How the scratch and variance data of `ExclusiveDeath` neurons is generated: the
//! `NeuronModel::NeurogenesisScratchVarianceDefaults` of every quantization level of the model. Its
//! `NeuronModel::NeurogenesisByGenerator` is the shared `NeurogenesisGeneratorUniformDefault`
// TODO these are stubs, fill them in

use crate::connectome_basis::neuron_models::model_basis::neurogenesis::scratch_variance_defaults::NeurogenesisScratchVarianceDefaults;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::NMExclusiveDeathTrait;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::{NMExclusiveDeathDataCorticalVariance, NMExclusiveDeathDataNeuronVariance};
use core::marker::PhantomData;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataVarianceSpecification;
use crate::connectome_basis::neuron_layout::NeuronLayoutOf;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

//region Scratch Variance Defaults

/// Generates the scratch and variance data of `ExclusiveDeath` neurons
#[derive(Clone, Debug)]
pub struct ExclusiveDeathScratchVarianceDefaults<FIQ, NM>(PhantomData<fn() -> (FIQ, NM)>);

impl<FIQ, NM> NeurogenesisScratchVarianceDefaults<FIQ, NM> for ExclusiveDeathScratchVarianceDefaults<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NMExclusiveDeathTrait,
{
    fn static_get_cortical_scratch(
        _layout: &NeuronLayoutOf<FIQ, NM>,
        _cortical_properties: &NM::CorticalDataProperties,
        _cortical_internal: &NM::CorticalDataInternal,
    ) -> NM::CorticalDataScratch {
        NM::CorticalDataScratch::new() // no fields
    }

    fn static_get_neuron_scratch(
        _index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        _layout: &NeuronLayoutOf<FIQ, NM>,
        _internal_neuron_data: &NM::NeuronDataInternal,
    ) -> NM::NeuronDataScratch {
        NM::NeuronDataScratch::new() // no fields
    }

    /// The variance the model's cortical variance gives the neuron
    fn static_get_neuron_variance(
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        layout: &NeuronLayoutOf<FIQ, NM>,
        variance: &NM::CorticalDataVariance,
    ) -> NM::NeuronDataVariance {
        variance.neuron_variance_at::<FIQ>(layout, index)
    }
}

impl<NM: NMExclusiveDeathTrait> CorticalDataVarianceSpecification<NM> for NMExclusiveDeathDataCorticalVariance<NM> {
    fn neuron_variance_at<FIQ: FeagiIndexQuantization>(
        &self,
        _layout: &NeuronLayoutOf<FIQ, NM>,
        _index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> NMExclusiveDeathDataNeuronVariance<NM> {
        NMExclusiveDeathDataNeuronVariance::new()
    }
}

//endregion
