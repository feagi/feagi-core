use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_standard_32_bit {
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::neurogenesis::FeagiLegacyMemoryScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalScratch, NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryDataNeuronScratch, NMFeagiLegacyMemoryDataNeuronVariance, NMFeagiLegacyMemoryTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::linear::NeuronLayoutTagLinear;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMFeagiLegacyMemoryQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMFeagiLegacyMemoryQuantStandard32Bit;

    impl NMFeagiLegacyMemoryTrait for NMFeagiLegacyMemoryQuantStandard32Bit {
        type Period = f32;
        type FireCount = u16;
        type NeuronCount = u32;
    }

    impl NeuronModel for NMFeagiLegacyMemoryQuantStandard32Bit {
        const IS_TRAINABLE: bool = true;

        type NeuronLayoutTag = NeuronLayoutTagLinear;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = FeagiLegacyMemoryScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMFeagiLegacyMemoryDataCorticalProperties<Self>;
        type CorticalDataInternal = NMFeagiLegacyMemoryDataCorticalInternal<Self>;
        type CorticalDataScratch = NMFeagiLegacyMemoryDataCorticalScratch<Self>;
        type CorticalDataVariance = NMFeagiLegacyMemoryDataCorticalVariance<Self>;
        type NeuronDataInternal = NMFeagiLegacyMemoryDataNeuronInternal<Self>;
        type NeuronDataScratch = NMFeagiLegacyMemoryDataNeuronScratch<Self>;
        type NeuronDataVariance = NMFeagiLegacyMemoryDataNeuronVariance<Self>;

        type QuantKind = NMFeagiLegacyMemoryQuantKind;
        const QUANT_KIND: Self::QuantKind = NMFeagiLegacyMemoryQuantKind::Standard32Bit(Self);

        type QuantEnum<P: NMPayloadTag> = NMFeagiLegacyMemoryQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMFeagiLegacyMemoryQuantEnum<P> {
            NMFeagiLegacyMemoryQuantEnum::Standard32Bit(data)
        }

        fn try_unwrap<P: NMPayloadTag>(
            quant_enum: NMFeagiLegacyMemoryQuantEnum<P>,
        ) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMFeagiLegacyMemoryQuantKind>> {
            match quant_enum {
                NMFeagiLegacyMemoryQuantEnum::Standard32Bit(v) => Ok(v),
            }
        }
    }

    impl MembranePotentialQuantization for NMFeagiLegacyMemoryQuantStandard32Bit {
        type MembranePotentialQuant = f32;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the FEAGI Legacy Memory Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMFeagiLegacyMemoryQuantStandard32Bit>: ::serde::Serialize",
    deserialize = "P::Of<NMFeagiLegacyMemoryQuantStandard32Bit>: ::serde::Deserialize<'de>"
))]
pub enum NMFeagiLegacyMemoryQuantEnum<P: NMPayloadTag> {
    Standard32Bit(P::Of<NMFeagiLegacyMemoryQuantStandard32Bit>),
}

impl<P: NMPayloadTag> NMFeagiLegacyMemoryQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMFeagiLegacyMemoryQuantKind {
        match self {
            Self::Standard32Bit(_) => NMFeagiLegacyMemoryQuantKind::Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> crate::connectome_basis::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Standard32Bit(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMFeagiLegacyMemoryQuantStandard32Bit>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMFeagiLegacyMemoryQuantEnum<P>
where
    P::Of<NMFeagiLegacyMemoryQuantStandard32Bit>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Standard32Bit(v) => Self::Standard32Bit(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMFeagiLegacyMemoryQuantEnum<P>
where
    P::Of<NMFeagiLegacyMemoryQuantStandard32Bit>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard32Bit(v) => f.debug_tuple("Standard32Bit").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMFeagiLegacyMemoryQuantEnum::Standard32Bit(g) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiLegacyMemoryQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMFeagiLegacyMemoryQuantEnum::Standard32Bit(s) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the FEAGI Legacy Memory Neuron Model
pub enum NMFeagiLegacyMemoryQuantKind {
    Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit),
}


impl From<NMFeagiLegacyMemoryQuantKind> for NMKind {
    fn from(value: NMFeagiLegacyMemoryQuantKind) -> Self {
        NMKind::FeagiLegacyMemory(value)
    }
}

impl TryFrom<NMKind> for NMFeagiLegacyMemoryQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::FeagiLegacyMemory(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiLegacyMemoryQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMFeagiLegacyMemoryQuantEnum<P>) -> Self {
        NMEnum::FeagiLegacyMemory(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMFeagiLegacyMemoryQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::FeagiLegacyMemory(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
