//! The core areas that stand for a signal of the brain: Death, Fatigue, Pain, Pleasure, Fear and Hope.
//! Each is one ordinary neuron. It fires from its input alone, and the core does nothing when it fires.
//! Which signal an area stands for is in its ID only

use crate::basis::cortical_area::cortical_identifiers::inner::inner_core_signal::CorticalIdentifierInnerEncoderCoreSignal;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
use crate::basis::cortical_area::foundation::{CTFoundationEnum, CorticalIdentifierFoundation, CorticalTypeFoundation};
use crate::basis::cortical_area::{
    CSTNMMap, CSTNMMapRef, CSTPayloadTag, CorticalAllowedRegions, CorticalSubType, CorticalSubTypeNM, NeuronLayoutGateKeeperVoxelBounded,
    SizedVoxelLayoutDefault,
};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMPayloadTag};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::{NMFeagiLegacyQuantEnum, NMFeagiLegacyQuantKind};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};

pub use crate::basis::cortical_area::cortical_identifiers::inner::inner_core_signal::CoreSignal;

//region CorticalSubType

/// Cortical SubType of the core areas that stand for a signal. Each variant is a neuron model (and
/// its quantization) supported by this cortical subtype
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CSTFoundationSignal {
    FeagiLegacy(NMFeagiLegacyQuantKind),
}

impl CorticalSubType for CSTFoundationSignal {
    type NeuronLayoutTag = NeuronLayoutTagVoxel;

    /// A signal is always exactly a single neuron
    type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 1, 1, 1, 1>;

    #[rustfmt::skip]
    type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> = NeuronLayoutGateKeeperVoxelBounded<
        FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing, // Only allow 1x1x1x1
        1, 1, 1, 1, // min x y z p
        2, 2, 2, 2, // max x y z p
    >;

    type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderCoreSignal;
    const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::RootOnly;
    const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

    type SubTypeNMEnum<P: NMPayloadTag> = CSTFoundationSignalNMEnum<P>;
    type TypeEnum<S: CSTPayloadTag> = CTFoundationEnum<S>;

    fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTFoundationEnum<S> {
        CTFoundationEnum::Signal(data)
    }

    fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
        CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Signal(inner))
    }

    fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
        FauxCorticalIdentifier::Foundation(CorticalIdentifierFoundation::Signal(inner))
    }

    fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
        matches!(id, CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Signal(_)))
    }

    fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
        data: CSTFoundationSignalNMEnum<P>,
        mapper: M,
    ) -> CSTFoundationSignalNMEnum<Q> {
        match data {
            CSTFoundationSignalNMEnum::FeagiLegacy(quant_enum) => CSTFoundationSignalNMEnum::FeagiLegacy(match quant_enum {
                NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyQuantStandard32Bit>(v)),
            }),
        }
    }

    fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
        data: &CSTFoundationSignalNMEnum<P>,
        mapper: M,
    ) -> CSTFoundationSignalNMEnum<Q> {
        match data {
            CSTFoundationSignalNMEnum::FeagiLegacy(quant_enum) => CSTFoundationSignalNMEnum::FeagiLegacy(match quant_enum {
                NMFeagiLegacyQuantEnum::Standard32Bit(v) => {
                    NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyQuantStandard32Bit>(v))
                }
            }),
        }
    }

    fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        data: &CSTFoundationSignalNMEnum<P>,
    ) -> CorticalLayoutContextEnum<FIQ> {
        match data {
            CSTFoundationSignalNMEnum::FeagiLegacy(quant_enum) => quant_enum.get_layout_cortical_context(),
        }
    }

    fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTFoundationSignalNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        match self {
            CSTFoundationSignal::FeagiLegacy(kind) => match kind {
                NMFeagiLegacyQuantKind::Standard32Bit(_) => {
                    <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<
                        FIQ,
                        Self::NeuronLayoutDefault<FIQ>,
                    >()
                }
            },
        }
    }

    /// Not in the ID yet: every core ID has `_` as its second byte for now, see
    /// `CorticalIdentifierFoundation::try_from_cortical_identifier_bytes`
    const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 1;
}

impl CorticalTypeFoundation for CSTFoundationSignal {}

impl From<CSTFoundationSignal> for NMKind {
    fn from(value: CSTFoundationSignal) -> Self {
        match value {
            CSTFoundationSignal::FeagiLegacy(m) => NMKind::FeagiLegacy(m),
        }
    }
}

//endregion

//region SubType Neuron Model Enum

/// Data of neuron model payload tag `P`, for any neuron model / quant the Signal subtype supports
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "NMFeagiLegacyQuantEnum<P>: Serialize",
    deserialize = "NMFeagiLegacyQuantEnum<P>: Deserialize<'de>"
))]
pub enum CSTFoundationSignalNMEnum<P: NMPayloadTag> {
    FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
}

impl<P: NMPayloadTag> CSTFoundationSignalNMEnum<P> {
    /// The subtype, with the neuron model / quant of the data held
    pub const fn kind(&self) -> CSTFoundationSignal {
        match self {
            Self::FeagiLegacy(quant_enum) => CSTFoundationSignal::FeagiLegacy(quant_enum.quant_kind()),
        }
    }
}

impl<P: NMPayloadTag> Clone for CSTFoundationSignalNMEnum<P>
where
    NMFeagiLegacyQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::FeagiLegacy(quant_enum) => Self::FeagiLegacy(quant_enum.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for CSTFoundationSignalNMEnum<P>
where
    NMFeagiLegacyQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FeagiLegacy(quant_enum) => f.debug_tuple("FeagiLegacy").field(quant_enum).finish(),
        }
    }
}

impl<P: NMPayloadTag> From<CSTFoundationSignalNMEnum<P>> for NMEnum<P> {
    fn from(value: CSTFoundationSignalNMEnum<P>) -> Self {
        match value {
            CSTFoundationSignalNMEnum::FeagiLegacy(quant_enum) => NMEnum::FeagiLegacy(quant_enum),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for CSTFoundationSignalNMEnum<P> {
    fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
        CSTFoundationSignalNMEnum::FeagiLegacy(value)
    }
}

//endregion

//region Supported Neuron Models

// Neuron Model: Feagi Legacy
pub mod feagi_legacy {
    use crate::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CSTFoundationSignalNMEnum};
    #[cfg(feature = "alloc")]
    use crate::basis::cortical_area::CorticalSubType;
    use crate::basis::cortical_area::{CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
    use feagi_basis::neurons::CorticalAreaNeuronPotential;
    use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutOf;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
    use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
    use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
        NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
    };
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

    /// The same defaults as an Interconnect area, but no refractory period: a signal that is given in neighbouring bursts fires in each of them
    impl CorticalSubTypeNM<CSTFoundationSignal> for NMFeagiLegacyQuantStandard32Bit {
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
                cortical_properties: NMFeagiLegacyDataCorticalProperties {
                    refractory_period: Period::QUANT_ZERO,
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
                    refractory_countdown: Period::QUANT_ZERO,
                },
            }
        }

        fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTFoundationSignalNMEnum<P> {
            CSTFoundationSignalNMEnum::FeagiLegacy(<Self as NeuronModel>::wrap::<P>(data))
        }

        /// Storage is converted using this cortical subtype's default neuron internal data
        #[cfg(feature = "alloc")]
        fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
            <Self as CorticalSubTypeNM<CSTFoundationSignal>>::spawn_neurogenesis_generator::<
                FIQ,
                <CSTFoundationSignal as CorticalSubType>::NeuronLayoutDefault<FIQ>,
            >()
            .neuron_internal
        }
    }
}

//endregion
