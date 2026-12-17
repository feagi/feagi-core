use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::payload_tag::SMV2VPayloadTag;
use crate::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use voxel_multiplier::{SMV2VMultiplierQuantDefinition, SMV2VMultiplierQuantEnum};

pub mod voxel_multiplier;

/// Describes the synapse voxel model, with a nested enum then describing the quantization
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum SMV2VDefinition {
    Multiplier(SMV2VMultiplierQuantDefinition)
}

/// Data of payload tag `P` for any synapse voxel model, with a nested enum specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "SMV2VMultiplierQuantEnum<P>: ::serde::Serialize",
    deserialize = "SMV2VMultiplierQuantEnum<P>: ::serde::Deserialize<'de>"
))]
pub enum SMV2VEnum<P: SMV2VPayloadTag> {
    Multiplier(SMV2VMultiplierQuantEnum<P>)
}

/// This marker trait is used to implement per synapse model dynamics per burst engine
/// backend. It is to be extended with a synapse subtype trait due to the radical difference
/// in synapse models
pub trait SynapseV2VBurstEngineDynamics<FIQ, SMD>
where
    FIQ: FeagiIndexQuantization,
    SMD: SynapseV2VModelDefinition
{}