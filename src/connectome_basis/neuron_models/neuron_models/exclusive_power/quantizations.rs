use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use quant_float_16::NMExclusivePowerQuantFloat16;
use quant_float_32::NMExclusivePowerQuantFloat32;
use quant_float_64::NMExclusivePowerQuantFloat64;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_float_16 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::neurogenesis::ExclusivePowerScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalScratch, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal, NMExclusivePowerDataNeuronScratch, NMExclusivePowerDataNeuronVariance, NMExclusivePowerTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusivePowerQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
    use half::f16;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusivePowerQuantFloat16;

    impl NMExclusivePowerTrait for NMExclusivePowerQuantFloat16 {}

    impl NeuronModel for NMExclusivePowerQuantFloat16 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusivePowerScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusivePowerDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusivePowerDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusivePowerDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusivePowerDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusivePowerDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusivePowerDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusivePowerDataNeuronVariance<Self>;

        type QuantKind = NMExclusivePowerQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusivePowerQuantKind::Float16(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusivePowerQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusivePowerQuantEnum<P> {
            NMExclusivePowerQuantEnum::Float16(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusivePowerQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusivePowerQuantKind>> {
            match quant_enum {
                NMExclusivePowerQuantEnum::Float16(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusivePowerQuantFloat16 {
        type MembranePotentialQuant = f16;
    }
}

pub mod quant_bfloat_16 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::neurogenesis::ExclusivePowerScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalScratch, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal, NMExclusivePowerDataNeuronScratch, NMExclusivePowerDataNeuronVariance, NMExclusivePowerTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusivePowerQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
    use half::bf16;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusivePowerQuantBFloat16;

    impl NMExclusivePowerTrait for NMExclusivePowerQuantBFloat16 {}

    impl NeuronModel for NMExclusivePowerQuantBFloat16 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusivePowerScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusivePowerDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusivePowerDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusivePowerDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusivePowerDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusivePowerDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusivePowerDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusivePowerDataNeuronVariance<Self>;

        type QuantKind = NMExclusivePowerQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusivePowerQuantKind::BFloat16(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusivePowerQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusivePowerQuantEnum<P> {
            NMExclusivePowerQuantEnum::BFloat16(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusivePowerQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusivePowerQuantKind>> {
            match quant_enum {
                NMExclusivePowerQuantEnum::BFloat16(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusivePowerQuantBFloat16 {
        type MembranePotentialQuant = bf16;
    }
}

pub mod quant_float_32 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::neurogenesis::ExclusivePowerScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalScratch, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal, NMExclusivePowerDataNeuronScratch, NMExclusivePowerDataNeuronVariance, NMExclusivePowerTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusivePowerQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusivePowerQuantFloat32;

    impl NMExclusivePowerTrait for NMExclusivePowerQuantFloat32 {}

    impl NeuronModel for NMExclusivePowerQuantFloat32 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusivePowerScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusivePowerDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusivePowerDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusivePowerDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusivePowerDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusivePowerDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusivePowerDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusivePowerDataNeuronVariance<Self>;

        type QuantKind = NMExclusivePowerQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusivePowerQuantKind::Float32(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusivePowerQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusivePowerQuantEnum<P> {
            NMExclusivePowerQuantEnum::Float32(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusivePowerQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusivePowerQuantKind>> {
            match quant_enum {
                NMExclusivePowerQuantEnum::Float32(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusivePowerQuantFloat32 {
        type MembranePotentialQuant = f32;
    }
}

pub mod quant_float_64 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::neurogenesis::ExclusivePowerScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalScratch, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal, NMExclusivePowerDataNeuronScratch, NMExclusivePowerDataNeuronVariance, NMExclusivePowerTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusivePowerQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusivePowerQuantFloat64;

    impl NMExclusivePowerTrait for NMExclusivePowerQuantFloat64 {}

    impl NeuronModel for NMExclusivePowerQuantFloat64 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusivePowerScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusivePowerDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusivePowerDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusivePowerDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusivePowerDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusivePowerDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusivePowerDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusivePowerDataNeuronVariance<Self>;

        type QuantKind = NMExclusivePowerQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusivePowerQuantKind::Float64(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusivePowerQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusivePowerQuantEnum<P> {
            NMExclusivePowerQuantEnum::Float64(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusivePowerQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusivePowerQuantKind>> {
            match quant_enum {
                NMExclusivePowerQuantEnum::Float64(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusivePowerQuantFloat64 {
        type MembranePotentialQuant = f64;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Exclusive Power Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMExclusivePowerQuantFloat16>: ::serde::Serialize, P::Of<NMExclusivePowerQuantBFloat16>: ::serde::Serialize, P::Of<NMExclusivePowerQuantFloat32>: ::serde::Serialize, P::Of<NMExclusivePowerQuantFloat64>: ::serde::Serialize",
    deserialize = "P::Of<NMExclusivePowerQuantFloat16>: ::serde::Deserialize<'de>, P::Of<NMExclusivePowerQuantBFloat16>: ::serde::Deserialize<'de>, P::Of<NMExclusivePowerQuantFloat32>: ::serde::Deserialize<'de>, P::Of<NMExclusivePowerQuantFloat64>: ::serde::Deserialize<'de>"
))]
pub enum NMExclusivePowerQuantEnum<P: NMPayloadTag> {
    Float16(P::Of<NMExclusivePowerQuantFloat16>),
    BFloat16(P::Of<NMExclusivePowerQuantBFloat16>),
    Float32(P::Of<NMExclusivePowerQuantFloat32>),
    Float64(P::Of<NMExclusivePowerQuantFloat64>),
}

impl<P: NMPayloadTag> NMExclusivePowerQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMExclusivePowerQuantKind {
        match self {
            Self::Float16(_) => NMExclusivePowerQuantKind::Float16(NMExclusivePowerQuantFloat16),
            Self::BFloat16(_) => NMExclusivePowerQuantKind::BFloat16(NMExclusivePowerQuantBFloat16),
            Self::Float32(_) => NMExclusivePowerQuantKind::Float32(NMExclusivePowerQuantFloat32),
            Self::Float64(_) => NMExclusivePowerQuantKind::Float64(NMExclusivePowerQuantFloat64),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> crate::connectome_basis::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Float16(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusivePowerQuantFloat16>(v),
            Self::BFloat16(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusivePowerQuantBFloat16>(v),
            Self::Float32(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusivePowerQuantFloat32>(v),
            Self::Float64(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusivePowerQuantFloat64>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMExclusivePowerQuantEnum<P>
where
    P::Of<NMExclusivePowerQuantFloat16>: Clone,
    P::Of<NMExclusivePowerQuantBFloat16>: Clone,
    P::Of<NMExclusivePowerQuantFloat32>: Clone,
    P::Of<NMExclusivePowerQuantFloat64>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Float16(v) => Self::Float16(v.clone()),
            Self::BFloat16(v) => Self::BFloat16(v.clone()),
            Self::Float32(v) => Self::Float32(v.clone()),
            Self::Float64(v) => Self::Float64(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMExclusivePowerQuantEnum<P>
where
    P::Of<NMExclusivePowerQuantFloat16>: core::fmt::Debug,
    P::Of<NMExclusivePowerQuantBFloat16>: core::fmt::Debug,
    P::Of<NMExclusivePowerQuantFloat32>: core::fmt::Debug,
    P::Of<NMExclusivePowerQuantFloat64>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Float16(v) => f.debug_tuple("Float16").field(v).finish(),
            Self::BFloat16(v) => f.debug_tuple("BFloat16").field(v).finish(),
            Self::Float32(v) => f.debug_tuple("Float32").field(v).finish(),
            Self::Float64(v) => f.debug_tuple("Float64").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMExclusivePowerQuantEnum::Float16(g) => Self::Float16(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusivePowerQuantEnum::BFloat16(g) => Self::BFloat16(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusivePowerQuantEnum::Float32(g) => Self::Float32(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusivePowerQuantEnum::Float64(g) => Self::Float64(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMExclusivePowerQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMExclusivePowerQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMExclusivePowerQuantEnum::Float16(s) => Self::Float16(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusivePowerQuantEnum::BFloat16(s) => Self::BFloat16(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusivePowerQuantEnum::Float32(s) => Self::Float32(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusivePowerQuantEnum::Float64(s) => Self::Float64(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Exclusive Power Neuron Model
pub enum NMExclusivePowerQuantKind {
    Float16(NMExclusivePowerQuantFloat16),
    BFloat16(NMExclusivePowerQuantBFloat16),
    Float32(NMExclusivePowerQuantFloat32),
    Float64(NMExclusivePowerQuantFloat64),
}

impl From<NMExclusivePowerQuantKind> for NMKind {
    fn from(value: NMExclusivePowerQuantKind) -> Self {
        NMKind::ExclusivePower(value)
    }
}

impl TryFrom<NMKind> for NMExclusivePowerQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::ExclusivePower(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMExclusivePowerQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMExclusivePowerQuantEnum<P>) -> Self {
        NMEnum::ExclusivePower(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMExclusivePowerQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::ExclusivePower(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
