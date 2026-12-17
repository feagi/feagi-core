use crate::synapse_models::implementations::{SMEnum, SMKind, SynapseModelEnumConversionError};
use crate::synapse_models::implementations::voxel_to_voxel::SMVoxelToVoxelEnum;
use crate::synapse_models::payload_tag::SMPayloadTag;
use crate::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelPayloadTag;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageTag};
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::quantization_levels::FeagiIndexQuantization;
use quant_float_32::SMVoxelMultiplierQuantFloat32;

pub mod quant_float_32 {
    use super::{SMVoxelMultiplierQuantEnum, SMVoxelMultiplierQuantKind};
    use crate::quantization_levels::FeagiIndexQuantization;
    use crate::synapse_models::implementations::voxel_to_voxel::voxel_multiplier::wrapped::V2VMultiplier;
    use crate::synapse_models::implementations::voxel_to_voxel::voxel_multiplier::{SMVoxelMultiplierDataAxonBundleProperties, SMVoxelMultiplierTrait};
    use crate::synapse_models::implementations::SynapseModelEnumConversionError;
    use crate::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelPayloadTag;
    use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
    use crate::synapse_models::voxel_to_voxel::connectivity_rule_generator::VoxelToVoxelConnectivityRuleGeneratorEnum;
    use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
    use crate::synapse_models::SynapseModelDefinition;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct SMVoxelMultiplierQuantFloat32;

    impl SMVoxelMultiplierTrait for SMVoxelMultiplierQuantFloat32 {
        type Multiplier = f32;
    }

    impl SynapseModelDefinition for SMVoxelMultiplierQuantFloat32 {
        const IS_TRAINABLE: bool = false;
        type QuantKind = SMVoxelMultiplierQuantKind;
        const QUANT_KIND: Self::QuantKind = SMVoxelMultiplierQuantKind::Float32(Self);
    }

    impl VoxelToVoxelSynapseModelDefinition for SMVoxelMultiplierQuantFloat32 {
        type AxonBundleDataProperties = SMVoxelMultiplierDataAxonBundleProperties<Self>;
        type AxonBundleDataInternal = ();
        type AxonBundleDataScratch = ();
        type AxonBundleDataVariance = ();
        type SynapseDataInternal = ();
        type SynapseDataScratch = ();
        type SynapseDataVariance = ();
        type SynapseInternalGeneration<FIQ: FeagiIndexQuantization> = ();
        type SynapseScratchGeneration<FIQ: FeagiIndexQuantization> = ();
        type SynapseVarianceGeneration<FIQ: FeagiIndexQuantization> = ();
        type QuantEnum<P: SMVoxelToVoxelPayloadTag> = SMVoxelMultiplierQuantEnum<P>;

        fn wrap<P: SMVoxelToVoxelPayloadTag>(data: P::Of<Self>) -> SMVoxelMultiplierQuantEnum<P> {
            SMVoxelMultiplierQuantEnum::Float32(data)
        }

        fn try_unwrap<P: SMVoxelToVoxelPayloadTag>(quant_enum: SMVoxelMultiplierQuantEnum<P>) -> Result<P::Of<Self>, SynapseModelEnumConversionError<SMVoxelMultiplierQuantKind>> {
            match quant_enum {
                SMVoxelMultiplierQuantEnum::Float32(v) => Ok(v),
            }
        }

        fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(
            connectivity_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>)
            -> VoxelToVoxelSynaptogenesisGenerator<FIQ, Self> {
            VoxelToVoxelSynaptogenesisGenerator::new(
                connectivity_generator,
                SMVoxelMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::QUANT_ONE },
                (), (), ()
            )
        }
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Voxel Multiplier Synapse Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<SMVoxelMultiplierQuantFloat32>: ::serde::Serialize",
    deserialize = "P::Of<SMVoxelMultiplierQuantFloat32>: ::serde::Deserialize<'de>"
))]
pub enum SMVoxelMultiplierQuantEnum<P: SMVoxelToVoxelPayloadTag> {
    Float32(P::Of<SMVoxelMultiplierQuantFloat32>),
}

impl<P: SMVoxelToVoxelPayloadTag> SMVoxelMultiplierQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> SMVoxelMultiplierQuantKind {
        match self {
            Self::Float32(_) => SMVoxelMultiplierQuantKind::Float32(SMVoxelMultiplierQuantFloat32),
        }
    }
}

impl<P: SMVoxelToVoxelPayloadTag> Clone for SMVoxelMultiplierQuantEnum<P>
where
    P::Of<SMVoxelMultiplierQuantFloat32>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Float32(v) => Self::Float32(v.clone()),
        }
    }
}

impl<P: SMVoxelToVoxelPayloadTag> core::fmt::Debug for SMVoxelMultiplierQuantEnum<P>
where
    P::Of<SMVoxelMultiplierQuantFloat32>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Float32(v) => f.debug_tuple("Float32").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>> for SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            SMVoxelMultiplierQuantEnum::Float32(g) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>> for SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMVoxelMultiplierQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>) -> Self {
        match value {
            SMVoxelMultiplierQuantEnum::Float32(s) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Voxel Multiplier Synapse Model
pub enum SMVoxelMultiplierQuantKind {
    Float32(SMVoxelMultiplierQuantFloat32),
}

impl From<SMVoxelMultiplierQuantKind> for SMKind {
    fn from(value: SMVoxelMultiplierQuantKind) -> Self {
        SMKind::VoxelMultiplier(value)
    }
}

impl TryFrom<SMKind> for SMVoxelMultiplierQuantKind {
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

impl<P: SMPayloadTag> From<SMVoxelMultiplierQuantEnum<P>> for SMEnum<P> {
    fn from(value: SMVoxelMultiplierQuantEnum<P>) -> Self {
        SMEnum::VoxelMultiplier(value)
    }
}

impl<P: SMPayloadTag> TryFrom<SMEnum<P>> for SMVoxelMultiplierQuantEnum<P> {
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

impl<P: SMVoxelToVoxelPayloadTag> From<SMVoxelMultiplierQuantEnum<P>> for SMVoxelToVoxelEnum<P> {
    fn from(value: SMVoxelMultiplierQuantEnum<P>) -> Self {
        SMVoxelToVoxelEnum::VoxelMultiplier(value)
    }
}

impl<P: SMVoxelToVoxelPayloadTag> TryFrom<SMVoxelToVoxelEnum<P>> for SMVoxelMultiplierQuantEnum<P> {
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

//endregion
