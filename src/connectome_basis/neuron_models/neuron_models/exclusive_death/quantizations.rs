use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
use quant_float_16::NMExclusiveDeathQuantFloat16;
use quant_float_32::NMExclusiveDeathQuantFloat32;
use quant_float_64::NMExclusiveDeathQuantFloat64;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_float_16 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::neurogenesis::ExclusiveDeathScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::{NMExclusiveDeathDataCorticalInternal, NMExclusiveDeathDataCorticalProperties, NMExclusiveDeathDataCorticalScratch, NMExclusiveDeathDataCorticalVariance, NMExclusiveDeathDataNeuronInternal, NMExclusiveDeathDataNeuronScratch, NMExclusiveDeathDataNeuronVariance, NMExclusiveDeathTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusiveDeathQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
    use half::f16;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusiveDeathQuantFloat16;

    impl NMExclusiveDeathTrait for NMExclusiveDeathQuantFloat16 {}

    impl NeuronModel for NMExclusiveDeathQuantFloat16 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusiveDeathScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusiveDeathDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusiveDeathDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusiveDeathDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusiveDeathDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusiveDeathDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusiveDeathDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusiveDeathDataNeuronVariance<Self>;

        type QuantKind = NMExclusiveDeathQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusiveDeathQuantKind::Float16(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusiveDeathQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusiveDeathQuantEnum<P> {
            NMExclusiveDeathQuantEnum::Float16(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusiveDeathQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusiveDeathQuantKind>> {
            match quant_enum {
                NMExclusiveDeathQuantEnum::Float16(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusiveDeathQuantFloat16 {
        type MembranePotentialQuant = f16;
    }
}

pub mod quant_bfloat_16 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::neurogenesis::ExclusiveDeathScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::{NMExclusiveDeathDataCorticalInternal, NMExclusiveDeathDataCorticalProperties, NMExclusiveDeathDataCorticalScratch, NMExclusiveDeathDataCorticalVariance, NMExclusiveDeathDataNeuronInternal, NMExclusiveDeathDataNeuronScratch, NMExclusiveDeathDataNeuronVariance, NMExclusiveDeathTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusiveDeathQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
    use half::bf16;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusiveDeathQuantBFloat16;

    impl NMExclusiveDeathTrait for NMExclusiveDeathQuantBFloat16 {}

    impl NeuronModel for NMExclusiveDeathQuantBFloat16 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusiveDeathScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusiveDeathDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusiveDeathDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusiveDeathDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusiveDeathDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusiveDeathDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusiveDeathDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusiveDeathDataNeuronVariance<Self>;

        type QuantKind = NMExclusiveDeathQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusiveDeathQuantKind::BFloat16(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusiveDeathQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusiveDeathQuantEnum<P> {
            NMExclusiveDeathQuantEnum::BFloat16(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusiveDeathQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusiveDeathQuantKind>> {
            match quant_enum {
                NMExclusiveDeathQuantEnum::BFloat16(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusiveDeathQuantBFloat16 {
        type MembranePotentialQuant = bf16;
    }
}

pub mod quant_float_32 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::neurogenesis::ExclusiveDeathScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::{NMExclusiveDeathDataCorticalInternal, NMExclusiveDeathDataCorticalProperties, NMExclusiveDeathDataCorticalScratch, NMExclusiveDeathDataCorticalVariance, NMExclusiveDeathDataNeuronInternal, NMExclusiveDeathDataNeuronScratch, NMExclusiveDeathDataNeuronVariance, NMExclusiveDeathTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusiveDeathQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusiveDeathQuantFloat32;

    impl NMExclusiveDeathTrait for NMExclusiveDeathQuantFloat32 {}

    impl NeuronModel for NMExclusiveDeathQuantFloat32 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusiveDeathScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusiveDeathDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusiveDeathDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusiveDeathDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusiveDeathDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusiveDeathDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusiveDeathDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusiveDeathDataNeuronVariance<Self>;

        type QuantKind = NMExclusiveDeathQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusiveDeathQuantKind::Float32(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusiveDeathQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusiveDeathQuantEnum<P> {
            NMExclusiveDeathQuantEnum::Float32(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusiveDeathQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusiveDeathQuantKind>> {
            match quant_enum {
                NMExclusiveDeathQuantEnum::Float32(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusiveDeathQuantFloat32 {
        type MembranePotentialQuant = f32;
    }
}

pub mod quant_float_64 {
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::neurogenesis::ExclusiveDeathScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::{NMExclusiveDeathDataCorticalInternal, NMExclusiveDeathDataCorticalProperties, NMExclusiveDeathDataCorticalScratch, NMExclusiveDeathDataCorticalVariance, NMExclusiveDeathDataNeuronInternal, NMExclusiveDeathDataNeuronScratch, NMExclusiveDeathDataNeuronVariance, NMExclusiveDeathTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMExclusiveDeathQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMExclusiveDeathQuantFloat64;

    impl NMExclusiveDeathTrait for NMExclusiveDeathQuantFloat64 {}

    impl NeuronModel for NMExclusiveDeathQuantFloat64 {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = ExclusiveDeathScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMExclusiveDeathDataCorticalProperties<Self>;
        type CorticalDataInternal = NMExclusiveDeathDataCorticalInternal<Self>;
        type CorticalDataScratch = NMExclusiveDeathDataCorticalScratch<Self>;
        type CorticalDataVariance = NMExclusiveDeathDataCorticalVariance<Self>;
        type NeuronDataInternal = NMExclusiveDeathDataNeuronInternal<Self>;
        type NeuronDataScratch = NMExclusiveDeathDataNeuronScratch<Self>;
        type NeuronDataVariance = NMExclusiveDeathDataNeuronVariance<Self>;

        type QuantKind = NMExclusiveDeathQuantKind;
        const QUANT_KIND: Self::QuantKind = NMExclusiveDeathQuantKind::Float64(Self);

        type QuantEnum<P: NMPayloadTag> = NMExclusiveDeathQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMExclusiveDeathQuantEnum<P> {
            NMExclusiveDeathQuantEnum::Float64(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMExclusiveDeathQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMExclusiveDeathQuantKind>> {
            match quant_enum {
                NMExclusiveDeathQuantEnum::Float64(v) => Ok(v),
                other => Err(NeuronModelEnumConversionError::IncompatibleUnwrap {
                    expected: Self::QUANT_KIND,
                    actual: other.quant_kind(),
                }),
            }
        }
    }

    impl MembranePotentialQuantization for NMExclusiveDeathQuantFloat64 {
        type MembranePotentialQuant = f64;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Exclusive Death Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMExclusiveDeathQuantFloat16>: ::serde::Serialize, P::Of<NMExclusiveDeathQuantBFloat16>: ::serde::Serialize, P::Of<NMExclusiveDeathQuantFloat32>: ::serde::Serialize, P::Of<NMExclusiveDeathQuantFloat64>: ::serde::Serialize",
    deserialize = "P::Of<NMExclusiveDeathQuantFloat16>: ::serde::Deserialize<'de>, P::Of<NMExclusiveDeathQuantBFloat16>: ::serde::Deserialize<'de>, P::Of<NMExclusiveDeathQuantFloat32>: ::serde::Deserialize<'de>, P::Of<NMExclusiveDeathQuantFloat64>: ::serde::Deserialize<'de>"
))]
pub enum NMExclusiveDeathQuantEnum<P: NMPayloadTag> {
    Float16(P::Of<NMExclusiveDeathQuantFloat16>),
    BFloat16(P::Of<NMExclusiveDeathQuantBFloat16>),
    Float32(P::Of<NMExclusiveDeathQuantFloat32>),
    Float64(P::Of<NMExclusiveDeathQuantFloat64>),
}

impl<P: NMPayloadTag> NMExclusiveDeathQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMExclusiveDeathQuantKind {
        match self {
            Self::Float16(_) => NMExclusiveDeathQuantKind::Float16(NMExclusiveDeathQuantFloat16),
            Self::BFloat16(_) => NMExclusiveDeathQuantKind::BFloat16(NMExclusiveDeathQuantBFloat16),
            Self::Float32(_) => NMExclusiveDeathQuantKind::Float32(NMExclusiveDeathQuantFloat32),
            Self::Float64(_) => NMExclusiveDeathQuantKind::Float64(NMExclusiveDeathQuantFloat64),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> crate::connectome_basis::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Float16(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusiveDeathQuantFloat16>(v),
            Self::BFloat16(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusiveDeathQuantBFloat16>(v),
            Self::Float32(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusiveDeathQuantFloat32>(v),
            Self::Float64(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMExclusiveDeathQuantFloat64>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMExclusiveDeathQuantEnum<P>
where
    P::Of<NMExclusiveDeathQuantFloat16>: Clone,
    P::Of<NMExclusiveDeathQuantBFloat16>: Clone,
    P::Of<NMExclusiveDeathQuantFloat32>: Clone,
    P::Of<NMExclusiveDeathQuantFloat64>: Clone,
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

impl<P: NMPayloadTag> core::fmt::Debug for NMExclusiveDeathQuantEnum<P>
where
    P::Of<NMExclusiveDeathQuantFloat16>: core::fmt::Debug,
    P::Of<NMExclusiveDeathQuantBFloat16>: core::fmt::Debug,
    P::Of<NMExclusiveDeathQuantFloat32>: core::fmt::Debug,
    P::Of<NMExclusiveDeathQuantFloat64>: core::fmt::Debug,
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
impl<FIQ: FeagiIndexQuantization> From<NMExclusiveDeathQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMExclusiveDeathQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMExclusiveDeathQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMExclusiveDeathQuantEnum::Float16(g) => Self::Float16(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusiveDeathQuantEnum::BFloat16(g) => Self::BFloat16(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusiveDeathQuantEnum::Float32(g) => Self::Float32(NeurogenesisStorageOrGenerator::Generator(g)),
            NMExclusiveDeathQuantEnum::Float64(g) => Self::Float64(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMExclusiveDeathQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMExclusiveDeathQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMExclusiveDeathQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMExclusiveDeathQuantEnum::Float16(s) => Self::Float16(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusiveDeathQuantEnum::BFloat16(s) => Self::BFloat16(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusiveDeathQuantEnum::Float32(s) => Self::Float32(NeurogenesisStorageOrGenerator::Storage(s)),
            NMExclusiveDeathQuantEnum::Float64(s) => Self::Float64(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Exclusive Death Neuron Model
pub enum NMExclusiveDeathQuantKind {
    Float16(NMExclusiveDeathQuantFloat16),
    BFloat16(NMExclusiveDeathQuantBFloat16),
    Float32(NMExclusiveDeathQuantFloat32),
    Float64(NMExclusiveDeathQuantFloat64),
}


impl From<NMExclusiveDeathQuantKind> for NMKind {
    fn from(value: NMExclusiveDeathQuantKind) -> Self {
        NMKind::ExclusiveDeath(value)
    }
}

impl TryFrom<NMKind> for NMExclusiveDeathQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::ExclusiveDeath(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMExclusiveDeathQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMExclusiveDeathQuantEnum<P>) -> Self {
        NMEnum::ExclusiveDeath(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMExclusiveDeathQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::ExclusiveDeath(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
