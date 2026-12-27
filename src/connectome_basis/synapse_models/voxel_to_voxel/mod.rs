pub mod synaptogenesis;
pub mod connectivity_rules;
pub mod payload_tag;
pub mod implementations;
pub mod delay;

use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMV2VDataTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{
    VoxelToVoxelSynapseInternalGeneration, VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration,
};
use serde::de::DeserializeOwned;
use synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use implementations::SMV2VData;


/// Synapse Model Definition type for all synapse models that map voxel cortical areas to
/// voxel cortical areas
pub trait SynapseV2VModelDefinition: Clone + core::fmt::Debug + Sized + Copy + PartialEq
+ Send + Sync + ::serde::Serialize + DeserializeOwned + 'static {

    /// This synapse can be "trained" over time, meaning it has value saving the actual per synapse
    /// values to retrain the training. Setting this to false will result in this synapse model
    /// only every being saved as a generator since theres no point spending the space saving the
    /// whole thing!
    const IS_TRAINABLE: bool;
    
    //region Data
    /// The axon bundle level data that should be exposed to genome developers. Not mutable during
    /// axon bundle  processing
    type AxonBundleDataProperties: SynapseV2VModelParameter<Self>;
    /// The axon bundle level data that is for mutable internal processing, will not be
    /// exposed to genome developers but is saved in the connectome
    type AxonBundleDataInternal: SynapseV2VModelParameter<Self>;
    /// The axon bundle level data that is used for runtime processing, is not exposed to
    /// genome developers nor is it saved (starts clean with every init)
    type AxonBundleDataScratch: SynapseV2VModelParameter<Self>;
    /// Not directly used as an axon bundle level property, but is used to configure `SynapseDataScratch`
    type AxonBundleDataVariance: SynapseV2VModelParameter<Self>;

    // NOTE: unlike cortical areas, Neuron models are generally unique their uses, so we dont need
    // to abstract over an external type

    /// The per synapse level data that should be saved to the connectome
    type SynapseDataInternal: SynapseV2VModelParameter<Self>;
    /// The per synapse level data that should not be saved to the connectome
    /// (starts clean with every init)
    type SynapseDataScratch: SynapseV2VModelParameter<Self>;
    /// data that is set per synapse but is calculated by `AxonBundleDataVariance`
    type SynapseDataVariance: SynapseV2VModelParameter<Self>;

    //endregion
    
    //region Generators
    
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse internal data
    type SynapseInternalGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseInternalGeneration<FIQ, Self>;
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse scratch data
    type SynapseScratchGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseScratchGeneration<FIQ, Self>;
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse variance
    type SynapseVarianceGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseVarianceGeneration<FIQ, Self>;
    
    //endregion

    
    /// The type of the enum that holds the different quants of the definitions of this model
    type DefinitionQuantEnum: core::fmt::Debug + Clone + Copy + PartialEq + Send + Sync
    + ::serde::Serialize + DeserializeOwned;
    
    /// Self as a definition quant enum
    const AS_DEFINITION_QUANT_ENUM: Self::DefinitionQuantEnum;
    
    /// The type of the enum that holds the different quants of a given data type corresponding
    /// to this model
    type DataQuantEnum<P: SMV2VDataTag>: Into<SMV2VData<P>>;// + TryFrom<SMV2VEnum<P>>;
    

    /// Wraps data of this synapse model and quantization into the model's quant enum
    fn wrap_data<P: SMV2VDataTag>(data: P::Of<Self>) -> Self::DataQuantEnum<P>;

    ///// Unwraps data of this synapse model and quantization from the model's quant enum, failing if
    ///// the enum holds a different quantization
    //fn try_unwrap_data<P: SMV2VPayloadTag>(quant_enum: Self::QuantEnum<P>) -> Result<P::Of<Self>, SynapseModelEnumConversionError<Self::QuantKind>>;

    /// Spawn default synaptogenesis for this voxel to voxel synapse model
    fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(
        connectivity_generator: ConnectivityRuleMapperEnum<FIQ>,
    ) -> VoxelToVoxelSynaptogenesisGenerator<FIQ, Self>; // TODO move to enum?
}

/// For any data that is stored in the connectome and or genome that is used by a Synapse Model of
/// some sort
pub trait SynapseV2VModelParameter<SMD: SynapseV2VModelDefinition>: Clone + core::fmt::Debug + Sized + PartialEq
+ Send + Sync + ::serde::Serialize + DeserializeOwned + 'static
{
    /// Only true for the '()' implementation, which may hint a burst engine to skip allocating for
    /// this in the connectome and allow other optimizations.
    const CAN_SKIP: bool = false;
}

impl<SMD: SynapseV2VModelDefinition> SynapseV2VModelParameter<SMD> for () {
    /// This is the only exception
    const CAN_SKIP: bool = true;
}

//region Wrapped Indexes and Counts

use crate::basis::create_wrapped_quantized_unsigned_integer;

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


//endregion

