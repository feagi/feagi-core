use crate::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::quantization_levels::FeagiIndexQuantization;
use quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use crate::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_standard_32_bit {
    use crate::neuron_models::neuron_models::memory_fire_hashing::neurogenesis::MemoryFireHashingScratchVarianceDefaults;
    use crate::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;
    use crate::neuron_models::neuron_models::memory_fire_hashing::{NMMemoryFireHashingDataCorticalInternal, NMMemoryFireHashingDataCorticalProperties, NMMemoryFireHashingDataCorticalScratch, NMMemoryFireHashingDataCorticalVariance, NMMemoryFireHashingDataNeuronInternal, NMMemoryFireHashingDataNeuronScratch, NMMemoryFireHashingDataNeuronVariance, NMMemoryFireHashingTrait};
    use crate::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::neuron_layout::linear::NeuronLayoutTagLinear;
    use crate::neuron_models::model_basis::NeuronModel;
    use crate::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMMemoryFireHashingQuantEnum;
    use crate::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMMemoryFireHashingQuantStandard32Bit;

    impl NMMemoryFireHashingTrait for NMMemoryFireHashingQuantStandard32Bit {
        type Period = f32;
        type Lifespan = u32;
        type FireCount = u16;
        type NeuronCount = u32;
    }

    impl NeuronModel for NMMemoryFireHashingQuantStandard32Bit {
        type NeuronLayoutTag = NeuronLayoutTagLinear;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = MemoryFireHashingScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMMemoryFireHashingDataCorticalProperties<Self>;
        type CorticalDataInternal = NMMemoryFireHashingDataCorticalInternal<Self>;
        type CorticalDataScratch = NMMemoryFireHashingDataCorticalScratch<Self>;
        type CorticalDataVariance = NMMemoryFireHashingDataCorticalVariance<Self>;
        type NeuronDataInternal = NMMemoryFireHashingDataNeuronInternal<Self>;
        type NeuronDataScratch = NMMemoryFireHashingDataNeuronScratch<Self>;
        type NeuronDataVariance = NMMemoryFireHashingDataNeuronVariance<Self>;

        type QuantKind = NMMemoryFireHashingQuantKind;
        const QUANT_KIND: Self::QuantKind = NMMemoryFireHashingQuantKind::Standard32Bit(Self);

        type QuantEnum<P: NMPayloadTag> = NMMemoryFireHashingQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMMemoryFireHashingQuantEnum<P> {
            NMMemoryFireHashingQuantEnum::Standard32Bit(data)
        }

        fn try_unwrap<P: NMPayloadTag>(
            quant_enum: NMMemoryFireHashingQuantEnum<P>,
        ) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMMemoryFireHashingQuantKind>> {
            match quant_enum {
                NMMemoryFireHashingQuantEnum::Standard32Bit(v) => Ok(v),
            }
        }
    }

    impl MembranePotentialQuantization for NMMemoryFireHashingQuantStandard32Bit {
        type MembranePotentialQuant = f32;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Memory Fire Hashing Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMMemoryFireHashingQuantStandard32Bit>: ::serde::Serialize",
    deserialize = "P::Of<NMMemoryFireHashingQuantStandard32Bit>: ::serde::Deserialize<'de>"
))]
pub enum NMMemoryFireHashingQuantEnum<P: NMPayloadTag> {
    Standard32Bit(P::Of<NMMemoryFireHashingQuantStandard32Bit>),
}

impl<P: NMPayloadTag> NMMemoryFireHashingQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMMemoryFireHashingQuantKind {
        match self {
            Self::Standard32Bit(_) => NMMemoryFireHashingQuantKind::Standard32Bit(NMMemoryFireHashingQuantStandard32Bit),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::quantization_levels::FeagiIndexQuantization>(&self) -> crate::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Standard32Bit(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMMemoryFireHashingQuantStandard32Bit>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMMemoryFireHashingQuantEnum<P>
where
    P::Of<NMMemoryFireHashingQuantStandard32Bit>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Standard32Bit(v) => Self::Standard32Bit(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMMemoryFireHashingQuantEnum<P>
where
    P::Of<NMMemoryFireHashingQuantStandard32Bit>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard32Bit(v) => f.debug_tuple("Standard32Bit").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMMemoryFireHashingQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMMemoryFireHashingQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMMemoryFireHashingQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMMemoryFireHashingQuantEnum::Standard32Bit(g) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMMemoryFireHashingQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMMemoryFireHashingQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMMemoryFireHashingQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMMemoryFireHashingQuantEnum::Standard32Bit(s) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Memory Fire Hashing Neuron Model
pub enum NMMemoryFireHashingQuantKind {
    Standard32Bit(NMMemoryFireHashingQuantStandard32Bit),
}


impl From<NMMemoryFireHashingQuantKind> for NMKind {
    fn from(value: NMMemoryFireHashingQuantKind) -> Self {
        NMKind::MemoryFireHashing(value)
    }
}

impl TryFrom<NMKind> for NMMemoryFireHashingQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::MemoryFireHashing(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMMemoryFireHashingQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMMemoryFireHashingQuantEnum<P>) -> Self {
        NMEnum::MemoryFireHashing(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMMemoryFireHashingQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::MemoryFireHashing(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
