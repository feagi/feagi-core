use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMV2VDataTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{
    SMVoxelToVoxelSynaptogenesisGeneratorParametersTag, SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisPropertiesTag,
};
use voxel_plastic::SMV2VPlasticPropertiesError;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
#[cfg(feature = "alloc")]
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use voxel_multiplier::{SMV2VMultiplierQuantDefinition, SMV2VMultiplierQuantEnum};
use voxel_plastic::{SMV2VPlasticQuantDefinition, SMV2VPlasticQuantEnum};

pub mod voxel_multiplier;
pub mod voxel_plastic;

/// Describes the synapse voxel model, with a nested enum then describing the quantization
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum SMV2VDefinition {
    Multiplier(SMV2VMultiplierQuantDefinition),
    Plastic(SMV2VPlasticQuantDefinition),
}

/// Data of payload tag `P` for any synapse voxel model, with a nested enum specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "SMV2VMultiplierQuantEnum<P>: ::serde::Serialize, SMV2VPlasticQuantEnum<P>: ::serde::Serialize",
    deserialize = "SMV2VMultiplierQuantEnum<P>: ::serde::Deserialize<'de>, SMV2VPlasticQuantEnum<P>: ::serde::Deserialize<'de>"
))]
// NOTE: files store which of these it is by position, so new ones go last
pub enum SMV2VData<P: SMV2VDataTag> {
    Multiplier(SMV2VMultiplierQuantEnum<P>),
    Plastic(SMV2VPlasticQuantEnum<P>),
}

impl<P: SMV2VDataTag> Clone for SMV2VData<P>
where
    SMV2VMultiplierQuantEnum<P>: Clone,
    SMV2VPlasticQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Multiplier(v) => Self::Multiplier(v.clone()),
            Self::Plastic(v) => Self::Plastic(v.clone()),
        }
    }
}

impl<P: SMV2VDataTag> core::fmt::Debug for SMV2VData<P>
where
    SMV2VMultiplierQuantEnum<P>: core::fmt::Debug,
    SMV2VPlasticQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Multiplier(v) => f.debug_tuple("Multiplier").field(v).finish(),
            Self::Plastic(v) => f.debug_tuple("Plastic").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    /// Converts to a generator. Any stored per synapse data is dropped
    pub fn into_generator(self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.into_generator()),
            Self::Plastic(v) => SMV2VData::Plastic(v.into_generator()),
        }
    }

    /// Copies this as a generator. Any stored per synapse data is left out
    pub fn copy_as_generator(&self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.copy_as_generator()),
            Self::Plastic(v) => SMV2VData::Plastic(v.copy_as_generator()),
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
            SMV2VData::Plastic(v) => Self::Plastic(v.into()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the parameters of the generator, leaving its connectivity rule mapper behind
    pub fn copy_parameters(&self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.copy_parameters()),
            Self::Plastic(v) => SMV2VData::Plastic(v.copy_parameters()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the properties of the generator, which is all a genome says about it. The part that
    /// belongs to a brain and what is worked out from the properties are left behind
    pub fn copy_properties(&self) -> SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.copy_properties()),
            Self::Plastic(v) => SMV2VData::Plastic(v.copy_properties()),
        }
    }
}

impl SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
    /// Builds the generator from these properties and the rule's mapper; brain data starts at default, derived data is recomputed.
    /// Refuses properties that cannot be used.
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>, SMV2VPlasticPropertiesError> {
        match self {
            Self::Multiplier(v) => Ok(SMV2VData::Multiplier(v.into_generator_with_mapper(mapper)?)),
            Self::Plastic(v) => Ok(SMV2VData::Plastic(v.into_generator_with_mapper(mapper)?)),
        }
    }
}

impl SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
    /// Builds the generator from these parameters and the mapper of its connectivity rule
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Multiplier(v) => SMV2VData::Multiplier(v.into_generator_with_mapper(mapper)),
            Self::Plastic(v) => SMV2VData::Plastic(v.into_generator_with_mapper(mapper)),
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