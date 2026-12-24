use alloc::vec::Vec;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::neuron_models::model_basis::neurogenesis::by_generator::{NeurogenesisByGenerator, NeurogenesisOtherDataForStorageOf};
use crate::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::neuron_layout::{CorticalLayoutContextOf, NeuronLayoutParameters, NeuronLayoutOf};
use crate::neuron_models::model_basis::neurogenesis::validation::NeurogenesisValidationError;
use crate::neuron_models::model_basis::NeuronModel;
use crate::quantization_levels::FeagiIndexQuantization;



/// The saved neuron data of a cortical area, spawning it as it was. Taken from a running area or a
/// file, never from defaults. The size is checked during validation
#[derive(Clone, Debug, ::serde::Serialize, ::serde::Deserialize)]
// Every field is serializable through the traits of FIQ and NM, not the bounds serde infers
#[serde(bound = "")]
pub struct NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    neuron_layout: NeuronLayoutOf<FIQ, NM>,
    cortical_universal_properties: NeuronModelUniversalCorticalProperties<NM>,
    cortical_properties: NM::CorticalDataProperties,
    cortical_internal: NM::CorticalDataInternal,
    cortical_variance: NM::CorticalDataVariance,
    neuron_internal: Vec<NM::NeuronDataInternal>, // TODO dont use vec!
}

impl<FIQ, NM> NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    pub fn new(
        neuron_layout: NeuronLayoutOf<FIQ, NM>,
        cortical_universal_properties: NeuronModelUniversalCorticalProperties<NM>,
        cortical_properties: NM::CorticalDataProperties,
        cortical_internal: NM::CorticalDataInternal,
        cortical_variance: NM::CorticalDataVariance,
        neuron_internal: Vec<NM::NeuronDataInternal>,
    ) -> Self {
        Self {
            neuron_layout,
            cortical_universal_properties,
            cortical_properties,
            cortical_internal,
            cortical_variance,
            neuron_internal,
        }
    }

    /// Replaces everything that can be edited at the cortical level. The neurons stay as saved
    pub fn set_editable_cortical_properties(&mut self, properties: NeuronModelEditableCorticalProperties<NM>) {
        self.cortical_universal_properties = properties.universal_properties;
        self.cortical_properties = properties.cortical_properties;
        self.cortical_variance = properties.cortical_variance;
    }

    /// Creates the generator of this neuron model from this storage, with the other data it needs
    pub fn to_generator(&self, other_data: NeurogenesisOtherDataForStorageOf<FIQ, NM>) -> NM::NeurogenesisByGenerator<FIQ> {
        <NM::NeurogenesisByGenerator<FIQ> as NeurogenesisByGenerator<FIQ, NM>>::new_from_storage(self, other_data)
    }
}

impl<FIQ, NM> NeurogenesisMethod<FIQ, NM> for NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    fn get_neuron_layout(&self) -> &NeuronLayoutOf<FIQ, NM> {
        &self.neuron_layout
    }

    fn get_universal_cortical_properties(&self) -> &NeuronModelUniversalCorticalProperties<NM> {
        &self.cortical_universal_properties
    }

    fn get_model_cortical_properties(&self) -> &NM::CorticalDataProperties {
        &self.cortical_properties
    }

    fn get_model_cortical_internal(&self) -> &NM::CorticalDataInternal {
        &self.cortical_internal
    }

    fn get_model_cortical_variance(&self) -> &NM::CorticalDataVariance {
        &self.cortical_variance
    }

    fn into_model_cortical_data(self) -> (NM::CorticalDataProperties, NM::CorticalDataInternal) {
        (self.cortical_properties, self.cortical_internal)
    }

    fn check_against_layout(&self, layout: &NeuronLayoutOf<FIQ, NM>) -> Result<(), NeurogenesisValidationError> {
        if layout.get_number_neurons_to_allocate_for().quant_to_usize() != self.neuron_internal.len() {
            return Err(NeurogenesisValidationError::StorageSizeMismatch);
        }
        Ok(())
    }

    fn spawn_neuron_data_at(
        &self,
        layout: &NeuronLayoutOf<FIQ, NM>,
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> (NM::NeuronDataInternal, NM::NeuronDataScratch) {
        let internal = self.neuron_internal[index.quant_to_usize()].clone();
        let scratch = NM::generate_neuron_scratch(index, layout, &internal);
        (internal, scratch)
    }
}


