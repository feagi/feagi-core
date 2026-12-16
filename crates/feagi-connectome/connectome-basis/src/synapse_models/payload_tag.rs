use core::marker::PhantomData;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::SynapseModelDefinition;

/// A tag selecting a kind of data held per synapse model and quantization
pub trait SMPayloadTag {
    /// The data held for synapse model `SM`
    type Of<SM: SynapseModelDefinition>;
}



/*
/// Tag selecting the stored synapse data of an axon bundle
#[cfg(feature = "alloc")]
pub struct SMSynaptogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMPayloadTag for SMSynaptogenesisStorageTag<FIQ> {
    type Of<SM: SynapseModelDefinition> = SynaptogenesisByStorage<FIQ, SM>;
}

/// Tag for selecting axon bundle level properties of an axon bundle of a synapse model
pub struct SMAxonBundlePropertiesTag;

impl SMPayloadTag for SMAxonBundlePropertiesTag {
    type Of<SM: SynapseModelDefinition> = SM::AxonBundleDataProperties;
}

 */