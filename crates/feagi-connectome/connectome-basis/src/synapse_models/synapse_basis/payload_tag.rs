#[cfg(feature = "alloc")]
use core::marker::PhantomData;
#[cfg(feature = "alloc")]
use crate::synapse_models::synapse_basis::synaptogenesis::from_storage::SynaptogenesisByStorage;
use crate::synapse_models::synapse_basis::SynapseModel;
#[cfg(feature = "alloc")]
use crate::quantization_levels::FeagiIndexQuantization;

/// A tag selecting a kind of data held per synapse model and quantization, such as the stored
/// synapses of an axon bundle. A tag holds no data itself: the enums [`SMEnum`] and `SM*QuantEnum`
/// hold the data it selects
///
/// [`SMEnum`]: crate::synapse_models::synapse_models::SMEnum
pub trait SMPayloadTag {
    /// The data held for synapse model `SM`
    type Of<SM: SynapseModel>;
}

// NOTE: No generator or storage-or-generator tags exist yet, as `SynapseModel` has no
// `SynaptogenesisByGenerator` associated type (`NMNeurogenesisGeneratorTag` in neurogenesis)

/// Tag selecting the stored synapse data of an axon bundle
#[cfg(feature = "alloc")]
pub struct SMSynaptogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMPayloadTag for SMSynaptogenesisStorageTag<FIQ> {
    type Of<SM: SynapseModel> = SynaptogenesisByStorage<FIQ, SM>;
}

/// Tag for selecting axon bundle level properties of an axon bundle of a synapse model
pub struct SMAxonBundlePropertiesTag;

impl SMPayloadTag for SMAxonBundlePropertiesTag {
    type Of<SM: SynapseModel> = SM::AxonBundleDataProperties;
}
