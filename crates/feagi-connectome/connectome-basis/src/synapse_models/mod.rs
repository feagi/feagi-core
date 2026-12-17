use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::Serialize;
use crate::quantization_levels::FeagiIndexQuantization;

pub mod implementations;
pub mod voxel_to_voxel;
pub mod payload_tag;
//pub mod synapse_basis;

/// The base definition that makes up a synapse model. Given the wide range of synapse implementations,
/// the base doesnt implement much specifically
pub trait SynapseModelDefinition: Clone + core::fmt::Debug + Sized {

    /// This synapse can be "trained" over time, meaning it has value saving the actual per synapse
    /// values to retrain the training. Setting this to false will result in this synapse model
    /// only every being saved as a generator since theres no point spending the space saving the
    /// whole thing!
    const IS_TRAINABLE: bool;

    /// The Quant Kind enum for this synapse model
    type QuantKind: core::fmt::Debug;

    /// The Quant of this model represented as the Quant Kind Enum wrapper
    const QUANT_KIND: Self::QuantKind;
}


/// For any data that is stored in the connectome and or genome that is used for dynamics processing
pub trait SynapseModelParameters<SM: SynapseModelDefinition>:
Clone + Debug + PartialEq + Serialize + DeserializeOwned + Sync + Send + Sized
{
    /// Only true for the '()' implementation, which may hint a burst engine to not store the data
    /// in the connectome
    const CAN_SKIP: bool = false;
}

/// Implemented Unit type so models can skip over fields not needed
impl<SM: SynapseModelDefinition> SynapseModelParameters<SM> for () {
    const CAN_SKIP: bool = true; // Only true case
}


/// Names one synapse model as a whole, across its quantization levels
pub trait SynapseModelTag {}




/// This marker trait is used to implement per synapse model dynamics per burst engine
/// backend. It is to be extended with a synapse subtype trait due to the radical difference
/// in synapse models
pub trait SynapseBurstEngineDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModelDefinition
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