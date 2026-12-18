use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::payload_tag::SMV2VDataTag;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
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
pub enum SMV2VData<P: SMV2VDataTag> {
    Multiplier(SMV2VMultiplierQuantEnum<P>)
}

impl<P: SMV2VDataTag> Clone for SMV2VData<P>
where
    SMV2VMultiplierQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Multiplier(v) => Self::Multiplier(v.clone()),
        }
    }
}

impl<P: SMV2VDataTag> core::fmt::Debug for SMV2VData<P>
where
    SMV2VMultiplierQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Multiplier(v) => f.debug_tuple("Multiplier").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    /// Converts to a generator. Any stored per synapse data is dropped
    pub fn into_generator(self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.into_generator()),
        }
    }

    /// Copies this as a generator. Any stored per synapse data is left out
    pub fn copy_as_generator(&self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.copy_as_generator()),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>>
    for SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>
{
    fn from(value: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            SMV2VData::Multiplier(v) => Self::Multiplier(v.into()),
        }
    }
}

/// This marker trait is used to implement per synapse model dynamics per burst engine
/// backend. It is to be extended with a synapse subtype trait due to the radical difference
/// in synapse models
pub trait SynapseV2VBurstEngineDynamics<FIQ, SMD>
where
    FIQ: FeagiIndexQuantization,
    SMD: SynapseV2VModelDefinition
{}