//! The area a modulator made to be its driver: one neuron that fires in every burst its input reaches its threshold. A subtype of its own,
//! so that the ID says that it belongs to a modulator, and so that it may be in the root region. It is added and deleted with its modulator

use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
use crate::basis::cortical_area::processing::{CTProcessingEnum, CorticalIdentifierProcessing, CorticalTypeProcessing};
use crate::basis::cortical_area::{
    CSTNMMap, CSTNMMapRef, CSTPayloadTag, CorticalAllowedRegions, CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM,
    NeuronLayoutGateKeeperVoxelBounded, SizedVoxelLayoutDefault,
};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutOf};
use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMPayloadTag};
use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::{NMFeagiLegacyQuantEnum, NMFeagiLegacyQuantKind};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};

//region CorticalSubType

/// Cortical SubType for the area a modulator made to be its driver. Each variant is a neuron model (and its
/// quantization) supported by this cortical subtype
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CSTProcessingModulatorDriver {
    FeagiLegacy(NMFeagiLegacyQuantKind),
}

impl CorticalSubType for CSTProcessingModulatorDriver {
    type NeuronLayoutTag = NeuronLayoutTagVoxel;

    type NeuronLayoutDefault<FIQ: FeagiIndexQuantization> = SizedVoxelLayoutDefault<FIQ, SpatialIndexerWriterIncrementing, 1, 1, 1, 1>;
    type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization> =
        NeuronLayoutGateKeeperVoxelBounded<FIQ, Self::NeuronLayoutDefault<FIQ>, SpatialIndexerWriterIncrementing, 1, 1, 1, 1, 2, 2, 2, 2>;
    type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
    const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::RootOrInner;
    const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = false;

    type SubTypeNMEnum<P: NMPayloadTag> = CSTProcessingModulatorDriverNMEnum<P>;
    type TypeEnum<S: CSTPayloadTag> = CTProcessingEnum<S>;

    fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> CTProcessingEnum<S> {
        CTProcessingEnum::ModulatorDriver(data)
    }

    fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
        CorticalIdentifier::Processing(CorticalIdentifierProcessing::ModulatorDriver(inner))
    }

    fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
        FauxCorticalIdentifier::Processing(CorticalIdentifierProcessing::ModulatorDriver(inner))
    }

    fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool {
        matches!(id, CorticalIdentifier::Processing(CorticalIdentifierProcessing::ModulatorDriver(_)))
    }

    fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
        data: CSTProcessingModulatorDriverNMEnum<P>,
        mapper: M,
    ) -> CSTProcessingModulatorDriverNMEnum<Q> {
        match data {
            CSTProcessingModulatorDriverNMEnum::FeagiLegacy(quant_enum) => CSTProcessingModulatorDriverNMEnum::FeagiLegacy(match quant_enum {
                NMFeagiLegacyQuantEnum::Standard32Bit(v) => NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map::<NMFeagiLegacyQuantStandard32Bit>(v)),
            }),
        }
    }

    fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
        data: &CSTProcessingModulatorDriverNMEnum<P>,
        mapper: M,
    ) -> CSTProcessingModulatorDriverNMEnum<Q> {
        match data {
            CSTProcessingModulatorDriverNMEnum::FeagiLegacy(quant_enum) => CSTProcessingModulatorDriverNMEnum::FeagiLegacy(match quant_enum {
                NMFeagiLegacyQuantEnum::Standard32Bit(v) => {
                    NMFeagiLegacyQuantEnum::Standard32Bit(mapper.map_ref::<NMFeagiLegacyQuantStandard32Bit>(v))
                }
            }),
        }
    }

    fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        data: &CSTProcessingModulatorDriverNMEnum<P>,
    ) -> CorticalLayoutContextEnum<FIQ> {
        match data {
            CSTProcessingModulatorDriverNMEnum::FeagiLegacy(quant_enum) => quant_enum.get_layout_cortical_context(),
        }
    }

    fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> CSTProcessingModulatorDriverNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        match self {
            CSTProcessingModulatorDriver::FeagiLegacy(kind) => match kind {
                NMFeagiLegacyQuantKind::Standard32Bit(_) => {
                    <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<Self>>::spawn_neurogenesis_generator_wrapped::<
                        FIQ,
                        Self::NeuronLayoutDefault<FIQ>,
                    >()
                }
            },
        }
    }

    const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8 = 2;
}

impl CorticalTypeProcessing for CSTProcessingModulatorDriver {}

impl From<CSTProcessingModulatorDriver> for NMKind {
    fn from(value: CSTProcessingModulatorDriver) -> Self {
        match value {
            CSTProcessingModulatorDriver::FeagiLegacy(m) => NMKind::FeagiLegacy(m),
        }
    }
}

//endregion

//region SubType Neuron Model Enum

/// Data of neuron model payload tag `P`, for any neuron model / quant the modulator driver subtype
/// supports
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "NMFeagiLegacyQuantEnum<P>: Serialize",
    deserialize = "NMFeagiLegacyQuantEnum<P>: Deserialize<'de>"
))]
pub enum CSTProcessingModulatorDriverNMEnum<P: NMPayloadTag> {
    FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
}

impl<P: NMPayloadTag> CSTProcessingModulatorDriverNMEnum<P> {
    /// The subtype, with the neuron model / quant of the data held
    pub const fn kind(&self) -> CSTProcessingModulatorDriver {
        match self {
            Self::FeagiLegacy(quant_enum) => CSTProcessingModulatorDriver::FeagiLegacy(quant_enum.quant_kind()),
        }
    }
}

impl<P: NMPayloadTag> Clone for CSTProcessingModulatorDriverNMEnum<P>
where
    NMFeagiLegacyQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::FeagiLegacy(quant_enum) => Self::FeagiLegacy(quant_enum.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for CSTProcessingModulatorDriverNMEnum<P>
where
    NMFeagiLegacyQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FeagiLegacy(quant_enum) => f.debug_tuple("FeagiLegacy").field(quant_enum).finish(),
        }
    }
}

impl<P: NMPayloadTag> From<CSTProcessingModulatorDriverNMEnum<P>> for NMEnum<P> {
    fn from(value: CSTProcessingModulatorDriverNMEnum<P>) -> Self {
        match value {
            CSTProcessingModulatorDriverNMEnum::FeagiLegacy(quant_enum) => NMEnum::FeagiLegacy(quant_enum),
        }
    }
}

impl<P: NMPayloadTag> From<NMFeagiLegacyQuantEnum<P>> for CSTProcessingModulatorDriverNMEnum<P> {
    fn from(value: NMFeagiLegacyQuantEnum<P>) -> Self {
        CSTProcessingModulatorDriverNMEnum::FeagiLegacy(value)
    }
}

//endregion

//region Supported Neuron Models

impl CorticalSubTypeNM<CSTProcessingModulatorDriver> for NMFeagiLegacyQuantStandard32Bit {
    /// Threshold 1, no leak, no rest, no limit, and it keeps no charge
    fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>>(
    ) -> Self::NeurogenesisByGenerator<FIQ> {
        let (zero, one) = (CorticalAreaNeuronPotential::QUANT_ZERO, CorticalAreaNeuronPotential::QUANT_ONE);
        Self::NeurogenesisByGenerator {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: one,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: Def::default_neuron_layout(),
            cortical_properties: NMFeagiLegacyDataCorticalProperties {
                refractory_period: Period::QUANT_ZERO,
                firing_threshold: one,
                leak_coefficient: zero,
                leak_variability: zero,
                postsynaptic_current: zero,
                postsynaptic_current_max: zero,
                degeneration: zero,
                firing_threshold_limit: zero,
                excitability: one,
                consecutive_fire_count_max: 0,
                snooze_period: Period::QUANT_ZERO,
                is_accumulating_charge: false,
                constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                homeostat: None,
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal {
                refractory_countdown: Period::QUANT_ZERO,
            },
        }
    }

    fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CSTProcessingModulatorDriverNMEnum<P> {
        CSTProcessingModulatorDriverNMEnum::FeagiLegacy(<Self as NeuronModel>::wrap::<P>(data))
    }

    /// Storage is converted using this cortical subtype's default neuron internal data
    fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self> {
        <Self as CorticalSubTypeNM<CSTProcessingModulatorDriver>>::spawn_neurogenesis_generator::<
            FIQ,
            <CSTProcessingModulatorDriver as CorticalSubType>::NeuronLayoutDefault<FIQ>,
        >()
        .neuron_internal
    }
}

//endregion
