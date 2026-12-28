use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_standard_32_bit {
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::neurogenesis::FeagiLegacyScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalInternal, NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalScratch, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal, NMFeagiLegacyDataNeuronScratch, NMFeagiLegacyDataNeuronVariance, NMFeagiLegacyTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMFeagiLegacyQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMFeagiLegacyQuantStandard32Bit;

    impl NMFeagiLegacyTrait for NMFeagiLegacyQuantStandard32Bit {
        type Period = f32;
        type FireCount = u32;
    }

    impl NeuronModel for NMFeagiLegacyQuantStandard32Bit {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = FeagiLegacyScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMFeagiLegacyDataCorticalProperties<Self>;
        type CorticalDataInternal = NMFeagiLegacyDataCorticalInternal<Self>;
        type CorticalDataScratch = NMFeagiLegacyDataCorticalScratch<Self>;
        type CorticalDataVariance = NMFeagiLegacyDataCorticalVariance<Self>;
        type NeuronDataInternal = NMFeagiLegacyDataNeuronInternal<Self>;
        type NeuronDataScratch = NMFeagiLegacyDataNeuronScratch<Self>;
        type NeuronDataVariance = NMFeagiLegacyDataNeuronVariance<Self>;

        type QuantKind = NMFeagiLegacyQuantKind;
        const QUANT_KIND: Self::QuantKind = NMFeagiLegacyQuantKind::Standard32Bit(Self);

        type QuantEnum<P: NMPayloadTag> = NMFeagiLegacyQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMFeagiLegacyQuantEnum<P> {
            NMFeagiLegacyQuantEnum::Standard32Bit(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMFeagiLegacyQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMFeagiLegacyQuantKind>> {
            match quant_enum {
                NMFeagiLegacyQuantEnum::Standard32Bit(v) => Ok(v),
            }
        }
    }

    impl MembranePotentialQuantization for NMFeagiLegacyQuantStandard32Bit {
        type MembranePotentialQuant = f32;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Feagi legacy Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMFeagiLegacyQuantStandard32Bit>: ::serde::Serialize",
    deserialize = "P::Of<NMFeagiLegacyQuantStandard32Bit>: ::serde::Deserialize<'de>"
))]
pub enum NMFeagiLegacyQuantEnum<P: NMPayloadTag> {
    Standard32Bit(P::Of<NMFeagiLegacyQuantStandard32Bit>),
}

impl<P: NMPayloadTag> NMFeagiLegacyQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMFeagiLegacyQuantKind {
        match self {
            Self::Standard32Bit(_) => NMFeagiLegacyQuantKind::Standard32Bit(NMFeagiLegacyQuantStandard32Bit),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> crate::connectome_basis::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Standard32Bit(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMFeagiLegacyQuantStandard32Bit>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMFeagiLegacyQuantEnum<P>
where
    P::Of<NMFeagiLegacyQuantStandard32Bit>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Standard32Bit(v) => Self::Standard32Bit(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMFeagiLegacyQuantEnum<P>
where
    P::Of<NMFeagiLegacyQuantStandard32Bit>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard32Bit(v) => f.debug_tuple("Standard32Bit").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiLegacyQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMFeagiLegacyQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiLegacyQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMFeagiLegacyQuantEnum::Standard32Bit(g) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiLegacyQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMFeagiLegacyQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiLegacyQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMFeagiLegacyQuantEnum::Standard32Bit(s) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Feagi legacy Neuron Model
pub enum NMFeagiLegacyQuantKind {
    Standard32Bit(NMFeagiLegacyQuantStandard32Bit),
}


impl From<NMFeagiLegacyQuantKind> for NMKind {
    fn from(value: NMFeagiLegacyQuantKind) -> Self {
        NMKind::FeagiLegacy(value)
    }
}

impl TryFrom<NMKind> for NMFeagiLegacyQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::FeagiLegacy(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
        NMEnum::FeagiLegacy(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMFeagiLegacyQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::FeagiLegacy(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
