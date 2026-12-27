//! The `VoxelMultiplier` synapse model: a voxel to voxel model whose axon bundles scale what
//! passes through them by a single multiplier

pub mod float_32;

use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{
    SMV2VDataTag, SMVoxelToVoxelSynaptogenesisGeneratorParametersTag, SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisPropertiesTag,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticPropertiesError;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGeneratorParameters;
#[cfg(feature = "alloc")]
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageTag};
#[cfg(feature = "alloc")]
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{SynapseV2VModelDefinition, SynapseV2VModelParameter};
use crate::basis::create_wrapped_quantized_decimal;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;

/// THe Multiplier V2V synapse simply multiplies a scalar to passing signal
pub trait SMV2VMultiplierDefinition: SynapseV2VModelDefinition<
    AxonBundleDataProperties=SMV2VMultiplierDataAxonBundleProperties<Self>,
    AxonBundleDataInternal=(),
    AxonBundleDataScratch=(),
    SynapseDataInternal=(),
    SynapseDataScratch=(),
    DefinitionQuantEnum=SMV2VMultiplierQuantDefinition,
>
{
    #[doc = " For scaling what passes through the axon bundle"]
    type Multiplier: crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
}

//region Enums

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Voxel Multiplier Synapse Model
pub enum SMV2VMultiplierQuantDefinition {
    Float32(SMV2VMultiplierFloat32Definition),
}

//region Data Enum

/// Data of payload tag `P` for a given quantization of the Voxel Multiplier Synapse Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<SMV2VMultiplierFloat32Definition>: ::serde::Serialize",
    deserialize = "P::Of<SMV2VMultiplierFloat32Definition>: ::serde::Deserialize<'de>"
))]
pub enum SMV2VMultiplierQuantEnum<P: SMV2VDataTag> {
    Float32(P::Of<SMV2VMultiplierFloat32Definition>),
}

impl<P: SMV2VDataTag> SMV2VMultiplierQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> SMV2VMultiplierQuantDefinition {
        match self {
            Self::Float32(_) => SMV2VMultiplierQuantDefinition::Float32(SMV2VMultiplierFloat32Definition),
        }
    }
}

impl<P: SMV2VDataTag> Clone for SMV2VMultiplierQuantEnum<P>
where
    P::Of<SMV2VMultiplierFloat32Definition>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Float32(v) => Self::Float32(v.clone()),
        }
    }
}

impl<P: SMV2VDataTag> core::fmt::Debug for SMV2VMultiplierQuantEnum<P>
where
    P::Of<SMV2VMultiplierFloat32Definition>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Float32(v) => f.debug_tuple("Float32").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>> for SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            SMV2VMultiplierQuantEnum::Float32(g) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>> for SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>) -> Self {
        match value {
            SMV2VMultiplierQuantEnum::Float32(s) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    /// Converts to a generator. Any stored per synapse data is dropped
    pub fn into_generator(self) -> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(v) => SMV2VMultiplierQuantEnum::Float32(v.into_generator()),
        }
    }

    /// Copies this as a generator. Any stored per synapse data is left out
    pub fn copy_as_generator(&self) -> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(v) => SMV2VMultiplierQuantEnum::Float32(v.copy_as_generator()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the parameters of the generator, leaving its connectivity rule mapper behind
    pub fn copy_parameters(&self) -> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
        match self {
            Self::Float32(generator) => SMV2VMultiplierQuantEnum::Float32(generator.copy_parameters()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the properties of the generator, which is all a genome says about it
    pub fn copy_properties(&self) -> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
        match self {
            Self::Float32(generator) => SMV2VMultiplierQuantEnum::Float32(generator.copy_properties()),
        }
    }
}

impl SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
    /// Builds the generator from these properties and the mapper of its connectivity rule. Nothing but
    /// the properties is held for this model, so no properties are refused
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> Result<SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>, SMV2VPlasticPropertiesError> {
        match self {
            Self::Float32(properties) => Ok(SMV2VMultiplierQuantEnum::Float32(VoxelToVoxelSynaptogenesisGenerator::new(
                mapper,
                VoxelToVoxelSynaptogenesisGeneratorParameters {
                    axon_bundle_properties: properties,
                    axon_bundle_internal: (),
                    axon_bundle_scratch: (),
                    axon_bundle_variance: (),
                },
            ))),
        }
    }
}

impl SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
    /// Builds the generator from these parameters and the mapper of its connectivity rule
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> SMV2VMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(parameters) => SMV2VMultiplierQuantEnum::Float32(VoxelToVoxelSynaptogenesisGenerator::new(mapper, parameters)),
        }
    }
}

impl<P: SMV2VDataTag> From<SMV2VMultiplierQuantEnum<P>> for SMV2VData<P> {
    fn from(value: SMV2VMultiplierQuantEnum<P>) -> Self {
        SMV2VData::Multiplier(value)
    }
}

/*
impl From<SMV2VMultiplierQuantDefinition> for SMKind {
    fn from(value: SMV2VMultiplierQuantDefinition) -> Self {
        SMKind::VoxelMultiplier(value)
    }
}

impl TryFrom<SMKind> for SMV2VMultiplierQuantDefinition {
    type Error = SynapseModelEnumConversionError<SMKind>;

    // Only one synapse model exists so far, so this cannot fail yet
    #[allow(unreachable_patterns)]
    fn try_from(value: SMKind) -> Result<Self, Self::Error> {
        match value {
            SMKind::VoxelMultiplier(v) => Ok(v),
            _ => Err(SynapseModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: SMPayloadTag> From<SMV2VMultiplierQuantEnum<P>> for SMEnum<P> {
    fn from(value: SMV2VMultiplierQuantEnum<P>) -> Self {
        SMEnum::VoxelMultiplier(value)
    }
}

impl<P: SMPayloadTag> TryFrom<SMEnum<P>> for SMV2VMultiplierQuantEnum<P> {
    type Error = SynapseModelEnumConversionError<SMKind>;

    // Only one synapse model exists so far, so this cannot fail yet
    #[allow(unreachable_patterns)]
    fn try_from(value: SMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            SMEnum::VoxelMultiplier(v) => Ok(v),
            _ => Err(SynapseModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: SMV2VPayloadTag> From<SMV2VMultiplierQuantEnum<P>> for SMVoxelToVoxelEnum<P> {
    fn from(value: SMV2VMultiplierQuantEnum<P>) -> Self {
        SMVoxelToVoxelEnum::VoxelMultiplier(value)
    }
}

impl<P: SMV2VPayloadTag> TryFrom<SMVoxelToVoxelEnum<P>> for SMV2VMultiplierQuantEnum<P> {
    type Error = SynapseModelEnumConversionError<SMKind>;

    // Only one voxel to voxel synapse model exists so far, so this cannot fail yet
    #[allow(unreachable_patterns)]
    fn try_from(value: SMVoxelToVoxelEnum<P>) -> Result<Self, Self::Error> {
        match value {
            SMVoxelToVoxelEnum::VoxelMultiplier(v) => Ok(v),
            _ => Err(SynapseModelEnumConversionError::IncompatibleModel),
        }
    }
}

 */

//endregion


//endregion

//region Data

//region Axon Bundle Properties

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VMultiplierDataAxonBundleProperties<SM: SMV2VMultiplierDefinition> {
    #[doc = " What everything passing through the axon bundle is multiplied by"]
    pub multiplier: V2VMultiplier<SM::Multiplier>,
}

impl<SMD: SMV2VMultiplierDefinition> SynapseV2VModelParameter<SMD> for SMV2VMultiplierDataAxonBundleProperties<SMD> {}

impl<SM: SMV2VMultiplierDefinition> SMV2VMultiplierDataAxonBundleProperties<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMV2VMultiplierDefinition>(
        &self,
    ) -> Result<SMV2VMultiplierDataAxonBundleProperties<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(SMV2VMultiplierDataAxonBundleProperties {
            multiplier: QuantizedDecimalTrait::try_to_quantization(self.multiplier)?,
        })
    }
}

//endregion


create_wrapped_quantized_decimal!(
        /// For scaling what passes through a synapse
        pub V2VMultiplier
    );

//endregion



