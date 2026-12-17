use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::Serialize;
use crate::quantization_levels::FeagiIndexQuantization;

pub mod implementations;
pub mod voxel_to_voxel;
//pub mod synapse_basis;


/*
/// The base definition that makes up a synapse model. Given the wide range of synapse implementations,
/// the base doesnt implement much specifically
pub trait SynapseModelDefinition: Clone + core::fmt::Debug + Sized + Copy + PartialEq
+ Send + Sync + ::serde::Serialize + DeserializeOwned + 'static
{

    
    /// The Quant Definition enum for this synapse model
    type EnumQuantDefinition: core::fmt::Debug;

    /// The Quant of this model represented as the Quant Kind Enum wrapper
    const AS_ENUM_QUANT_DEFINITION: Self::EnumQuantDefinition;
}


/// For any data that is stored in the connectome and or genome that is used by a Synapse Model of
/// some sort
pub trait SynapseModelParameter<SM: SynapseModelDefinition>: Clone + core::fmt::Debug + Sized + PartialEq
+ Send + Sync + ::serde::Serialize + DeserializeOwned + 'static
{
    /// Only true for the '()' implementation, which may hint a burst engine to skip allocating for
    /// this in the connectome and allow other optimizations.
    const CAN_SKIP: bool = false;
}

 */

