use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierParseError;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::foundation::signal::CSTFoundationSignal;
#[cfg(feature = "alloc")]
use crate::feagi_genome::basis::cortical_area::CSTSpawningRequestTag;
use crate::feagi_genome::basis::cortical_area::{CSTConsume, CSTMap, CSTMapRef, CSTNeurogenesisTag, CSTPayloadTag, CSTRead, CorticalSubType, CorticalTypedEnum};
use serde::{Deserialize, Serialize};
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
#[cfg(feature = "alloc")]
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
//region Cortical Type

pub const CORTICAL_TYPE_FOUNDATION_ID_BYTE: u8 = b'_'; // 95, using this for compatibility reasons

/// These are the core cortical areas of FEAGI, that typically have some unique functionality
/// that are highly specific and possibly integrate with underlying systems. Power has a neuron
/// model of its own. The signal areas (Death, Pain and so on) run the legacy neuron model, and what
/// is unique to them is their fixed ID.
pub trait CorticalTypeFoundation: CorticalSubType<
    NeuronLayoutTag=NeuronLayoutTagVoxel, // Locked to voxel layout
>
{}

//region Data Enums

/// Which subtype of the Foundation cortical type, and the neuron model / quant it is using
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTFoundationKind {
    Power(CSTFoundationPower),
    Signal(CSTFoundationSignal),
}

/// Data of subtype payload tag `S`, for any subtype of the Foundation cortical type
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::Of<CSTFoundationPower>: Serialize, S::Of<CSTFoundationSignal>: Serialize",
    deserialize = "S::Of<CSTFoundationPower>: Deserialize<'de>, S::Of<CSTFoundationSignal>: Deserialize<'de>"
))]
pub enum CTFoundationEnum<S: CSTPayloadTag> {
    Power(S::Of<CSTFoundationPower>),
    Signal(S::Of<CSTFoundationSignal>),
}

//region Cortical Subtype Enum Internal impls

impl<S: CSTPayloadTag> CTFoundationEnum<S> {
    /// Runs `visitor` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, visitor: V) -> V::Out {
        match self {
            Self::Power(data) => visitor.visit::<CSTFoundationPower>(data),
            Self::Signal(data) => visitor.visit::<CSTFoundationSignal>(data),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::Power(data) => consumer.consume::<CSTFoundationPower>(data),
            Self::Signal(data) => consumer.consume::<CSTFoundationSignal>(data),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CTFoundationEnum<T> {
        match self {
            Self::Power(data) => CTFoundationEnum::Power(mapper.map::<CSTFoundationPower>(data)),
            Self::Signal(data) => CTFoundationEnum::Signal(mapper.map::<CSTFoundationSignal>(data)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CTFoundationEnum<T> {
        match self {
            Self::Power(data) => CTFoundationEnum::Power(mapper.map_ref::<CSTFoundationPower>(data)),
            Self::Signal(data) => CTFoundationEnum::Signal(mapper.map_ref::<CSTFoundationSignal>(data)),
        }
    }
}

impl<S: CSTPayloadTag> Clone for CTFoundationEnum<S>
where
    S::Of<CSTFoundationPower>: Clone,
    S::Of<CSTFoundationSignal>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Power(data) => Self::Power(data.clone()),
            Self::Signal(data) => Self::Signal(data.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CTFoundationEnum<S>
where
    S::Of<CSTFoundationPower>: core::fmt::Debug,
    S::Of<CSTFoundationSignal>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Power(data) => f.debug_tuple("Power").field(data).finish(),
            Self::Signal(data) => f.debug_tuple("Signal").field(data).finish(),
        }
    }
}

impl<S: CSTPayloadTag> From<CTFoundationEnum<S>> for CorticalTypedEnum<S> {
    fn from(value: CTFoundationEnum<S>) -> Self {
        CorticalTypedEnum::Foundation(value)
    }
}

//endregion

/// The generator of a cortical area, of any subtype of the Foundation cortical type
pub type CTFoundationGenerator<FIQ> = CTFoundationEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>;

/// The stored neuron data of a cortical area, of any subtype of the Foundation cortical type
#[cfg(feature = "alloc")]
pub type CTFoundationStorage<FIQ> = CTFoundationEnum<CSTNeurogenesisTag<NMNeurogenesisStorageTag<FIQ>>>;

/// The stored neuron data or the generator of a cortical area, of any subtype of the Foundation
/// cortical type
#[cfg(feature = "alloc")]
pub type CTFoundationStorageOrGenerator<FIQ> = CTFoundationEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>;

/// The spawning request of a cortical area, of any subtype of the Foundation cortical type
#[cfg(feature = "alloc")]
pub type CTFoundationSpawningRequest<FIQ> = CTFoundationEnum<CSTSpawningRequestTag<FIQ>>;


//endregion

//endregion

//region Cortical SubTypes

pub mod signal;

/// Fires every burst
pub mod power {
    use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::inner_definitive::{definitive_inner_builder_from_bytes, CorticalIdentifierInnerEncoderDefinitive};
    use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::feagi_genome::basis::cortical_area::foundation::{CTFoundationEnum, CorticalIdentifierFoundation, CorticalTypeFoundation};
    use crate::feagi_genome::basis::cortical_area::{CSTNMMap, CSTNMMapRef, CSTPayloadTag, CorticalAllowedRegions, CorticalSubType, NeuronLayoutGateKeeperVoxelBounded, SizedVoxelLayoutDefault};
    use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::{
        NMExclusivePowerQuantEnum, NMExclusivePowerQuantKind,
    };
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
    use serde::{Deserialize, Serialize};
    use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
    use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
    use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMPayloadTag};
    //region CorticalSubType

    const POWER_INNER_ID: u64 = definitive_inner_builder_from_bytes(*b"___pwr");

    /// Cortical SubType that fires every burst. Each variant is a neuron model (and its quantization)
    /// supported by this cortical subtype
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CSTFoundationPower {
        ExclusivePower(NMExclusivePowerQuantKind),
    }

    impl CorticalSubType for CSTFoundationPower {
        type NeuronLayoutTag = NeuronLayoutTagVoxel;

        /// Power is always exactly a single neuron
        type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 1, 1, 1, 1>;

        #[rustfmt::skip]
        type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperVoxelBounded<
            FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing, // Only allow 1x1x1x1
            1, 1, 1, 1, // min x y z p
            2, 2, 2, 2, // max x y z p
        >;

        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderDefinitive<POWER_INNER_ID>;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::RootOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type SubTypeNMEnum<P: NMPayloadTag> = CSTFoundationPowerNMEnum<P>;
        type TypeEnum<S: CSTPayloadTag> = CTFoundationEnum<S>;

        fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTFoundationEnum<S> {
            CTFoundationEnum::Power(data)
        }

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(inner))
        }

        fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
            matches!(id, CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(_)))
        }

        fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
            data: CSTFoundationPowerNMEnum<P>,
            mapper: M,
        ) -> CSTFoundationPowerNMEnum<Q> {
            match data {
                CSTFoundationPowerNMEnum::ExclusivePower(quant_enum) => CSTFoundationPowerNMEnum::ExclusivePower(match quant_enum {
                    NMExclusivePowerQuantEnum::Float16(v) => NMExclusivePowerQuantEnum::Float16(mapper.map::<NMExclusivePowerQuantFloat16>(v)),
                    NMExclusivePowerQuantEnum::BFloat16(v) => NMExclusivePowerQuantEnum::BFloat16(mapper.map::<NMExclusivePowerQuantBFloat16>(v)),
                    NMExclusivePowerQuantEnum::Float32(v) => NMExclusivePowerQuantEnum::Float32(mapper.map::<NMExclusivePowerQuantFloat32>(v)),
                    NMExclusivePowerQuantEnum::Float64(v) => NMExclusivePowerQuantEnum::Float64(mapper.map::<NMExclusivePowerQuantFloat64>(v)),
                }),
            }
        }

        fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
            data: &CSTFoundationPowerNMEnum<P>,
            mapper: M,
        ) -> CSTFoundationPowerNMEnum<Q> {
            match data {
                CSTFoundationPowerNMEnum::ExclusivePower(quant_enum) => CSTFoundationPowerNMEnum::ExclusivePower(match quant_enum {
                    NMExclusivePowerQuantEnum::Float16(v) => NMExclusivePowerQuantEnum::Float16(mapper.map_ref::<NMExclusivePowerQuantFloat16>(v)),
                    NMExclusivePowerQuantEnum::BFloat16(v) => NMExclusivePowerQuantEnum::BFloat16(mapper.map_ref::<NMExclusivePowerQuantBFloat16>(v)),
                    NMExclusivePowerQuantEnum::Float32(v) => NMExclusivePowerQuantEnum::Float32(mapper.map_ref::<NMExclusivePowerQuantFloat32>(v)),
                    NMExclusivePowerQuantEnum::Float64(v) => NMExclusivePowerQuantEnum::Float64(mapper.map_ref::<NMExclusivePowerQuantFloat64>(v)),
                }),
            }
        }

        fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
            data: &CSTFoundationPowerNMEnum<P>,
        ) -> CorticalLayoutContextEnum<FIQ> {
            match data {
                CSTFoundationPowerNMEnum::ExclusivePower(quant_enum) => quant_enum.get_layout_cortical_context(),
            }
        }

        fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTFoundationPowerNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
            match self {
                CSTFoundationPower::ExclusivePower(kind) => match kind {
                    NMExclusivePowerQuantKind::Float16(_) => <NMExclusivePowerQuantFloat16 as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                    NMExclusivePowerQuantKind::BFloat16(_) => <NMExclusivePowerQuantBFloat16 as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                    NMExclusivePowerQuantKind::Float32(_) => <NMExclusivePowerQuantFloat32 as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                    NMExclusivePowerQuantKind::Float64(_) => <NMExclusivePowerQuantFloat64 as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>(),
                },
            }
        }

        const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = b'_';
    }

    impl CorticalTypeFoundation for CSTFoundationPower {}
    

    impl From<CSTFoundationPower> for NMKind {
        fn from(value: CSTFoundationPower) -> Self {
            match value {
                CSTFoundationPower::ExclusivePower(m) => NMKind::ExclusivePower(m),
            }
        }
    }
    


    //endregion

    //region SubType Neuron Model Enum

    /// Data of neuron model payload tag `P`, for any neuron model / quant the Power subtype supports
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMExclusivePowerQuantEnum<P>: Serialize",
        deserialize = "NMExclusivePowerQuantEnum<P>: Deserialize<'de>"
    ))]
    pub enum CSTFoundationPowerNMEnum<P: NMPayloadTag> {
        ExclusivePower(NMExclusivePowerQuantEnum<P>),
    }

    impl<P: NMPayloadTag> CSTFoundationPowerNMEnum<P> {
        /// The subtype, with the neuron model / quant of the data held
        pub const fn kind(&self) -> CSTFoundationPower {
            match self {
                Self::ExclusivePower(quant_enum) => CSTFoundationPower::ExclusivePower(quant_enum.quant_kind()),
            }
        }
    }

    impl<P: NMPayloadTag> Clone for CSTFoundationPowerNMEnum<P>
    where
        NMExclusivePowerQuantEnum<P>: Clone,
    {
        fn clone(&self) -> Self {
            match self {
                Self::ExclusivePower(quant_enum) => Self::ExclusivePower(quant_enum.clone()),
            }
        }
    }

    impl<P: NMPayloadTag> core::fmt::Debug for CSTFoundationPowerNMEnum<P>
    where
        NMExclusivePowerQuantEnum<P>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::ExclusivePower(quant_enum) => f.debug_tuple("ExclusivePower").field(quant_enum).finish(),
            }
        }
    }

    impl<P: NMPayloadTag> From<CSTFoundationPowerNMEnum<P>> for NMEnum<P> {
        fn from(value: CSTFoundationPowerNMEnum<P>) -> Self {
            match value {
                CSTFoundationPowerNMEnum::ExclusivePower(quant_enum) => NMEnum::ExclusivePower(quant_enum),
            }
        }
    }

    impl<P: NMPayloadTag> From<NMExclusivePowerQuantEnum<P>> for CSTFoundationPowerNMEnum<P> {
        fn from(value: NMExclusivePowerQuantEnum<P>) -> Self {
            CSTFoundationPowerNMEnum::ExclusivePower(value)
        }
    }

    //endregion

    //region Supported Neuron Models

    // Neuron Model: Exclusive Power
    pub mod exclusive_power {
        use crate::feagi_genome::basis::cortical_area::foundation::power::{CSTFoundationPower, CSTFoundationPowerNMEnum};
        use crate::feagi_genome::basis::cortical_area::{CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
        use crate::basis::neurons::CorticalAreaNeuronPotential;
        use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
        use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
        use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
        use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
        use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
        use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
        use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::{
            NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
            NMExclusivePowerDataNeuronInternal,
        };
        use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
        use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;

        // TODO quick here for now, but we should make a better version later that is generic
        /// Supports a quantization of Exclusive Power under the Power subtype. Every quantization
        /// has the same defaults
        macro_rules! support_exclusive_power_quant {
            ($quant:ty) => {
                impl CorticalSubTypeNM<CSTFoundationPower> for $quant {
                    fn spawn_neurogenesis_generator<
                        FIQ: FeagiIndexQuantization,
                        Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
                    >() -> Self::NeurogenesisByGenerator<FIQ> {
                        Self::NeurogenesisByGenerator {
                            universal_properties: NeuronModelUniversalCorticalProperties {
                                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                                is_psp_uniform: false,
                                is_psp_using_neuron_potential: false,
                            },
                            neuron_layout: Def::default_neuron_layout(),
                            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
                        }
                    }

                    fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTFoundationPowerNMEnum<P> {
                        CSTFoundationPowerNMEnum::ExclusivePower(<Self as NeuronModel>::wrap::<P>(data))
                    }
                }
            };
        }

        support_exclusive_power_quant!(NMExclusivePowerQuantFloat16);
        support_exclusive_power_quant!(NMExclusivePowerQuantBFloat16);
        support_exclusive_power_quant!(NMExclusivePowerQuantFloat32);
        support_exclusive_power_quant!(NMExclusivePowerQuantFloat64);
    }

    //endregion
}

//endregion

//region CorticalIdentifier

#[repr(C, u8)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::feagi_genome) enum CorticalIdentifierFoundation {
    Power(CorticalIdentifierInner<<CSTFoundationPower as CorticalSubType>::InnerCorticalIDEncoder>) = 0,
    Signal(CorticalIdentifierInner<<CSTFoundationSignal as CorticalSubType>::InnerCorticalIDEncoder>) = 1,
}

impl CorticalIdentifierFoundation {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(super) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError> {
        debug_assert_eq!(bytes[0] % 128, CORTICAL_TYPE_FOUNDATION_ID_BYTE % 128);

        // TODO hack for now because BV requires all core IDs to share the second byte currently. This must be commented out soon

        match &bytes {
            b"___power" => {
                let inner = CorticalIdentifierInner::try_new_from_bytes(*b"___pwr")?;;
                Ok(CorticalIdentifierFoundation::Power(inner))
            }
            // The legacy ID of a signal area is its inner bytes after two `_`
            [_, b'_', inner @ ..] => Ok(CorticalIdentifierFoundation::Signal(CorticalIdentifierInner::try_new_from_bytes(*inner)?)),
            _ => Err(CorticalIdentifierParseError::InvalidCorticalSubtype(bytes[1]))
        }

        /*
        Ok(match bytes[1] {
            CSTFoundationPower::CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER => {
                let [_, _, last_six @ ..] = bytes;

                let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                CorticalIdentifierFoundation::Power(inner)
            }
            err => return Err(CorticalIdentifierParseError::InvalidCorticalSubtype(err)),
        })

         */
    }

    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(super) fn write_to_cortical_identifier_bytes(&self, bytes: &mut [u8; 8]) {

        // TODO hack for now because BV requires all core IDs to share the second byte currently. This must be commented out soon

        match self {
            CorticalIdentifierFoundation::Power(inner) => {
                *bytes = *b"___power";
            }
            CorticalIdentifierFoundation::Signal(inner) => {
                let [_, subtype, inner_bytes @ ..] = bytes;
                *subtype = b'_';
                inner.copy_to_bytes(inner_bytes);
            }
        }

        /*
        let [_, subtype, inner_bytes @ ..] = bytes;
        match self {
            CorticalIdentifierFoundation::Power(inner) => {
                *subtype = 0;
                inner.copy_to_bytes(inner_bytes);
            }
        }

         */
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifierFoundation::Power(inner) => CorticalIdentifierFoundation::Power(inner.reroll_inner(rng)),
            CorticalIdentifierFoundation::Signal(inner) => CorticalIdentifierFoundation::Signal(inner.reroll_inner(rng)),
        }
    }
}

//endregion
