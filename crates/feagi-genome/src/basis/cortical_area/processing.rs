use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierParseError;
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::CSTSpawningRequestTag;
use crate::basis::cortical_area::{CSTConsume, CSTMap, CSTMapRef, CSTNeurogenesisTag, CSTPayloadTag, CSTRead, CorticalSubType, CorticalTypedEnum};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
// TODO this is very noisy in this file, yes, but these will be migrated to macros eventually

//region Cortical Type

pub const CORTICAL_TYPE_PROCESSING_ID_BYTE: u8 = 1;

/// Cortical areas for general processing, typically between inputs and outputs
pub trait CorticalTypeProcessing: CorticalSubType<
    InnerCorticalIDEncoder=CorticalIdentifierInnerEncoderRandom
    // Not locked to any specific layout
>
{}

//region Data Enums

/// Which subtype of the Processing cortical type, and the neuron model / quant it is using
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTProcessingKind {
    Interconnect(CSTProcessingInterconnect),
    Memory(CSTProcessingMemory),
    ModulatorDriver(CSTProcessingModulatorDriver),
}


/// Data of subtype payload tag `S`, for any subtype of the Processing cortical type
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::Of<CSTProcessingInterconnect>: Serialize, S::Of<CSTProcessingMemory>: Serialize, S::Of<CSTProcessingModulatorDriver>: Serialize",
    deserialize = "S::Of<CSTProcessingInterconnect>: Deserialize<'de>, S::Of<CSTProcessingMemory>: Deserialize<'de>, S::Of<CSTProcessingModulatorDriver>: Deserialize<'de>"
))]
pub enum CTProcessingEnum<S: CSTPayloadTag> {
    Interconnect(S::Of<CSTProcessingInterconnect>),
    Memory(S::Of<CSTProcessingMemory>),
    ModulatorDriver(S::Of<CSTProcessingModulatorDriver>),
}

//region Cortical Subtype Enum Internal impls

impl<S: CSTPayloadTag> CTProcessingEnum<S> {
    /// Runs `visitor` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, visitor: V) -> V::Out {
        match self {
            Self::Interconnect(data) => visitor.visit::<CSTProcessingInterconnect>(data),
            Self::Memory(data) => visitor.visit::<CSTProcessingMemory>(data),
            Self::ModulatorDriver(data) => visitor.visit::<CSTProcessingModulatorDriver>(data),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::Interconnect(data) => consumer.consume::<CSTProcessingInterconnect>(data),
            Self::Memory(data) => consumer.consume::<CSTProcessingMemory>(data),
            Self::ModulatorDriver(data) => consumer.consume::<CSTProcessingModulatorDriver>(data),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CTProcessingEnum<T> {
        match self {
            Self::Interconnect(data) => CTProcessingEnum::Interconnect(mapper.map::<CSTProcessingInterconnect>(data)),
            Self::Memory(data) => CTProcessingEnum::Memory(mapper.map::<CSTProcessingMemory>(data)),
            Self::ModulatorDriver(data) => CTProcessingEnum::ModulatorDriver(mapper.map::<CSTProcessingModulatorDriver>(data)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CTProcessingEnum<T> {
        match self {
            Self::Interconnect(data) => CTProcessingEnum::Interconnect(mapper.map_ref::<CSTProcessingInterconnect>(data)),
            Self::Memory(data) => CTProcessingEnum::Memory(mapper.map_ref::<CSTProcessingMemory>(data)),
            Self::ModulatorDriver(data) => CTProcessingEnum::ModulatorDriver(mapper.map_ref::<CSTProcessingModulatorDriver>(data)),
        }
    }
}

impl<S: CSTPayloadTag> Clone for CTProcessingEnum<S>
where
    S::Of<CSTProcessingInterconnect>: Clone,
    S::Of<CSTProcessingMemory>: Clone,
    S::Of<CSTProcessingModulatorDriver>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Interconnect(data) => Self::Interconnect(data.clone()),
            Self::Memory(data) => Self::Memory(data.clone()),
            Self::ModulatorDriver(data) => Self::ModulatorDriver(data.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CTProcessingEnum<S>
where
    S::Of<CSTProcessingInterconnect>: core::fmt::Debug,
    S::Of<CSTProcessingMemory>: core::fmt::Debug,
    S::Of<CSTProcessingModulatorDriver>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Interconnect(data) => f.debug_tuple("Interconnect").field(data).finish(),
            Self::Memory(data) => f.debug_tuple("Memory").field(data).finish(),
            Self::ModulatorDriver(data) => f.debug_tuple("ModulatorDriver").field(data).finish(),
        }
    }
}

impl<S: CSTPayloadTag> From<CTProcessingEnum<S>> for CorticalTypedEnum<S> {
    fn from(value: CTProcessingEnum<S>) -> Self {
        CorticalTypedEnum::Processing(value)
    }
}

//endregion

/// The generator of a cortical area, of any subtype of the Processing cortical type
pub type CTProcessingGenerator<FIQ> = CTProcessingEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>;

/// The stored neuron data of a cortical area, of any subtype of the Processing cortical type
#[cfg(feature = "alloc")]
pub type CTProcessingStorage<FIQ> = CTProcessingEnum<CSTNeurogenesisTag<NMNeurogenesisStorageTag<FIQ>>>;

/// The stored neuron data or the generator of a cortical area, of any subtype of the Processing
/// cortical type
#[cfg(feature = "alloc")]
pub type CTProcessingStorageOrGenerator<FIQ> = CTProcessingEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>;

/// The spawning request of a cortical area, of any subtype of the Processing cortical type
#[cfg(feature = "alloc")]
pub type CTProcessingSpawningRequest<FIQ> = CTProcessingEnum<CSTSpawningRequestTag<FIQ>>;

//endregion


//endregion

//region Cortical SubTypes

/// The most common cortical subtype for general processing between inputs and outputs
pub mod interconnect {
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::processing::{CTProcessingEnum, CorticalIdentifierProcessing, CorticalTypeProcessing};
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
    #[cfg(feature = "alloc")]
    use crate::basis::cortical_area::{CorticalTypedEnum, CorticalTypedStorageOrGenerator};
    #[cfg(feature = "alloc")]
    use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
    #[cfg(feature = "alloc")]
    use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
    //region CorticalSubType

    /// Cortical SubType for general processing. Each variant is a neuron model (and its quantization)
    /// supported by this cortical subtype
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CSTProcessingInterconnect {
        FeagiAdvanced(NMFeagiAdvancedQuantKind),
        FeagiSimple(NMFeagiSimpleQuantKind),
        FeagiLegacy(NMFeagiLegacyQuantKind),
    }

    impl CorticalSubType for CSTProcessingInterconnect {
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 10, 10, 10, 1>;
        type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperVoxelUnbounded<FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing>;
        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::InnerOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type SubTypeNMEnum<P: NMPayloadTag> = CSTProcessingInterconnectNMEnum<P>;
        type TypeEnum<S: CSTPayloadTag> = CTProcessingEnum<S>;

        fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTProcessingEnum<S> {
            CTProcessingEnum::Interconnect(data)
        }

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Processing(CorticalIdentifierProcessing::Interconnect(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Processing(CorticalIdentifierProcessing::Interconnect(inner))
        }

        fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
            matches!(id, CorticalIdentifier::Processing(CorticalIdentifierProcessing::Interconnect(_)))
        }

        fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
            data: CSTProcessingInterconnectNMEnum<P>,
            mapper: M,
        ) -> CSTProcessingInterconnectNMEnum<Q> {
            match data {
                CSTProcessingInterconnectNMEnum::FeagiAdvanced(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTProcessingInterconnectNMEnum::FeagiSimple(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTProcessingInterconnectNMEnum::FeagiLegacy(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
            data: &CSTProcessingInterconnectNMEnum<P>,
            mapper: M,
        ) -> CSTProcessingInterconnectNMEnum<Q> {
            match data {
                CSTProcessingInterconnectNMEnum::FeagiAdvanced(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTProcessingInterconnectNMEnum::FeagiSimple(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTProcessingInterconnectNMEnum::FeagiLegacy(quant_enum) => CSTProcessingInterconnectNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
            data: &CSTProcessingInterconnectNMEnum<P>,
        ) -> CorticalLayoutContextEnum<FIQ> {
            match data {
                CSTProcessingInterconnectNMEnum::FeagiAdvanced(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTProcessingInterconnectNMEnum::FeagiSimple(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTProcessingInterconnectNMEnum::FeagiLegacy(quant_enum) => quant_enum.get_layout_cortical_context(),
            }
        }

        fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTProcessingInterconnectNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
            match self {
                CSTProcessingInterconnect::FeagiAdvanced(kind) => match kind {
                    NMFeagiAdvancedQuantKind::Standard32Bit(_) => <NMFeagiAdvancedQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTProcessingInterconnect::FeagiSimple(kind) => match kind {
                    NMFeagiSimpleQuantKind::Standard32Bit(_) => <NMFeagiSimpleQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTProcessingInterconnect::FeagiLegacy(kind) => match kind {
                    NMFeagiLegacyQuantKind::Standard32Bit(_) => <NMFeagiLegacyQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
            }
        }

        const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 0;
    }

    impl CorticalTypeProcessing for CSTProcessingInterconnect {}
    
    impl From<CSTProcessingInterconnect> for NMKind {
        fn from(value: CSTProcessingInterconnect) -> Self {
            match value {
                CSTProcessingInterconnect::FeagiAdvanced(m) => NMKind::FeagiAdvanced(m),
                CSTProcessingInterconnect::FeagiSimple(m) => NMKind::FeagiSimple(m),
                CSTProcessingInterconnect::FeagiLegacy(m) => NMKind::FeagiLegacy(m),
            }
        }
    }
    
    //endregion

    //region SubType Neuron Model Enum

    /// Data of neuron model payload tag `P`, for any neuron model / quant the Interconnect subtype
    /// supports
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<P>: Serialize, NMFeagiSimpleQuantEnum<P>: Serialize, NMFeagiLegacyQuantEnum<P>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<P>: Deserialize<'de>, NMFeagiSimpleQuantEnum<P>: Deserialize<'de>, NMFeagiLegacyQuantEnum<P>: Deserialize<'de>"
    ))]
    pub enum CSTProcessingInterconnectNMEnum<P: NMPayloadTag> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<P>),
        FeagiSimple(NMFeagiSimpleQuantEnum<P>),
        FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
    }

    impl<P: NMPayloadTag> CSTProcessingInterconnectNMEnum<P> {
        /// The subtype, with the neuron model / quant of the data held
        pub const fn kind(&self) -> CSTProcessingInterconnect {
            match self {
                Self::FeagiAdvanced(quant_enum) => CSTProcessingInterconnect::FeagiAdvanced(quant_enum.quant_kind()),
                Self::FeagiSimple(quant_enum) => CSTProcessingInterconnect::FeagiSimple(quant_enum.quant_kind()),
                Self::FeagiLegacy(quant_enum) => CSTProcessingInterconnect::FeagiLegacy(quant_enum.quant_kind()),
            }
        }
    }

    impl<P: NMPayloadTag> Clone for CSTProcessingInterconnectNMEnum<P>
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

    impl<P: NMPayloadTag> core::fmt::Debug for CSTProcessingInterconnectNMEnum<P>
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

    impl<P: NMPayloadTag> From<CSTProcessingInterconnectNMEnum<P>> for NMEnum<P> {
        fn from(value: CSTProcessingInterconnectNMEnum<P>) -> Self {
            match value {
                CSTProcessingInterconnectNMEnum::FeagiAdvanced(quant_enum) => NMEnum::FeagiAdvanced(quant_enum),
                CSTProcessingInterconnectNMEnum::FeagiSimple(quant_enum) => NMEnum::FeagiSimple(quant_enum),
                CSTProcessingInterconnectNMEnum::FeagiLegacy(quant_enum) => NMEnum::FeagiLegacy(quant_enum),
            }
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiAdvancedQuantEnum<P>> for CSTProcessingInterconnectNMEnum<P> {
        fn from(value: NMFeagiAdvancedQuantEnum<P>) -> Self {
            CSTProcessingInterconnectNMEnum::FeagiAdvanced(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiSimpleQuantEnum<P>> for CSTProcessingInterconnectNMEnum<P> {
        fn from(value: NMFeagiSimpleQuantEnum<P>) -> Self {
            CSTProcessingInterconnectNMEnum::FeagiSimple(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for CSTProcessingInterconnectNMEnum<P> {
        fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
            CSTProcessingInterconnectNMEnum::FeagiLegacy(value)
        }
    }

    //endregion

    //region Supported Neuron Models

    // Neuron Model: Feagi Advanced
    pub mod feagi_advanced {
        use crate::basis::cortical_area::processing::interconnect::{CSTProcessingInterconnect, CSTProcessingInterconnectNMEnum};
        use crate::basis::cortical_area::{CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::{NMFeagiAdvancedDataCorticalProperties, NMFeagiAdvancedDataCorticalVariance, NMFeagiAdvancedDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTProcessingInterconnect> for NMFeagiAdvancedQuantStandard32Bit {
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

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTProcessingInterconnectNMEnum<P> {
                CSTProcessingInterconnectNMEnum::FeagiAdvanced(<Self as NeuronModel>::wrap::<P>(data))
            }
        }
    }

    // Neuron Model: Feagi Simple
    pub mod feagi_simple {
        use crate::basis::cortical_area::processing::interconnect::{CSTProcessingInterconnect, CSTProcessingInterconnectNMEnum};
        use crate::basis::cortical_area::{CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::{NMFeagiSimpleDataCorticalProperties, NMFeagiSimpleDataCorticalVariance, NMFeagiSimpleDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTProcessingInterconnect> for NMFeagiSimpleQuantStandard32Bit {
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

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTProcessingInterconnectNMEnum<P> {
                CSTProcessingInterconnectNMEnum::FeagiSimple(<Self as NeuronModel>::wrap::<P>(data))
            }
        }
    }

    // Neuron Model: Feagi Legacy
    pub mod feagi_legacy {
        use crate::basis::cortical_area::processing::interconnect::{CSTProcessingInterconnect, CSTProcessingInterconnectNMEnum};
        use crate::basis::cortical_area::{CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use feagi_basis::neurons::CorticalAreaNeuronPotential;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
        use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal};
        use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        impl CorticalSubTypeNM<CSTProcessingInterconnect> for NMFeagiLegacyQuantStandard32Bit {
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
                        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                        homeostat: None,
                    },
                    cortical_internal: Default::default(),
                    cortical_variance: NMFeagiLegacyDataCorticalVariance {
                        firing_threshold_increment_x: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_y: CorticalAreaNeuronPotential::QUANT_ZERO,
                        firing_threshold_increment_z: CorticalAreaNeuronPotential::QUANT_ZERO,
                    },
                    neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ONE)
                }
            }

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTProcessingInterconnectNMEnum<P> {
                CSTProcessingInterconnectNMEnum::FeagiLegacy(<Self as NeuronModel>::wrap::<P>(data))
            }
        }
    }

    //endregion

    //region Checks Of A Stored Interconnect Area

    /// If no stored countdown is NaN. The layout and the neuron count must fit already
    #[cfg(feature = "alloc")]
    pub(crate) fn stored_interconnect_is_possible<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> bool {
        let CorticalTypedEnum::Processing(CTProcessingEnum::Interconnect(model)) = neurogenesis else {
            return true;
        };
        match model {
            CSTProcessingInterconnectNMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(method)) => {
                countdowns_are_numbers::<FIQ, NMFeagiAdvancedQuantStandard32Bit>(method, |neuron| neuron.refractory_countdown.quant_to_f64())
            }
            CSTProcessingInterconnectNMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(method)) => {
                countdowns_are_numbers::<FIQ, NMFeagiSimpleQuantStandard32Bit>(method, |neuron| neuron.refractory_countdown.quant_to_f64())
            }
            CSTProcessingInterconnectNMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(method)) => {
                countdowns_are_numbers::<FIQ, NMFeagiLegacyQuantStandard32Bit>(method, |neuron| neuron.refractory_countdown.quant_to_f64())
            }
        }
    }

    #[cfg(feature = "alloc")]
    fn countdowns_are_numbers<FIQ: FeagiIndexQuantization, NM: NeuronModel>(
        method: &NeurogenesisStorageOrGenerator<FIQ, NM>,
        countdown: fn(&NM::NeuronDataInternal) -> f64,
    ) -> bool {
        let NeurogenesisStorageOrGenerator::Storage(storage) = method else {
            return true;
        };
        let layout = storage.get_neuron_layout();
        (0..layout.get_number_neurons_to_allocate_for().quant_to_usize()).all(|place| {
            let Ok(number) = <FIQ::NeuronIndexCountQuant>::quant_try_from_usize(place) else {
                return false;
            };
            let (neuron, _) = storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::new(number));
            !countdown(&neuron).is_nan()
        })
    }

    //endregion
}

pub mod modulator_driver;

/// The memory area: neurons that remember the patterns their inputs fired in, and fire when a
/// pattern comes again
pub mod memory {
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::processing::{CTProcessingEnum, CorticalIdentifierProcessing, CorticalTypeProcessing};
    use crate::basis::cortical_area::{
        CSTNMMap, CSTNMMapRef, CSTPayloadTag, CorticalAllowedRegions, CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM, CorticalTypedEnum,
        NeuronLayoutGateKeeperLinear, SizedLinearLayoutDefault,
    };
    #[cfg(feature = "alloc")]
    use crate::basis::cortical_area::CorticalTypedStorageOrGenerator;
    use core::num::NonZeroU16;
    #[cfg(feature = "alloc")]
    use std::collections::HashSet;
    #[cfg(feature = "alloc")]
    use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
    use feagi_basis::neurons::CorticalAreaNeuronPotential;
    use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
    #[cfg(feature = "alloc")]
    use feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
    use feagi_connectome::connectome_basis::neuron_layout::linear::NeuronLayoutTagLinear;
    use feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutOf, NeuronLayoutParameters};
    use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMPayloadTag};
    use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{NMFeagiLegacyMemoryQuantEnum, NMFeagiLegacyMemoryQuantKind};
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
        wrapped, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryTrait,
    };
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use serde::{Deserialize, Serialize};

    /// The memory neuron room of an area without a cap, the same as the previous engine shared between all areas.
    pub const MEMORIES_OF_AN_UNCAPPED_AREA: usize = 50_000;

    /// The potentials of a memory area are those of the one quantization it has
    type Potential = CorticalAreaNeuronPotential<f32>;

    const DEFAULT_TEMPORAL_DEPTH: NonZeroU16 = match NonZeroU16::new(1) {
        Some(value) => value,
        None => unreachable!(),
    };
    const DEFAULT_INITIAL_LIFESPAN: wrapped::Period<f32> = wrapped::Period::const_new(9.0);
    const DEFAULT_LIFESPAN_GROWTH: wrapped::Period<f32> = wrapped::Period::const_new(1.0);
    const DEFAULT_LONGTERM_THRESHOLD: wrapped::Period<f32> = wrapped::Period::const_new(100.0);
    const DEFAULT_PATTERN_FIRING_POTENTIAL: f32 = 1.5;
    const DEFAULT_RECALL_THRESHOLD: f32 = 1.0;

    /// Universal properties and memory settings of a new memory area.
    pub fn default_memory_settings() -> (
        NeuronModelUniversalCorticalProperties<NMFeagiLegacyMemoryQuantStandard32Bit>,
        NMFeagiLegacyMemoryDataCorticalProperties<NMFeagiLegacyMemoryQuantStandard32Bit>,
    ) {
        let universal = NeuronModelUniversalCorticalProperties {
            cortical_level_psp: Potential::QUANT_ONE,
            is_psp_uniform: false,
            is_psp_using_neuron_potential: false,
        };
        let properties = NMFeagiLegacyMemoryDataCorticalProperties::new(
            DEFAULT_TEMPORAL_DEPTH,
            DEFAULT_INITIAL_LIFESPAN,
            DEFAULT_LIFESPAN_GROWTH,
            DEFAULT_LONGTERM_THRESHOLD,
            None,
            true,
            Potential::new(DEFAULT_PATTERN_FIRING_POTENTIAL),
            Potential::new(DEFAULT_RECALL_THRESHOLD),
            Potential::QUANT_ZERO,
            wrapped::Period::QUANT_ZERO,
            0,
            wrapped::Period::QUANT_ZERO,
        );
        (universal, properties)
    }

    //region CorticalSubType

    /// Cortical SubType for areas of memory neurons. Each variant is a neuron model (and its
    /// quantization) supported by this cortical subtype
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CSTProcessingMemory {
        FeagiLegacyMemory(NMFeagiLegacyMemoryQuantKind),
    }

    impl CorticalSubType for CSTProcessingMemory {
        type NeuronLayoutTag = NeuronLayoutTagLinear;

        type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedLinearLayoutDefault<FIQ, MEMORIES_OF_AN_UNCAPPED_AREA>;
        type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperLinear<FIQ, Self::NeuronLayoutDefault<FIQ>>;
        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::InnerOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = false;

        type SubTypeNMEnum<P: NMPayloadTag> = CSTProcessingMemoryNMEnum<P>;
        type TypeEnum<S: CSTPayloadTag> = CTProcessingEnum<S>;

        fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTProcessingEnum<S> {
            CTProcessingEnum::Memory(data)
        }

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Processing(CorticalIdentifierProcessing::Memory(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Processing(CorticalIdentifierProcessing::Memory(inner))
        }

        fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
            matches!(id, CorticalIdentifier::Processing(CorticalIdentifierProcessing::Memory(_)))
        }

        fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
            data: CSTProcessingMemoryNMEnum<P>,
            mapper: M,
        ) -> CSTProcessingMemoryNMEnum<Q> {
            match data {
                CSTProcessingMemoryNMEnum::FeagiLegacyMemory(quant_enum) => CSTProcessingMemoryNMEnum::FeagiLegacyMemory(match quant_enum {
                    NMFeagiLegacyMemoryQuantEnum::Standard32Bit(v) => NMFeagiLegacyMemoryQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyMemoryQuantStandard32Bit>(v)),
                }),
            }
        }

        fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
            data: &CSTProcessingMemoryNMEnum<P>,
            mapper: M,
        ) -> CSTProcessingMemoryNMEnum<Q> {
            match data {
                CSTProcessingMemoryNMEnum::FeagiLegacyMemory(quant_enum) => CSTProcessingMemoryNMEnum::FeagiLegacyMemory(match quant_enum {
                    NMFeagiLegacyMemoryQuantEnum::Standard32Bit(v) => {
                        NMFeagiLegacyMemoryQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyMemoryQuantStandard32Bit>(v))
                    }
                }),
            }
        }

        fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
            data: &CSTProcessingMemoryNMEnum<P>,
        ) -> CorticalLayoutContextEnum<FIQ> {
            match data {
                CSTProcessingMemoryNMEnum::FeagiLegacyMemory(quant_enum) => quant_enum.get_layout_cortical_context(),
            }
        }

        fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTProcessingMemoryNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
            match self {
                CSTProcessingMemory::FeagiLegacyMemory(kind) => match kind {
                    NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => {
                        <NMFeagiLegacyMemoryQuantStandard32Bit as CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>()
                    }
                },
            }
        }

        const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 1;
    }

    impl CorticalTypeProcessing for CSTProcessingMemory {}

    impl From<CSTProcessingMemory> for NMKind {
        fn from(value: CSTProcessingMemory) -> Self {
            match value {
                CSTProcessingMemory::FeagiLegacyMemory(m) => NMKind::FeagiLegacyMemory(m),
            }
        }
    }

    //endregion

    //region SubType Neuron Model Enum

    /// Data of neuron model payload tag `P`, for any neuron model / quant the Memory subtype
    /// supports
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiLegacyMemoryQuantEnum<P>: Serialize",
        deserialize = "NMFeagiLegacyMemoryQuantEnum<P>: Deserialize<'de>"
    ))]
    pub enum CSTProcessingMemoryNMEnum<P: NMPayloadTag> {
        FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum<P>),
    }

    impl<P: NMPayloadTag> CSTProcessingMemoryNMEnum<P> {
        /// The subtype, with the neuron model / quant of the data held
        pub const fn kind(&self) -> CSTProcessingMemory {
            match self {
                Self::FeagiLegacyMemory(quant_enum) => CSTProcessingMemory::FeagiLegacyMemory(quant_enum.quant_kind()),
            }
        }
    }

    impl<P: NMPayloadTag> Clone for CSTProcessingMemoryNMEnum<P>
    where
        NMFeagiLegacyMemoryQuantEnum<P>: Clone,
    {
        fn clone(&self) -> Self {
            match self {
                Self::FeagiLegacyMemory(quant_enum) => Self::FeagiLegacyMemory(quant_enum.clone()),
            }
        }
    }

    impl<P: NMPayloadTag> core::fmt::Debug for CSTProcessingMemoryNMEnum<P>
    where
        NMFeagiLegacyMemoryQuantEnum<P>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::FeagiLegacyMemory(quant_enum) => f.debug_tuple("FeagiLegacyMemory").field(quant_enum).finish(),
            }
        }
    }

    impl<P: NMPayloadTag> From<CSTProcessingMemoryNMEnum<P>> for NMEnum<P> {
        fn from(value: CSTProcessingMemoryNMEnum<P>) -> Self {
            match value {
                CSTProcessingMemoryNMEnum::FeagiLegacyMemory(quant_enum) => NMEnum::FeagiLegacyMemory(quant_enum),
            }
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiLegacyMemoryQuantEnum<P>> for CSTProcessingMemoryNMEnum<P> {
        fn from(value: NMFeagiLegacyMemoryQuantEnum<P>) -> Self {
            CSTProcessingMemoryNMEnum::FeagiLegacyMemory(value)
        }
    }

    //endregion

    //region Supported Neuron Models

    impl CorticalSubTypeNM<CSTProcessingMemory> for NMFeagiLegacyMemoryQuantStandard32Bit {
        fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>>() -> Self::NeurogenesisByGenerator<FIQ> {
            let (universal_properties, cortical_properties) = default_memory_settings();
            Self::NeurogenesisByGenerator {
                universal_properties,
                neuron_layout: Def::default_neuron_layout(),
                cortical_properties,
                cortical_internal: Default::default(),
                cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
                neuron_internal: Default::default(),
            }
        }

        fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTProcessingMemoryNMEnum<P> {
            CSTProcessingMemoryNMEnum::FeagiLegacyMemory(<Self as NeuronModel>::wrap::<P>(data))
        }
    }

    //endregion

    //region Checks Of A New Memory Area

    /// Why a memory area can't be added to a genome
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MemoryAreaProblem {
        /// The layout holds no slots
        NoSlots,
        /// The layout holds more slots than a memory area can number
        TooManySlots,
        /// A potential of the area is infinite or not a number
        PotentialNotFinite,
        /// A lifespan, the growth or the long-term threshold isn't a whole number the area can count, or the
        /// lifespan of a new memory or the long-term threshold is 0
        LifespanOutOfRange,
        /// The refractory or the snooze period is not a whole number of bursts of 0 or more
        PeriodNotWhole,
    }

    /// Checks and resets a new memory area: slots 1 to `u32::MAX - 1`, finite potentials, lifespans not 0, lifespans and growth whole and countable,
    /// refractory and snooze whole and at least 0. A generator's counters, learning switch and neuron data reset. Other areas are untouched.
    #[cfg(feature = "alloc")]
    pub(crate) fn prepare_new_memory_area<FIQ: FeagiIndexQuantization>(neurogenesis: &mut CorticalTypedStorageOrGenerator<FIQ>) -> Result<(), MemoryAreaProblem> {
        let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(model)) = neurogenesis else {
            return Ok(());
        };
        // Both are matched in full, so that another model or quantization is checked before it compiles
        match model {
            CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(method)) => {
                prepare_legacy_memory::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(method)
            }
        }
    }

    /// If a stored memory area holds only what saving one can write. The layout and the neuron count must fit already
    #[cfg(feature = "alloc")]
    pub(crate) fn stored_memory_is_possible<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> bool {
        let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(model)) = neurogenesis else {
            return true;
        };
        match model {
            CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(method)) => {
                stored_legacy_memory_is_possible::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(method)
            }
        }
    }

    #[cfg(feature = "alloc")]
    fn stored_legacy_memory_is_possible<FIQ: FeagiIndexQuantization, NM>(method: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> bool
    where
        NM: NMFeagiLegacyMemoryTrait + NeuronModel<NeurogenesisByGenerator<FIQ> = NeurogenesisGeneratorUniformDefault<FIQ, NM>>,
    {
        let NeurogenesisStorageOrGenerator::Storage(storage) = method else {
            return true;
        };
        // A genome's generator is reset when its area is added, so saving only writes a reset start
        let start = storage.to_generator();
        if start.cortical_internal != Default::default() || start.neuron_internal != Default::default() {
            return false;
        }
        let most_bursts = <NM::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64();
        // NaN is in no range
        let is_counted = |bursts: f64| (0.0..=most_bursts).contains(&bursts) && bursts % 1.0 == 0.0;
        // As the periods, whose sum it starts from
        let is_whole = |bursts: f64| bursts.is_finite() && bursts >= 0.0 && bursts % 1.0 == 0.0;
        let layout = storage.get_neuron_layout();
        let mut patterns = HashSet::new();
        (0..layout.get_number_neurons_to_allocate_for().quant_to_usize()).all(|place| {
            let Ok(number) = <FIQ::NeuronIndexCountQuant>::quant_try_from_usize(place) else {
                return false;
            };
            let index = CorticalAreaNeuronLocalIndex::new(number);
            let (neuron, _) = storage.spawn_neuron_data_at(layout, &index);
            let memory = neuron.memory;
            [memory.lifespan, memory.lifespan_growth, memory.initial_lifespan].map(|lifespan| lifespan.quant_to_f64()).into_iter().all(is_counted)
                && is_whole(neuron.refractory_countdown.quant_to_f64())
                && !neuron.charge.quant_to_f64().is_nan()
                // One neuron per pattern
                && (!memory.is_in_use() || patterns.insert(memory.pattern))
        })
    }

    #[cfg(feature = "alloc")]
    fn prepare_legacy_memory<FIQ: FeagiIndexQuantization, NM>(method: &mut NeurogenesisStorageOrGenerator<FIQ, NM>) -> Result<(), MemoryAreaProblem>
    where
        NM: NMFeagiLegacyMemoryTrait + NeuronModel<NeurogenesisByGenerator<FIQ> = NeurogenesisGeneratorUniformDefault<FIQ, NM>>,
    {
        match method {
            NeurogenesisStorageOrGenerator::Storage(storage) => check_memory_area::<FIQ, NM, _>(storage)?,
            NeurogenesisStorageOrGenerator::Generator(generator) => {
                check_memory_area::<FIQ, NM, _>(generator)?;
                generator.cortical_internal = Default::default();
                generator.neuron_internal = Default::default();
            }
        }
        Ok(())
    }

    #[cfg(feature = "alloc")]
    fn check_memory_area<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait, M: NeurogenesisMethod<FIQ, NM>>(
        method: &M,
    ) -> Result<(), MemoryAreaProblem> {
        let slots = method.get_neuron_layout().get_number_neurons_to_allocate_for();
        if slots.is_zero() {
            return Err(MemoryAreaProblem::NoSlots);
        }
        if slots.quant_to_usize() >= u32::MAX as usize {
            return Err(MemoryAreaProblem::TooManySlots);
        }
        let properties = method.get_model_cortical_properties();
        let potentials = [
            method.get_universal_cortical_properties().cortical_level_psp,
            properties.pattern_firing_potential,
            properties.recall_threshold,
            properties.recall_threshold_limit,
        ];
        if potentials.iter().any(|potential| !potential.quant_to_f64().is_finite()) {
            return Err(MemoryAreaProblem::PotentialNotFinite);
        }
        let most_bursts = <NM::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64();
        let [initial, growth, threshold] = [properties.initial_lifespan, properties.lifespan_growth, properties.longterm_threshold]
            .map(|lifespan| lifespan.quant_to_f64());
        // NaN is in no range
        let is_counted = |bursts: f64| (0.0..=most_bursts).contains(&bursts) && bursts % 1.0 == 0.0;
        if initial == 0.0 || threshold == 0.0 || ![initial, growth, threshold].into_iter().all(is_counted) {
            return Err(MemoryAreaProblem::LifespanOutOfRange);
        }
        let periods = [properties.refractory_period, properties.snooze_period].map(|period| period.quant_to_f64());
        if periods
            .iter()
            .any(|period| !(period.is_finite() && *period >= 0.0 && *period % 1.0 == 0.0))
        {
            return Err(MemoryAreaProblem::PeriodNotWhole);
        }
        Ok(())
    }

    //endregion
}

//endregion

//region CorticalIdentifier

#[repr(C, u8)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum CorticalIdentifierProcessing {
    Interconnect(CorticalIdentifierInner<<CSTProcessingInterconnect as CorticalSubType>::InnerCorticalIDEncoder>),
    Memory(CorticalIdentifierInner<<CSTProcessingMemory as CorticalSubType>::InnerCorticalIDEncoder>),
    ModulatorDriver(CorticalIdentifierInner<<CSTProcessingModulatorDriver as CorticalSubType>::InnerCorticalIDEncoder>),
}

impl CorticalIdentifierProcessing {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(crate) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError>
    {
        debug_assert_eq!(bytes[0] % 128, 1);
        Ok(
            match bytes[1] {
                CSTProcessingInterconnect::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierProcessing::Interconnect(inner)
                },
                CSTProcessingMemory::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierProcessing::Memory(inner)
                },
                CSTProcessingModulatorDriver::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierProcessing::ModulatorDriver(inner)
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
            CorticalIdentifierProcessing::Interconnect(inner) => {
                *subtype = CSTProcessingInterconnect::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER;
                inner.copy_to_bytes(inner_bytes);
            }
            CorticalIdentifierProcessing::Memory(inner) => {
                *subtype = CSTProcessingMemory::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER;
                inner.copy_to_bytes(inner_bytes);
            }
            CorticalIdentifierProcessing::ModulatorDriver(inner) => {
                *subtype = CSTProcessingModulatorDriver::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER;
                inner.copy_to_bytes(inner_bytes);
            }
        }
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifierProcessing::Interconnect(inner) => {
                CorticalIdentifierProcessing::Interconnect(inner.reroll_inner(rng))
            }
            CorticalIdentifierProcessing::Memory(inner) => {
                CorticalIdentifierProcessing::Memory(inner.reroll_inner(rng))
            }
            CorticalIdentifierProcessing::ModulatorDriver(inner) => {
                CorticalIdentifierProcessing::ModulatorDriver(inner.reroll_inner(rng))
            }
        }
    }
}

//endregion
