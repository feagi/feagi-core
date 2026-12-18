use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierParseError;
use crate::basis::cortical_area::sensor::image::CSTSensorImage;
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::CSTSpawningRequestTag;
use crate::basis::cortical_area::{CSTConsume, CSTMap, CSTMapRef, CSTNeurogenesisTag, CSTPayloadTag, CSTRead, CorticalSubType, CorticalTypedEnum};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
// TODO this is very noisy in this file, yes, but these will be migrated to macros eventually

//region Cortical Type

pub const CORTICAL_TYPE_SENSOR_ID_BYTE: u8 = 2;

/// Cortical areas that take in sensory input
pub trait CorticalTypeSensor: CorticalSubType<
    InnerCorticalIDEncoder=CorticalIdentifierInnerEncoderRandom
    // Not locked to any specific layout
>
{}

//region Data Enums

/// Which subtype of the Sensor cortical type, and the neuron model / quant it is using
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTSensorKind {
    Image(CSTSensorImage),
}


/// Data of subtype payload tag `S`, for any subtype of the Sensor cortical type
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::Of<CSTSensorImage>: Serialize",
    deserialize = "S::Of<CSTSensorImage>: Deserialize<'de>"
))]
pub enum CTSensorEnum<S: CSTPayloadTag> {
    Image(S::Of<CSTSensorImage>),
}

//region Cortical Subtype Enum Internal impls

impl<S: CSTPayloadTag> CTSensorEnum<S> {
    /// Runs `visitor` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, visitor: V) -> V::Out {
        match self {
            Self::Image(data) => visitor.visit::<CSTSensorImage>(data),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::Image(data) => consumer.consume::<CSTSensorImage>(data),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CTSensorEnum<T> {
        match self {
            Self::Image(data) => CTSensorEnum::Image(mapper.map::<CSTSensorImage>(data)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CTSensorEnum<T> {
        match self {
            Self::Image(data) => CTSensorEnum::Image(mapper.map_ref::<CSTSensorImage>(data)),
        }
    }
}

impl<S: CSTPayloadTag> Clone for CTSensorEnum<S>
where
    S::Of<CSTSensorImage>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Image(data) => Self::Image(data.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CTSensorEnum<S>
where
    S::Of<CSTSensorImage>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Image(data) => f.debug_tuple("Image").field(data).finish(),
        }
    }
}

impl<S: CSTPayloadTag> From<CTSensorEnum<S>> for CorticalTypedEnum<S> {
    fn from(value: CTSensorEnum<S>) -> Self {
        CorticalTypedEnum::Sensor(value)
    }
}

//endregion

/// The generator of a cortical area, of any subtype of the Sensor cortical type
pub type CTSensorGenerator<FIQ> = CTSensorEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>;

/// The stored neuron data of a cortical area, of any subtype of the Sensor cortical type
#[cfg(feature = "alloc")]
pub type CTSensorStorage<FIQ> = CTSensorEnum<CSTNeurogenesisTag<NMNeurogenesisStorageTag<FIQ>>>;

/// The stored neuron data or the generator of a cortical area, of any subtype of the Sensor
/// cortical type
#[cfg(feature = "alloc")]
pub type CTSensorStorageOrGenerator<FIQ> = CTSensorEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>;

/// The spawning request of a cortical area, of any subtype of the Sensor cortical type
#[cfg(feature = "alloc")]
pub type CTSensorSpawningRequest<FIQ> = CTSensorEnum<CSTSpawningRequestTag<FIQ>>;

//endregion


//endregion

//region Cortical SubTypes

/// Cortical subtype for image input
pub mod image {
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::sensor::{CTSensorEnum, CorticalIdentifierSensor, CorticalTypeSensor};
    use crate::basis::cortical_area::{CSTNMMap, CSTNMMapRef, CSTPayloadTag, CorticalAllowedRegions, CorticalSubType, NeuronLayoutGateKeeperVoxelUnbounded, SizedVoxelLayoutDefault};
    use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::{NMFeagiAdvancedQuantEnum, NMFeagiAdvancedQuantKind};
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::{NMFeagiSimpleQuantEnum, NMFeagiSimpleQuantKind};
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::{NMFeagiLegacyQuantEnum, NMFeagiLegacyQuantKind};
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
    use serde::{Deserialize, Serialize};
    use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
    use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMPayloadTag};
    //region CorticalSubType

    /// Cortical SubType for image input. Each variant is a neuron model (and its quantization)
    /// supported by this cortical subtype
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CSTSensorImage {
        FeagiAdvanced(NMFeagiAdvancedQuantKind),
        FeagiSimple(NMFeagiSimpleQuantKind),
        FeagiLegacy(NMFeagiLegacyQuantKind),
    }

    impl CorticalSubType for CSTSensorImage {
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 10, 10, 10, 1>;
        type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperVoxelUnbounded<FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing>;
        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::InnerOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type SubTypeNMEnum<P: NMPayloadTag> = CSTSensorImageNMEnum<P>;
        type TypeEnum<S: CSTPayloadTag> = CTSensorEnum<S>;

        fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTSensorEnum<S> {
            CTSensorEnum::Image(data)
        }

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Sensor(CorticalIdentifierSensor::Image(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Sensor(CorticalIdentifierSensor::Image(inner))
        }

        fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
            matches!(id, CorticalIdentifier::Sensor(CorticalIdentifierSensor::Image(_)))
        }

        fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
            data: CSTSensorImageNMEnum<P>,
            mapper: M,
        ) -> CSTSensorImageNMEnum<Q> {
            match data {
                CSTSensorImageNMEnum::FeagiAdvanced(quant_enum) => CSTSensorImageNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTSensorImageNMEnum::FeagiSimple(quant_enum) => CSTSensorImageNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTSensorImageNMEnum::FeagiLegacy(quant_enum) => CSTSensorImageNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
            data: &CSTSensorImageNMEnum<P>,
            mapper: M,
        ) -> CSTSensorImageNMEnum<Q> {
            match data {
                CSTSensorImageNMEnum::FeagiAdvanced(quant_enum) => CSTSensorImageNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTSensorImageNMEnum::FeagiSimple(quant_enum) => CSTSensorImageNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTSensorImageNMEnum::FeagiLegacy(quant_enum) => CSTSensorImageNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
            data: &CSTSensorImageNMEnum<P>,
        ) -> CorticalLayoutContextEnum<FIQ> {
            match data {
                CSTSensorImageNMEnum::FeagiAdvanced(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTSensorImageNMEnum::FeagiSimple(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTSensorImageNMEnum::FeagiLegacy(quant_enum) => quant_enum.get_layout_cortical_context(),
            }
        }

        fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTSensorImageNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
            match self {
                CSTSensorImage::FeagiAdvanced(kind) => match kind {
                    NMFeagiAdvancedQuantKind::Standard32Bit(_) => <NMFeagiAdvancedQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTSensorImage::FeagiSimple(kind) => match kind {
                    NMFeagiSimpleQuantKind::Standard32Bit(_) => <NMFeagiSimpleQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTSensorImage::FeagiLegacy(kind) => match kind {
                    NMFeagiLegacyQuantKind::Standard32Bit(_) => <NMFeagiLegacyQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
            }
        }

        const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 0;
    }

    impl CorticalTypeSensor for CSTSensorImage {}
    
    impl From<CSTSensorImage> for NMKind {
        fn from(value: CSTSensorImage) -> Self {
            match value {
                CSTSensorImage::FeagiAdvanced(m) => NMKind::FeagiAdvanced(m),
                CSTSensorImage::FeagiSimple(m) => NMKind::FeagiSimple(m),
                CSTSensorImage::FeagiLegacy(m) => NMKind::FeagiLegacy(m),
            }
        }
    }
    
    //endregion

    //region SubType Neuron Model Enum

    /// Data of neuron model payload tag `P`, for any neuron model / quant the Image subtype
    /// supports
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<P>: Serialize, NMFeagiSimpleQuantEnum<P>: Serialize, NMFeagiLegacyQuantEnum<P>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<P>: Deserialize<'de>, NMFeagiSimpleQuantEnum<P>: Deserialize<'de>, NMFeagiLegacyQuantEnum<P>: Deserialize<'de>"
    ))]
    pub enum CSTSensorImageNMEnum<P: NMPayloadTag> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<P>),
        FeagiSimple(NMFeagiSimpleQuantEnum<P>),
        FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
    }

    impl<P: NMPayloadTag> CSTSensorImageNMEnum<P> {
        /// The subtype, with the neuron model / quant of the data held
        pub const fn kind(&self) -> CSTSensorImage {
            match self {
                Self::FeagiAdvanced(quant_enum) => CSTSensorImage::FeagiAdvanced(quant_enum.quant_kind()),
                Self::FeagiSimple(quant_enum) => CSTSensorImage::FeagiSimple(quant_enum.quant_kind()),
                Self::FeagiLegacy(quant_enum) => CSTSensorImage::FeagiLegacy(quant_enum.quant_kind()),
            }
        }
    }

    impl<P: NMPayloadTag> Clone for CSTSensorImageNMEnum<P>
    where
        NMFeagiAdvancedQuantEnum<P>: Clone,
        NMFeagiSimpleQuantEnum<P>: Clone,
        NMFeagiLegacyQuantEnum<P>: Clone,
    {
        fn clone(&self) -> Self {
            match self {
                Self::FeagiAdvanced(quant_enum) => Self::FeagiAdvanced(quant_enum.clone()),
                Self::FeagiSimple(quant_enum) => Self::FeagiSimple(quant_enum.clone()),
                Self::FeagiLegacy(quant_enum) => Self::FeagiLegacy(quant_enum.clone()),
            }
        }
    }

    impl<P: NMPayloadTag> core::fmt::Debug for CSTSensorImageNMEnum<P>
    where
        NMFeagiAdvancedQuantEnum<P>: core::fmt::Debug,
        NMFeagiSimpleQuantEnum<P>: core::fmt::Debug,
        NMFeagiLegacyQuantEnum<P>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::FeagiAdvanced(quant_enum) => f.debug_tuple("FeagiAdvanced").field(quant_enum).finish(),
                Self::FeagiSimple(quant_enum) => f.debug_tuple("FeagiSimple").field(quant_enum).finish(),
                Self::FeagiLegacy(quant_enum) => f.debug_tuple("FeagiLegacy").field(quant_enum).finish(),
            }
        }
    }

    impl<P: NMPayloadTag> From<CSTSensorImageNMEnum<P>> for NMEnum<P> {
        fn from(value: CSTSensorImageNMEnum<P>) -> Self {
            match value {
                CSTSensorImageNMEnum::FeagiAdvanced(quant_enum) => NMEnum::FeagiAdvanced(quant_enum),
                CSTSensorImageNMEnum::FeagiSimple(quant_enum) => NMEnum::FeagiSimple(quant_enum),
                CSTSensorImageNMEnum::FeagiLegacy(quant_enum) => NMEnum::FeagiLegacy(quant_enum),
            }
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiAdvancedQuantEnum<P>> for CSTSensorImageNMEnum<P> {
        fn from(value: NMFeagiAdvancedQuantEnum<P>) -> Self {
            CSTSensorImageNMEnum::FeagiAdvanced(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiSimpleQuantEnum<P>> for CSTSensorImageNMEnum<P> {
        fn from(value: NMFeagiSimpleQuantEnum<P>) -> Self {
            CSTSensorImageNMEnum::FeagiSimple(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for CSTSensorImageNMEnum<P> {
        fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
            CSTSensorImageNMEnum::FeagiLegacy(value)
        }
    }

    //endregion

    //region Supported Neuron Models

    // Neuron Model: Feagi Advanced
    pub mod feagi_advanced {
        use crate::basis::cortical_area::sensor::image::{CSTSensorImage, CSTSensorImageNMEnum};
        use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        #[cfg(feature = "alloc")]
        use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::{NMFeagiAdvancedDataCorticalProperties, NMFeagiAdvancedDataCorticalVariance, NMFeagiAdvancedDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTSensorImage> for NMFeagiAdvancedQuantStandard32Bit {
            fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>>()
                -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    neuron_layout: Def::default_neuron_layout(),
                    cortical_properties: NMFeagiAdvancedDataCorticalProperties {
                        refractory_period: Period::QUANT_ONE,
                        firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
                        leak_coefficient: CorticalAreaNeuronPotential::QUANT_ZERO,
                        leak_variability: CorticalAreaNeuronPotential::QUANT_ZERO,
                        postsynaptic_current: CorticalAreaNeuronPotential::QUANT_ZERO,
                        postsynaptic_current_max: CorticalAreaNeuronPotential::QUANT_ZERO,
                        degeneration: CorticalAreaNeuronPotential::QUANT_ZERO,
                    },
                    cortical_internal: Default::default(),
                    cortical_variance: NMFeagiAdvancedDataCorticalVariance {
                        firing_threshold_increment_x: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_y: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_z: CorticalAreaNeuronPotential::QUANT_ZERO,
                    },
                    neuron_internal: NMFeagiAdvancedDataNeuronInternal {
                        refractory_countdown: Period::QUANT_ONE,
                    }
                }
            }

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTSensorImageNMEnum<P> {
                CSTSensorImageNMEnum::FeagiAdvanced(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTSensorImage>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTSensorImage as CorticalSubType>::NeuronLayoutDefault<FIQ>,
                >()
                .neuron_internal
            }
        }
    }

    // Neuron Model: Feagi Simple
    pub mod feagi_simple {
        use crate::basis::cortical_area::sensor::image::{CSTSensorImage, CSTSensorImageNMEnum};
        use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        #[cfg(feature = "alloc")]
        use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::{NMFeagiSimpleDataCorticalProperties, NMFeagiSimpleDataCorticalVariance, NMFeagiSimpleDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTSensorImage> for NMFeagiSimpleQuantStandard32Bit {
            fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>>()
                -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    neuron_layout: Def::default_neuron_layout(),
                    cortical_properties: NMFeagiSimpleDataCorticalProperties {
                        refractory_period: Period::QUANT_ONE,
                        firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
                        postsynaptic_current: CorticalAreaNeuronPotential::QUANT_ZERO,
                        postsynaptic_current_max: CorticalAreaNeuronPotential::QUANT_ZERO,
                    },
                    cortical_internal: Default::default(),
                    cortical_variance: NMFeagiSimpleDataCorticalVariance::default(),
                    neuron_internal: NMFeagiSimpleDataNeuronInternal {
                        refractory_countdown: Period::QUANT_ONE,
                    }
                }
            }

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTSensorImageNMEnum<P> {
                CSTSensorImageNMEnum::FeagiSimple(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTSensorImage>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTSensorImage as CorticalSubType>::NeuronLayoutDefault<FIQ>,
                >()
                .neuron_internal
            }
        }
    }

    // Neuron Model: Feagi Legacy
    pub mod feagi_legacy {
        use crate::basis::cortical_area::sensor::image::{CSTSensorImage, CSTSensorImageNMEnum};
        use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        #[cfg(feature = "alloc")]
        use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTSensorImage> for NMFeagiLegacyQuantStandard32Bit {
            fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>>()
                -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    neuron_layout: Def::default_neuron_layout(),
                    cortical_properties: NMFeagiLegacyDataCorticalProperties {
                        refractory_period: Period::QUANT_ONE,
                        firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
                        leak_coefficient: CorticalAreaNeuronPotential::QUANT_ZERO,
                        leak_variability: CorticalAreaNeuronPotential::QUANT_ZERO,
                        postsynaptic_current: CorticalAreaNeuronPotential::QUANT_ZERO,
                        postsynaptic_current_max: CorticalAreaNeuronPotential::QUANT_ZERO,
                        degeneration: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_limit: CorticalAreaNeuronPotential::QUANT_ZERO,
                        excitability: CorticalAreaNeuronPotential::QUANT_ONE,
                        consecutive_fire_count_max: 0,
                        snooze_period: Period::QUANT_ZERO,
                        is_accumulating_charge: true,
                    },
                    cortical_internal: Default::default(),
                    cortical_variance: NMFeagiLegacyDataCorticalVariance {
                        firing_threshold_increment_x: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_y: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_z: CorticalAreaNeuronPotential::QUANT_ZERO,
                    },
                    neuron_internal: NMFeagiLegacyDataNeuronInternal {
                        refractory_countdown: Period::QUANT_ONE,
                    }
                }
            }

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTSensorImageNMEnum<P> {
                CSTSensorImageNMEnum::FeagiLegacy(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTSensorImage>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTSensorImage as CorticalSubType>::NeuronLayoutDefault<FIQ>,
                >()
                .neuron_internal
            }
        }
    }

    //endregion
}

//endregion

//region CorticalIdentifier

#[repr(C, u8)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum CorticalIdentifierSensor {
    Image(CorticalIdentifierInner<<CSTSensorImage as CorticalSubType>::InnerCorticalIDEncoder>)
}

impl CorticalIdentifierSensor {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(crate) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError>
    {
        debug_assert_eq!(bytes[0] % 128, 2);
        Ok(
            match bytes[1] {
                0 => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierSensor::Image(inner)
                },
                err => {
                    return Err(CorticalIdentifierParseError::InvalidCorticalSubtype(err))
                }
            }
        )
    }

    /// Given the first byte is already written, write the following bytes
    pub(crate) fn write_to_cortical_identifier_bytes(&self, bytes: &mut [u8; 8]) {
        let [_, subtype, inner_bytes @ ..] = bytes;
        match self {
            CorticalIdentifierSensor::Image(inner) => {
                *subtype = 0;
                inner.copy_to_bytes(inner_bytes);
            }
        }
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifierSensor::Image(inner) => {
                CorticalIdentifierSensor::Image(inner.reroll_inner(rng))
            }
        }
    }
}

//endregion
