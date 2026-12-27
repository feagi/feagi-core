//! A neurogenesis generator starting every neuron of a cortical area from the same values. Any
//! neuron model may use it as its `NeuronModel::NeurogenesisByGenerator`. Cortical types fill in
//! their own defaults. This is a very common generator

use crate::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::connectome_basis::neuron_layout::{CorticalLayoutContextOf, NeuronLayoutOf};
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// What a `NeurogenesisGeneratorUniformDefault` starts a new area and its neurons with
#[derive(Clone, Debug, ::serde::Serialize, ::serde::Deserialize)]
#[serde(bound = "")]
pub struct NeurogenesisStartData<NM: NeuronModel> {
    pub cortical_internal: NM::CorticalDataInternal,
    pub neuron_internal: NM::NeuronDataInternal,
}

/// Probably the most common shared cortical area generator. Every neuron starts with the same
/// internal data. Its scratch and variance data come from the model's
/// `NeuronModel::NeurogenesisScratchVarianceDefaults`
#[derive(Clone, Debug, ::serde::Serialize, ::serde::Deserialize)]
// Every field is serializable through the traits of FIQ and NM, not the bounds serde infers
#[serde(bound = "")]
pub struct NeurogenesisGeneratorUniformDefault<FIQ: FeagiIndexQuantization, NM: NeuronModel> {
    /// Cortical level data used by all models
    pub universal_properties: NeuronModelUniversalCorticalProperties<NM>,
    pub neuron_layout: NeuronLayoutOf<FIQ, NM>,
    pub cortical_properties: NM::CorticalDataProperties,
    pub cortical_internal: NM::CorticalDataInternal,
    pub cortical_variance: NM::CorticalDataVariance,
    /// The internal data every neuron of the area starts with
    pub neuron_internal: NM::NeuronDataInternal,
}

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeurogenesisMethod<FIQ, NM> for NeurogenesisGeneratorUniformDefault<FIQ, NM> {
    fn get_neuron_layout(&self) -> &NeuronLayoutOf<FIQ, NM> {
        &self.neuron_layout
    }


    fn get_universal_cortical_properties(&self) -> &NeuronModelUniversalCorticalProperties<NM> {
        &self.universal_properties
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

    fn spawn_neuron_data_at(
        &self,
        layout: &NeuronLayoutOf<FIQ, NM>,
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> (NM::NeuronDataInternal, NM::NeuronDataScratch) {
        let internal = self.neuron_internal.clone();
        let scratch = NM::generate_neuron_scratch(index, layout, &internal);
        (internal, scratch)
    }
}

#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeurogenesisByGenerator<FIQ, NM> for NeurogenesisGeneratorUniformDefault<FIQ, NM> {
    fn set_editable_cortical_properties(&mut self, properties: NeuronModelEditableCorticalProperties<NM>) {
        self.universal_properties = properties.universal_properties;
        self.cortical_properties = properties.cortical_properties;
        self.cortical_variance = properties.cortical_variance;
    }

    type OtherDataNeededForFromStorage = NeurogenesisStartData<NM>;

    fn start_data(&self) -> NeurogenesisStartData<NM> {
        NeurogenesisStartData {
            cortical_internal: self.cortical_internal.clone(),
            neuron_internal: self.neuron_internal.clone(),
        }
    }

    #[cfg(feature = "alloc")]
    fn new_from_storage(storage: &NeurogenesisByStorage<FIQ, NM>, start: Self::OtherDataNeededForFromStorage) -> Self {
        Self {
            universal_properties: storage.get_universal_cortical_properties().clone(),
            neuron_layout: storage.get_neuron_layout().clone(),
            cortical_properties: storage.get_model_cortical_properties().clone(),
            cortical_internal: start.cortical_internal,
            cortical_variance: storage.get_model_cortical_variance().clone(),
            neuron_internal: start.neuron_internal,
        }
    }
}