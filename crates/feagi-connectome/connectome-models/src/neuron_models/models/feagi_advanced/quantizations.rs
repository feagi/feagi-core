use crate::neuron_models::models::kind::NMKind;
use crate::neuron_models::models::{NMPayloadTag, NeuronModelExtension, NMEnum, NeuronModelEnumConversionError};
#[cfg(feature = "alloc")]
use crate::neuron_models::models::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageTag, NMNeurogenesisStorageOrGeneratorTag};
#[cfg(feature = "alloc")]
use connectome_basis::neuron_model::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;


pub mod quant_standard_32_bit {
    use connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use connectome_basis::neuron_model::NeuronModel;
    use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
    use crate::neuron_models::models::feagi_advanced::{NMFeagiAdvancedDataCorticalInternal, NMFeagiAdvancedDataCorticalProperties, NMFeagiAdvancedDataCorticalScratch, NMFeagiAdvancedDataCorticalVariance, NMFeagiAdvancedDataNeuronInternal, NMFeagiAdvancedDataNeuronScratch, NMFeagiAdvancedDataNeuronVariance, NMFeagiAdvancedTrait};
    use crate::neuron_models::models::feagi_advanced::neurogenesis::FeagiAdvancedScratchVarianceDefaults;
    use crate::neuron_models::models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;
    use crate::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;

    #[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
    pub struct NMFeagiAdvancedQuantStandard32Bit;

    impl NMFeagiAdvancedTrait for NMFeagiAdvancedQuantStandard32Bit {
        type Period = f32;
    }

    impl NeuronModel for NMFeagiAdvancedQuantStandard32Bit {
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = FeagiAdvancedScratchVarianceDefaults<FIQ, Self>;

        type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;

        type CorticalDataProperties = NMFeagiAdvancedDataCorticalProperties<Self>;
        type CorticalDataInternal = NMFeagiAdvancedDataCorticalInternal<Self>;
        type CorticalDataScratch = NMFeagiAdvancedDataCorticalScratch<Self>;
        type CorticalDataVariance = NMFeagiAdvancedDataCorticalVariance<Self>;
        type NeuronDataInternal = NMFeagiAdvancedDataNeuronInternal<Self>;
        type NeuronDataScratch = NMFeagiAdvancedDataNeuronScratch<Self>;
        type NeuronDataVariance = NMFeagiAdvancedDataNeuronVariance<Self>;

        type QuantKind = NMFeagiAdvancedQuantKind;
        const QUANT_KIND: Self::QuantKind = NMFeagiAdvancedQuantKind::Standard32Bit(Self);
    }

    impl MembranePotentialQuantization for NMFeagiAdvancedQuantStandard32Bit {
        type MembranePotentialQuant = f32;
    }
}

//region Shared

//region QuantEnum

/// Data of payload tag `P` for a given quantization of the Feagi Advanced Neuron Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<NMFeagiAdvancedQuantStandard32Bit>: ::serde::Serialize",
    deserialize = "P::Of<NMFeagiAdvancedQuantStandard32Bit>: ::serde::Deserialize<'de>"
))]
pub enum NMFeagiAdvancedQuantEnum<P: NMPayloadTag> {
    Standard32Bit(P::Of<NMFeagiAdvancedQuantStandard32Bit>),
}

impl<P: NMPayloadTag> NMFeagiAdvancedQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> NMFeagiAdvancedQuantKind {
        match self {
            Self::Standard32Bit(_) => NMFeagiAdvancedQuantKind::Standard32Bit(NMFeagiAdvancedQuantStandard32Bit),
        }
    }

    /// The cortical level context of the layout of the neurogenesis held, whichever quantization it is
    pub fn get_layout_cortical_context<FIQ: ::connectome_basis::quantization_levels::FeagiIndexQuantization>(&self) -> ::connectome_basis::neuron_model::neuron_layout::CorticalLayoutContextEnum<FIQ>
    where
        P: crate::neuron_models::models::NMNeurogenesisTagType<FIQ>,
    {
        use crate::neuron_models::models::NMNeurogenesisTagType;
        match self {
            Self::Standard32Bit(v) => <P as NMNeurogenesisTagType<FIQ>>::get_layout_cortical_context::<NMFeagiAdvancedQuantStandard32Bit>(v),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMFeagiAdvancedQuantEnum<P>
where
    P::Of<NMFeagiAdvancedQuantStandard32Bit>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Standard32Bit(v) => Self::Standard32Bit(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMFeagiAdvancedQuantEnum<P>
where
    P::Of<NMFeagiAdvancedQuantStandard32Bit>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard32Bit(v) => f.debug_tuple("Standard32Bit").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiAdvancedQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiAdvancedQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMFeagiAdvancedQuantEnum::Standard32Bit(g) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageTag<FIQ>>> for NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMFeagiAdvancedQuantEnum::Standard32Bit(s) => Self::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

impl NeuronModelExtension for NMFeagiAdvancedQuantStandard32Bit {
    type QuantEnum<P: NMPayloadTag> = NMFeagiAdvancedQuantEnum<P>;

    fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> NMFeagiAdvancedQuantEnum<P> {
        NMFeagiAdvancedQuantEnum::Standard32Bit(data)
    }

    fn try_unwrap<P: NMPayloadTag>(quant_enum: NMFeagiAdvancedQuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMFeagiAdvancedQuantKind>> {
        match quant_enum {
            NMFeagiAdvancedQuantEnum::Standard32Bit(v) => Ok(v),
        }
    }
}

//endregion

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
/// Describes the quantization of the Feagi Advanced Neuron Model
pub enum NMFeagiAdvancedQuantKind {
    Standard32Bit(NMFeagiAdvancedQuantStandard32Bit),
}


impl From<NMFeagiAdvancedQuantKind> for NMKind {
    fn from(value: NMFeagiAdvancedQuantKind) -> Self {
        NMKind::FeagiAdvanced(value)
    }
}

impl TryFrom<NMKind> for NMFeagiAdvancedQuantKind {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMKind) -> Result<Self, Self::Error> {
        match value {
            NMKind::FeagiAdvanced(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiAdvancedQuantEnum<P>> for NMEnum<P> {
    fn from(value: NMFeagiAdvancedQuantEnum<P>) -> Self {
        NMEnum::FeagiAdvanced(value)
    }
}

impl<P: NMPayloadTag> TryFrom<NMEnum<P>> for NMFeagiAdvancedQuantEnum<P> {
    type Error = NeuronModelEnumConversionError<NMKind>;

    fn try_from(value: NMEnum<P>) -> Result<Self, Self::Error> {
        match value {
            NMEnum::FeagiAdvanced(v) => Ok(v),
            _ => Err(NeuronModelEnumConversionError::IncompatibleModel),
        }
    }
}

//endregion
