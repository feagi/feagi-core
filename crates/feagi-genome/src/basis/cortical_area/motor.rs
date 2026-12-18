use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierParseError;
use crate::basis::cortical_area::motor::binary_emitter::CSTMotorBinaryEmitter;
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::CSTSpawningRequestTag;
use crate::basis::cortical_area::{CSTConsume, CSTMap, CSTMapRef, CSTNeurogenesisTag, CSTPayloadTag, CSTRead, CorticalSubType, CorticalTypedEnum};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
// TODO this is very noisy in this file, yes, but these will be migrated to macros eventually

//region Cortical Type

pub const CORTICAL_TYPE_MOTOR_ID_BYTE: u8 = 3;

/// Cortical areas that output to actuators
pub trait CorticalTypeMotor: CorticalSubType<
    InnerCorticalIDEncoder=CorticalIdentifierInnerEncoderRandom
    // Not locked to any specific layout
>
{}

//region Data Enums

/// Which subtype of the Motor cortical type, and the neuron model / quant it is using
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTMotorKind {
    BinaryEmitter(CSTMotorBinaryEmitter),
}


/// Data of subtype payload tag `S`, for any subtype of the Motor cortical type
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::Of<CSTMotorBinaryEmitter>: Serialize",
    deserialize = "S::Of<CSTMotorBinaryEmitter>: Deserialize<'de>"
))]
pub enum CTMotorEnum<S: CSTPayloadTag> {
    BinaryEmitter(S::Of<CSTMotorBinaryEmitter>),
}

//region Cortical Subtype Enum Internal impls

impl<S: CSTPayloadTag> CTMotorEnum<S> {
    /// Runs `visitor` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, visitor: V) -> V::Out {
        match self {
            Self::BinaryEmitter(data) => visitor.visit::<CSTMotorBinaryEmitter>(data),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::BinaryEmitter(data) => consumer.consume::<CSTMotorBinaryEmitter>(data),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CTMotorEnum<T> {
        match self {
            Self::BinaryEmitter(data) => CTMotorEnum::BinaryEmitter(mapper.map::<CSTMotorBinaryEmitter>(data)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CTMotorEnum<T> {
        match self {
            Self::BinaryEmitter(data) => CTMotorEnum::BinaryEmitter(mapper.map_ref::<CSTMotorBinaryEmitter>(data)),
        }
    }
}

impl<S: CSTPayloadTag> Clone for CTMotorEnum<S>
where
    S::Of<CSTMotorBinaryEmitter>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::BinaryEmitter(data) => Self::BinaryEmitter(data.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CTMotorEnum<S>
where
    S::Of<CSTMotorBinaryEmitter>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::BinaryEmitter(data) => f.debug_tuple("BinaryEmitter").field(data).finish(),
        }
    }
}

impl<S: CSTPayloadTag> From<CTMotorEnum<S>> for CorticalTypedEnum<S> {
    fn from(value: CTMotorEnum<S>) -> Self {
        CorticalTypedEnum::Motor(value)
    }
}

//endregion

/// The generator of a cortical area, of any subtype of the Motor cortical type
pub type CTMotorGenerator<FIQ> = CTMotorEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>;

/// The stored neuron data of a cortical area, of any subtype of the Motor cortical type
#[cfg(feature = "alloc")]
pub type CTMotorStorage<FIQ> = CTMotorEnum<CSTNeurogenesisTag<NMNeurogenesisStorageTag<FIQ>>>;

/// The stored neuron data or the generator of a cortical area, of any subtype of the Motor
/// cortical type
#[cfg(feature = "alloc")]
pub type CTMotorStorageOrGenerator<FIQ> = CTMotorEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>;

/// The spawning request of a cortical area, of any subtype of the Motor cortical type
#[cfg(feature = "alloc")]
pub type CTMotorSpawningRequest<FIQ> = CTMotorEnum<CSTSpawningRequestTag<FIQ>>;

//endregion


//endregion

//region Cortical SubTypes

/// Cortical subtype that emits binary output
pub mod binary_emitter {
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::motor::{CTMotorEnum, CorticalIdentifierMotor, CorticalTypeMotor};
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

    /// Cortical SubType that emits binary output. Each variant is a neuron model (and its quantization)
    /// supported by this cortical subtype
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CSTMotorBinaryEmitter {
        FeagiAdvanced(NMFeagiAdvancedQuantKind),
        FeagiSimple(NMFeagiSimpleQuantKind),
        FeagiLegacy(NMFeagiLegacyQuantKind),
    }

    impl CorticalSubType for CSTMotorBinaryEmitter {
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 10, 10, 10, 1>;
        type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperVoxelUnbounded<FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing>;
        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::InnerOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type SubTypeNMEnum<P: NMPayloadTag> = CSTMotorBinaryEmitterNMEnum<P>;
        type TypeEnum<S: CSTPayloadTag> = CTMotorEnum<S>;

        fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTMotorEnum<S> {
            CTMotorEnum::BinaryEmitter(data)
        }

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Motor(CorticalIdentifierMotor::BinaryEmitter(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Motor(CorticalIdentifierMotor::BinaryEmitter(inner))
        }

        fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
            matches!(id, CorticalIdentifier::Motor(CorticalIdentifierMotor::BinaryEmitter(_)))
        }

        fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
            data: CSTMotorBinaryEmitterNMEnum<P>,
            mapper: M,
        ) -> CSTMotorBinaryEmitterNMEnum<Q> {
            match data {
                CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTMotorBinaryEmitterNMEnum::FeagiSimple(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTMotorBinaryEmitterNMEnum::FeagiLegacy(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
            data: &CSTMotorBinaryEmitterNMEnum<P>,
            mapper: M,
        ) -> CSTMotorBinaryEmitterNMEnum<Q> {
            match data {
                CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(match quant_enum {
                    NMFeagiAdvancedQuantEnum::Standard32Bit(v) => NMFeagiAdvancedQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiAdvancedQuantStandard32Bit>(v)),
                }),
                CSTMotorBinaryEmitterNMEnum::FeagiSimple(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiSimple(match quant_enum {
                    NMFeagiSimpleQuantEnum::Standard32Bit(v) => NMFeagiSimpleQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiSimpleQuantStandard32Bit>(v)),
                }),
                CSTMotorBinaryEmitterNMEnum::FeagiLegacy(quant_enum) => CSTMotorBinaryEmitterNMEnum::FeagiLegacy(match quant_enum {
                    NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyQuantStandard32Bit>(v)),
                }),
            }
        }

        fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
            data: &CSTMotorBinaryEmitterNMEnum<P>,
        ) -> CorticalLayoutContextEnum<FIQ> {
            match data {
                CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTMotorBinaryEmitterNMEnum::FeagiSimple(quant_enum) => quant_enum.get_layout_cortical_context(),
                CSTMotorBinaryEmitterNMEnum::FeagiLegacy(quant_enum) => quant_enum.get_layout_cortical_context(),
            }
        }

        fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTMotorBinaryEmitterNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
            match self {
                CSTMotorBinaryEmitter::FeagiAdvanced(kind) => match kind {
                    NMFeagiAdvancedQuantKind::Standard32Bit(_) => <NMFeagiAdvancedQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTMotorBinaryEmitter::FeagiSimple(kind) => match kind {
                    NMFeagiSimpleQuantKind::Standard32Bit(_) => <NMFeagiSimpleQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
                CSTMotorBinaryEmitter::FeagiLegacy(kind) => match kind {
                    NMFeagiLegacyQuantKind::Standard32Bit(_) => <NMFeagiLegacyQuantStandard32Bit as crate::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
            }
        }

        const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 0;
    }

    impl CorticalTypeMotor for CSTMotorBinaryEmitter {}
    
    impl From<CSTMotorBinaryEmitter> for NMKind {
        fn from(value: CSTMotorBinaryEmitter) -> Self {
            match value {
                CSTMotorBinaryEmitter::FeagiAdvanced(m) => NMKind::FeagiAdvanced(m),
                CSTMotorBinaryEmitter::FeagiSimple(m) => NMKind::FeagiSimple(m),
                CSTMotorBinaryEmitter::FeagiLegacy(m) => NMKind::FeagiLegacy(m),
            }
        }
    }
    
    //endregion

    //region SubType Neuron Model Enum

    /// Data of neuron model payload tag `P`, for any neuron model / quant the BinaryEmitter subtype
    /// supports
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<P>: Serialize, NMFeagiSimpleQuantEnum<P>: Serialize, NMFeagiLegacyQuantEnum<P>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<P>: Deserialize<'de>, NMFeagiSimpleQuantEnum<P>: Deserialize<'de>, NMFeagiLegacyQuantEnum<P>: Deserialize<'de>"
    ))]
    pub enum CSTMotorBinaryEmitterNMEnum<P: NMPayloadTag> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<P>),
        FeagiSimple(NMFeagiSimpleQuantEnum<P>),
        FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
    }

    impl<P: NMPayloadTag> CSTMotorBinaryEmitterNMEnum<P> {
        /// The subtype, with the neuron model / quant of the data held
        pub const fn kind(&self) -> CSTMotorBinaryEmitter {
            match self {
                Self::FeagiAdvanced(quant_enum) => CSTMotorBinaryEmitter::FeagiAdvanced(quant_enum.quant_kind()),
                Self::FeagiSimple(quant_enum) => CSTMotorBinaryEmitter::FeagiSimple(quant_enum.quant_kind()),
                Self::FeagiLegacy(quant_enum) => CSTMotorBinaryEmitter::FeagiLegacy(quant_enum.quant_kind()),
            }
        }
    }

    impl<P: NMPayloadTag> Clone for CSTMotorBinaryEmitterNMEnum<P>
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

    impl<P: NMPayloadTag> core::fmt::Debug for CSTMotorBinaryEmitterNMEnum<P>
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

    impl<P: NMPayloadTag> From<CSTMotorBinaryEmitterNMEnum<P>> for NMEnum<P> {
        fn from(value: CSTMotorBinaryEmitterNMEnum<P>) -> Self {
            match value {
                CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(quant_enum) => NMEnum::FeagiAdvanced(quant_enum),
                CSTMotorBinaryEmitterNMEnum::FeagiSimple(quant_enum) => NMEnum::FeagiSimple(quant_enum),
                CSTMotorBinaryEmitterNMEnum::FeagiLegacy(quant_enum) => NMEnum::FeagiLegacy(quant_enum),
            }
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiAdvancedQuantEnum<P>> for CSTMotorBinaryEmitterNMEnum<P> {
        fn from(value: NMFeagiAdvancedQuantEnum<P>) -> Self {
            CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiSimpleQuantEnum<P>> for CSTMotorBinaryEmitterNMEnum<P> {
        fn from(value: NMFeagiSimpleQuantEnum<P>) -> Self {
            CSTMotorBinaryEmitterNMEnum::FeagiSimple(value)
        }
    }

    impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for CSTMotorBinaryEmitterNMEnum<P> {
        fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
            CSTMotorBinaryEmitterNMEnum::FeagiLegacy(value)
        }
    }

    //endregion

    //region Supported Neuron Models

    // Neuron Model: Feagi Advanced
    pub mod feagi_advanced {
        use crate::basis::cortical_area::motor::binary_emitter::{CSTMotorBinaryEmitter, CSTMotorBinaryEmitterNMEnum};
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

        impl CorticalSubTypeNM<CSTMotorBinaryEmitter> for NMFeagiAdvancedQuantStandard32Bit {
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

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTMotorBinaryEmitterNMEnum<P> {
                CSTMotorBinaryEmitterNMEnum::FeagiAdvanced(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTMotorBinaryEmitter>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTMotorBinaryEmitter as CorticalSubType>::NeuronLayoutDefault<FIQ>,
                >()
                .neuron_internal
            }
        }
    }

    // Neuron Model: Feagi Simple
    pub mod feagi_simple {
        use crate::basis::cortical_area::motor::binary_emitter::{CSTMotorBinaryEmitter, CSTMotorBinaryEmitterNMEnum};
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

        impl CorticalSubTypeNM<CSTMotorBinaryEmitter> for NMFeagiSimpleQuantStandard32Bit {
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

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTMotorBinaryEmitterNMEnum<P> {
                CSTMotorBinaryEmitterNMEnum::FeagiSimple(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTMotorBinaryEmitter>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTMotorBinaryEmitter as CorticalSubType>::NeuronLayoutDefault<FIQ>,
                >()
                .neuron_internal
            }
        }
    }

    // Neuron Model: Feagi Legacy
    pub mod feagi_legacy {
        use crate::basis::cortical_area::motor::binary_emitter::{CSTMotorBinaryEmitter, CSTMotorBinaryEmitterNMEnum};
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

        impl CorticalSubTypeNM<CSTMotorBinaryEmitter> for NMFeagiLegacyQuantStandard32Bit {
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

            fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTMotorBinaryEmitterNMEnum<P> {
                CSTMotorBinaryEmitterNMEnum::FeagiLegacy(<Self as NeuronModel>::wrap::<P>(data))
            }

            /// Storage is converted using this cortical subtype's default neuron internal data
            #[cfg(feature = "alloc")]
            fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
                <Self as CorticalSubTypeNM<CSTMotorBinaryEmitter>>::spawn_neurogenesis_generator::<
                    FIQ,
                    <CSTMotorBinaryEmitter as CorticalSubType>::NeuronLayoutDefault<FIQ>,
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
pub enum CorticalIdentifierMotor {
    BinaryEmitter(CorticalIdentifierInner<<CSTMotorBinaryEmitter as CorticalSubType>::InnerCorticalIDEncoder>)
}

impl CorticalIdentifierMotor {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(crate) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError>
    {
        debug_assert_eq!(bytes[0] % 128, 3);
        Ok(
            match bytes[1] {
                0 => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierMotor::BinaryEmitter(inner)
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
            CorticalIdentifierMotor::BinaryEmitter(inner) => {
                *subtype = 0;
                inner.copy_to_bytes(inner_bytes);
            }
        }
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifierMotor::BinaryEmitter(inner) => {
                CorticalIdentifierMotor::BinaryEmitter(inner.reroll_inner(rng))
            }
        }
    }
}

//endregion
