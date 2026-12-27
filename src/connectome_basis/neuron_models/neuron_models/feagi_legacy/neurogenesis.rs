//! How the scratch and variance data of `FeagiLegacy` neurons is generated: the
//! `NeuronModel::NeurogenesisScratchVarianceDefaults` of every quantization level of the model. Its
//! `NeuronModel::NeurogenesisByGenerator` is the shared `NeurogenesisGeneratorUniformDefault`
// TODO these are stubs, fill them in

use crate::connectome_basis::neuron_models::model_basis::neurogenesis::scratch_variance_defaults::NeurogenesisScratchVarianceDefaults;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronVariance};
use core::marker::PhantomData;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataVarianceSpecification;
use crate::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutOf};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

//region Scratch Variance

/// Generates the scratch and variance data of `FeagiLegacy` neurons
#[derive(Clone, Debug)]
pub struct FeagiLegacyScratchVarianceDefaults<FIQ, NM>(PhantomData<fn() -> (FIQ, NM)>);

impl<FIQ, NM> NeurogenesisScratchVarianceDefaults<FIQ, NM> for FeagiLegacyScratchVarianceDefaults<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NMFeagiLegacyTrait,
{
    fn static_get_cortical_scratch(
        _layout: &NeuronLayoutOf<FIQ, NM>,
        _cortical_properties: &NM::CorticalDataProperties,
        _cortical_internal: &NM::CorticalDataInternal,
    ) -> NM::CorticalDataScratch {
        NM::CorticalDataScratch::default() // no fields
    }

    fn static_get_neuron_scratch(
        _index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        _layout: &NeuronLayoutOf<FIQ, NM>,
        _internal_neuron_data: &NM::NeuronDataInternal,
    ) -> NM::NeuronDataScratch {
        NM::NeuronDataScratch::default() // the leak state starts from nothing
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

impl<NM: NMFeagiLegacyTrait> CorticalDataVarianceSpecification<NM> for NMFeagiLegacyDataCorticalVariance<NM> {
    fn neuron_variance_at<FIQ: FeagiIndexQuantization>(
        &self,
        layout: &NeuronLayoutOf<FIQ, NM>,
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> NMFeagiLegacyDataNeuronVariance<NM> {
        let coordinates = layout
            .get_neuron_layout_context(index)
            .expect("Neuron index during neurogenesis must come from this layout"); // TODO Address This Properly
        let [x, y, z, _d] = coordinates.as_slice();

        let firing_threshold_offset = self.firing_threshold_increment_x * CorticalAreaNeuronPotential::from_quantized_unsigned_integer(*x)
            + self.firing_threshold_increment_y * CorticalAreaNeuronPotential::from_quantized_unsigned_integer(*y)
            + self.firing_threshold_increment_z * CorticalAreaNeuronPotential::from_quantized_unsigned_integer(*z);

        NMFeagiLegacyDataNeuronVariance { firing_threshold_offset }
    }
}

//endregion
