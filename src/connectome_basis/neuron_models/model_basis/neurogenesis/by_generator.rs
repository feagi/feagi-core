#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::de::DeserializeOwned;
use serde::Serialize;


/// The saveable data a cortical area is generated from, rather than read back from storage. Its
/// start data is the generator's own, not set by the cortical type
pub trait NeurogenesisByGenerator<FIQ, NM>: NeurogenesisMethod<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel
{
    // new() gets defined by the impl itself

    /// Replaces everything that can be edited at the cortical level
    fn set_editable_cortical_properties(&mut self, properties: NeuronModelEditableCorticalProperties<NM>);

    /// The start data of this generator, which a storage made from it keeps
    type OtherDataNeededForFromStorage: Clone + core::fmt::Debug + Serialize + DeserializeOwned + Send + Sync;

    fn start_data(&self) -> Self::OtherDataNeededForFromStorage;

    #[cfg(feature = "alloc")]
    fn new_from_storage(
        storage: &NeurogenesisByStorage<FIQ, NM>,
        other_data: Self::OtherDataNeededForFromStorage
    ) -> Self;
}

/// The other data the generator of neuron model `NM` needs to be created from storage
pub type NeurogenesisOtherDataForStorageOf<FIQ, NM> =
    <<NM as NeuronModel>::NeurogenesisByGenerator<FIQ> as NeurogenesisByGenerator<FIQ, NM>>::OtherDataNeededForFromStorage;



