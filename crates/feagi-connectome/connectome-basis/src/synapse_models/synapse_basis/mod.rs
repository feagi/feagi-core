pub mod payload_tag;
pub mod synaptogenesis;

use crate::synapse_models::synapse_basis::payload_tag::SMPayloadTag;
use crate::synapse_models::synapse_models::{SMEnum, SynapseModelEnumConversionError};

use crate::neuron_layout::NeuronLayoutTag;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::model_data::{AxonBundleDataInternalSpecification, AxonBundleDataPropertiesSpecification, AxonBundleDataScratchSpecification, SynapseDataInternalSpecification, SynapseDataScratchSpecification};

pub trait SynapseModel: Clone + core::fmt::Debug + Sized {

    /// What type of layout the source area(s) is allowed to have
    type SourceAreaLayoutTagRestriction: NeuronLayoutTag;

    /// What type of layout the destination area is allowed to have
    type DestinationAreaLayoutTagRestriction: NeuronLayoutTag;

    /// The axon bundle level data that should be exposed to genome developers. Not mutable during
    /// axon bundle  processing
    type AxonBundleDataProperties: AxonBundleDataPropertiesSpecification<Self>;
    /// The axon bundle level data that is for mutable internal processing, will not be
    /// exposed to genome developers but is saved in the connectome
    type AxonBundleDataInternal: AxonBundleDataInternalSpecification<Self>;
    /// The axon bundle level data that is used for runtime processing, is not exposed to
    /// genome developers nor is it saved (starts clean with every init)
    type AxonBundleDataScratch: AxonBundleDataScratchSpecification<Self>;

    /// The per synapse level data that should be saved to the connectome
    type SynapseDataInternal: SynapseDataInternalSpecification<Self>;
    /// The per synapse level data that should not be saved to the connectome
    /// (starts clean with every init)
    type SynapseDataScratch: SynapseDataScratchSpecification<Self>;

    /// The Quant Kind enum for this synapse model
    type QuantKind: core::fmt::Debug;

    /// The Quant of this model represented as the Quant Kind Enum wrapper
    const QUANT_KIND: Self::QuantKind;

    /// The `SM*QuantEnum` enum of this synapse model, holding the data of payload tag `P` for any
    /// of the model's quantizations
    type QuantEnum<P: SMPayloadTag>: Into<SMEnum<P>> + TryFrom<SMEnum<P>>;

    /// Wraps data of this synapse model and quantization into the model's quant enum
    fn wrap<P: SMPayloadTag>(data: P::Of<Self>) -> Self::QuantEnum<P>;

    /// Unwraps data of this synapse model and quantization from the model's quant enum, failing if
    /// the enum holds a different quantization
    fn try_unwrap<P: SMPayloadTag>(quant_enum: Self::QuantEnum<P>) -> Result<P::Of<Self>, SynapseModelEnumConversionError<Self::QuantKind>>;
}

/// Names one synapse model as a whole, across its quantization levels
pub trait SynapseModelTag {
    
}

/// This marker trait is used to implement per synapse model dynamics per burst engine
/// backend. It is to be extended with a synapse subtype trait due to the radical difference
/// in synapse models
pub trait SynapseBurstEngineDynamics<FIQ, SM>
where 
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel
{}

pub mod wrapped_indexing {
    use feagi_basis::create_wrapped_quantized_unsigned_integer;

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of an axon bundle within a burst engine
        pub EngineAxonBundleIndex
    );
    
    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of an axon bundle within a model and quantization
        pub SynapseModelAxonBundleQuantIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a synapse within a burst engine
        pub EngineSynapseIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a synapse within a model and quantization
        pub SynapseModelSynapseQuantIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Index of a synapse within an Axon Bundle
        pub AxonBundleLocalSynapseIndex
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Number of synapses within an Axon Bundle
        pub AxonBundleLocalSynapseCount
    );

    create_wrapped_quantized_unsigned_integer!(
        /// Number of synapses in general
        pub SynapseCount
    );

    /*
    create_wrapped_quantized_unsigned_integer!(
    /// Index of a synapse relative to its Axon Bundle
    pub AxonBundleSynapseLocalIndex
);





     */
}