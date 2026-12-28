use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};

pub mod quant_standard_32_bit {
    use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::neurogenesis::FeagiSimpleScratchVarianceDefaults;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::{NMFeagiSimpleDataCorticalInternal, NMFeagiSimpleDataCorticalProperties, NMFeagiSimpleDataCorticalScratch, NMFeagiSimpleDataCorticalVariance, NMFeagiSimpleDataNeuronInternal, NMFeagiSimpleDataNeuronScratch, NMFeagiSimpleDataNeuronVariance, NMFeagiSimpleTrait};
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
    use super::NMFeagiSimpleQuantEnum;
    use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMFeagiSimpleQuantStandard32Bit;

    impl NMFeagiSimpleTrait for NMFeagiSimpleQuantStandard32Bit {
        type Period = f32;
    }

    impl NeuronModel for NMFeagiSimpleQuantStandard32Bit {
        const IS_TRAINABLE: bool = false;
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = FeagiSimpleScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMFeagiSimpleDataCorticalProperties<Self>;
        type CorticalDataInternal = NMFeagiSimpleDataCorticalInternal<Self>;
        type CorticalDataScratch = NMFeagiSimpleDataCorticalScratch<Self>;
        type CorticalDataVariance = NMFeagiSimpleDataCorticalVariance<Self>;
        type NeuronDataInternal = NMFeagiSimpleDataNeuronInternal<Self>;
        type NeuronDataScratch = NMFeagiSimpleDataNeuronScratch<Self>;
        type NeuronDataVariance = NMFeagiSimpleDataNeuronVariance<Self>;

        type QuantKind = NMFeagiSimpleQuantKind;

        const QUANT_KIND: Self::QuantKind = NMFeagiSimpleQuantKind::Standard32Bit(Self);

        type QuantEnum<P: NMPayloadTag> = NMFeagiSimpleQuantEnum<P>;

        fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMFeagiSimpleQuantEnum<P> {
            NMFeagiSimpleQuantEnum::Standard32Bit(data)
        }

        fn try_unwrap<P: NMPayloadTag>(quant_enum: NMFeagiSimpleQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMFeagiSimpleQuantKind>> {
            match quant_enum {
                NMFeagiSimpleQuantEnum::Standard32Bit(v) => Ok(v),
            }
        }
    }

    impl MembranePotentialQuantization for NMFeagiSimpleQuantStandard32Bit {
        type MembranePotentialQuant = f32;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Feagi Simple Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMFeagiSimpleQuantStandard32Bit>: ::serde::Serialize",
    deserialize = "P::Of<NMFeagiSimpleQuantStandard32Bit>: ::serde::Deserialize<'de>"
))]
pub enum NMFeagiSimpleQuantEnum<P: NMPayloadTag> {
    Standard32Bit(P::Of<NMFeagiSimpleQuantStandard32Bit>),
}

impl<P: NMPayloadTag> NMFeagiSimpleQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMFeagiSimpleQuantKind {
        match self {
            Self::Standard32Bit(_) => NMFeagiSimpleQuantKind::Standard32Bit(NMFeagiSimpleQuantStandard32Bit),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: crate::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> crate::connectome_basis::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
        match self {
            Self::Standard32Bit(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMFeagiSimpleQuantStandard32Bit>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMFeagiSimpleQuantEnum<P>
where
    P::Of<NMFeagiSimpleQuantStandard32Bit>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Standard32Bit(v) => Self::Standard32Bit(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMFeagiSimpleQuantEnum<P>
where
    P::Of<NMFeagiSimpleQuantStandard32Bit>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard32Bit(v) => f.debug_tuple("Standard32Bit").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiSimpleQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMFeagiSimpleQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiSimpleQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMFeagiSimpleQuantEnum::Standard32Bit(g) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiSimpleQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMFeagiSimpleQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiSimpleQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMFeagiSimpleQuantEnum::Standard32Bit(s) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Feagi Simple Neuron Model
pub enum NMFeagiSimpleQuantKind {
    Standard32Bit(NMFeagiSimpleQuantStandard32Bit),
}


impl From<NMFeagiSimpleQuantKind> for NMKind {
    fn from(value: NMFeagiSimpleQuantKind) -> Self {
        NMKind::FeagiSimple(value)
    }
}

impl TryFrom<NMKind> for NMFeagiSimpleQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::FeagiSimple(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiSimpleQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMFeagiSimpleQuantEnum<P>) -> Self {
        NMEnum::FeagiSimple(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMFeagiSimpleQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::FeagiSimple(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
