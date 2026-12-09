use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::basis::cortical_area::foundation::power::{CTFoundationPower, CTFoundationPowerNMEnumGenerator};
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::foundation::power::{CTFoundationPowerNMEnumStorage, CTFoundationPowerNMEnumStorageOrGenerator};
use crate::basis::cortical_area::{CorticalType, CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutTagVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use feagi_connectome::connectome_models::neuron_models::models::NMNeurogenesisStorageOrGeneratorTag;
use crate::basis::cortical_area::spawning::{CorticalTypeSpawningRequest};
// TODO this is very noisy in this file, yes, but these will be migrated to macros eventually

//region Cortical Subtypes

/// These are the core cortical areas of FEAGI, that typically have some unique functionality
/// that are highly specific and possibly integrate with underlying systems. This Cortical Type
/// is unique in that pretty much every subtype has a specific single neuron model for it.
pub trait CorticalTypeFoundation: CorticalType<
    NeuronLayout=NeuronLayoutTagVoxel, // Locked to voxel layout
    InnerCorticalIDEncoder=CorticalIdentifierInnerEncoderRandom
>
{}

/// Fires every burst
pub mod power {
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::foundation::{CorticalIdentifierFoundation, CorticalTypeFoundation};
    use crate::basis::cortical_area::{CorticalAllowedRegions, CorticalType};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::from_storage::NeurogenesisByStorage;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::NeurogenesisStorageOrGenerator;
    use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::{NeuronLayoutRestrictorVoxelBound, NeuronLayoutTagVoxel};
    use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::{
        NMExclusivePowerQuantKind, NMExclusivePowerQuantEnum,
    };
    use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::NMExclusivePowerDataNeuronInternal;
    use feagi_connectome::connectome_models::neuron_models::models::kind::NMKind;
    use feagi_connectome::connectome_models::neuron_models::models::{NeuronModelExtension, NMEnum, NMNeurogenesisGeneratorTag};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_models::neuron_models::models::{NMNeurogenesisStorageTag, NMNeurogenesisStorageOrGeneratorTag};
    use serde::{Deserialize, Serialize};

    //region CorticalType

    /// Cortical Type that fires every burst. Each variant is a neuron model (and its quantization)
    /// supported by this cortical type
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CTFoundationPower {
        ExclusivePower(NMExclusivePowerQuantKind),
    }

    impl From<CTFoundationPower> for NMKind {
        fn from(value: CTFoundationPower) -> Self {
            match value {
                CTFoundationPower::ExclusivePower(m) => NMKind::ExclusivePower(m),
            }
        }
    }

    impl CorticalType for CTFoundationPower {
        type NeuronLayout = NeuronLayoutTagVoxel;

        #[rustfmt::skip]
        type NeuronLayoutRestrictor<FIQ: FeagiIndexQuantization> = NeuronLayoutRestrictorVoxelBound<
            FIQ, // Only allow 1x1x1x1
            1, 1, 1, 1, // min x y z d
            2, 2, 2, 2, // max x y z d
        >;

        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::RootOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type NeuronModelNeurogenesisGeneratorEnum<FIQ: FeagiIndexQuantization> = CTFoundationPowerNMEnumGenerator<FIQ>;

        type NeuronModelNeurogenesisStorageEnum<FIQ: FeagiIndexQuantization> = CTFoundationPowerNMEnumStorage<FIQ>;
        #[cfg(feature = "alloc")]
        type NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ: FeagiIndexQuantization> = CTFoundationPowerNMEnumStorageOrGenerator<FIQ>;

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(inner))
        }

        #[cfg(feature = "alloc")]
        fn copy_storage_or_generator_as_generator<FIQ: FeagiIndexQuantization>(
            sog: &Self::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>,
        ) -> Self::NeuronModelNeurogenesisGeneratorEnum<FIQ> {
            match sog {
                CTFoundationPowerNMEnumStorageOrGenerator::ExclusivePower(a) => match a {
                    NMExclusivePowerQuantEnum::Float16(b) => {
                        CTFoundationPowerNM::copy_generator_from_storage_or_generator_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::BFloat16(b) => {
                        CTFoundationPowerNM::copy_generator_from_storage_or_generator_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::Float32(b) => {
                        CTFoundationPowerNM::copy_generator_from_storage_or_generator_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::Float64(b) => {
                        CTFoundationPowerNM::copy_generator_from_storage_or_generator_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                },
            }
        }

        #[cfg(feature = "alloc")]
        fn copy_storage_as_generator<FIQ: FeagiIndexQuantization>(
            storage: &Self::NeuronModelNeurogenesisStorageEnum<FIQ>,
        ) -> Self::NeuronModelNeurogenesisGeneratorEnum<FIQ> {
            match storage {
                CTFoundationPowerNMEnumStorage::ExclusivePower(a) => match a {
                    NMExclusivePowerQuantEnum::Float16(b) => {
                        CTFoundationPowerNM::spawn_neurogenesis_generator_from_storage_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::BFloat16(b) => {
                        CTFoundationPowerNM::spawn_neurogenesis_generator_from_storage_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::Float32(b) => {
                        CTFoundationPowerNM::spawn_neurogenesis_generator_from_storage_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                    NMExclusivePowerQuantEnum::Float64(b) => {
                        CTFoundationPowerNM::spawn_neurogenesis_generator_from_storage_wrapped(b, NMExclusivePowerDataNeuronInternal::new())
                    }
                },
            }
        }
    }

    impl CorticalTypeFoundation for CTFoundationPower {}

    //endregion

    //region NeuronModel

    /// The NMs / Quants allowed for this Cortical Type
    pub trait CTFoundationPowerNM: NeuronModelExtension {
        /// Spawns the generator precursor, effectively the default parameters for creating a cortical area
        fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>>(
        ) -> Self::NeurogenesisByGenerator<FIQ>;

        //region Default Impls
        /// [`Self::spawn_neurogenesis_generator`], wrapped in this cortical type's enum
        fn spawn_neurogenesis_generator_wrapped<
            FIQ: FeagiIndexQuantization,
            Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
        >() -> CTFoundationPowerNMEnumGenerator<FIQ>
        where
            Self: NeuronModelExtension<QuantEnum<NMNeurogenesisGeneratorTag<FIQ>> = NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>>,
        {
            let generator = Self::spawn_neurogenesis_generator::<FIQ, Res>();
            CTFoundationPowerNMEnumGenerator::ExclusivePower(Self::wrap::<NMNeurogenesisGeneratorTag<FIQ>>(generator))
        }

        /// [`NeurogenesisByStorage::to_generator`], wrapped in this cortical type's enum
        #[cfg(feature = "alloc")]
        fn spawn_neurogenesis_generator_from_storage_wrapped<FIQ: FeagiIndexQuantization>(
            storage: &NeurogenesisByStorage<FIQ, Self>,
            other_data: NeurogenesisOtherDataForStorageOf<FIQ, Self>,
        ) -> CTFoundationPowerNMEnumGenerator<FIQ>
        where
            Self: NeuronModelExtension<QuantEnum<NMNeurogenesisGeneratorTag<FIQ>> = NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>>,
        {
            let generator = storage.to_generator(other_data);
            CTFoundationPowerNMEnumGenerator::ExclusivePower(Self::wrap::<NMNeurogenesisGeneratorTag<FIQ>>(generator))
        }

        /// [`NeurogenesisStorageOrGenerator::copy_as_generator`], wrapped in this cortical type's enum
        #[cfg(feature = "alloc")]
        fn copy_generator_from_storage_or_generator_wrapped<FIQ: FeagiIndexQuantization>(
            storage_or_generator: &NeurogenesisStorageOrGenerator<FIQ, Self>,
            other_data: NeurogenesisOtherDataForStorageOf<FIQ, Self>,
        ) -> CTFoundationPowerNMEnumGenerator<FIQ>
        where
            Self: NeuronModelExtension<QuantEnum<NMNeurogenesisGeneratorTag<FIQ>> = NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>>,
        {
            let generator = storage_or_generator.copy_as_generator(other_data);
            CTFoundationPowerNMEnumGenerator::ExclusivePower(Self::wrap::<NMNeurogenesisGeneratorTag<FIQ>>(generator))
        }

        //endregion
    }

    // Neuron Model: Exclusive Power
    pub mod exclusive_power {
        use crate::basis::cortical_area::foundation::power::CTFoundationPowerNM;
        use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
        use feagi_connectome::connectome_basis::neuron_model::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_model::neurogenesis::by_generator::NeurogenesisByGenerator;
        use feagi_connectome::connectome_basis::neuron_model::neurogenesis::from_storage::NeurogenesisByStorage;
        use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor};
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
        use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
        use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
        use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
        use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::{
            NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
            NMExclusivePowerDataNeuronInternal,
        };

        /// Default dimensions to use for this cortical type. Power is always exactly a single neuron
        const DEFAULT_DIMENSIONS: [usize; 4] = [1, 1, 1, 1]; // TODO direct const of DimensionalCorticalAreaDimensions

        impl CTFoundationPowerNM for NMExclusivePowerQuantFloat16 {
            fn spawn_neurogenesis_generator<
                FIQ: FeagiIndexQuantization,
                Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
            >() -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
                    cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                    cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                    cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                    neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
                }
            }
        }

        impl CTFoundationPowerNM for NMExclusivePowerQuantBFloat16 {
            fn spawn_neurogenesis_generator<
                FIQ: FeagiIndexQuantization,
                Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
            >() -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
                    cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                    cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                    cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                    neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
                }
            }
        }

        impl CTFoundationPowerNM for NMExclusivePowerQuantFloat32 {
            fn spawn_neurogenesis_generator<
                FIQ: FeagiIndexQuantization,
                Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
            >() -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
                    cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                    cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                    cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                    neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
                }
            }
        }

        impl CTFoundationPowerNM for NMExclusivePowerQuantFloat64 {
            fn spawn_neurogenesis_generator<
                FIQ: FeagiIndexQuantization,
                Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
            >() -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
                    cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                    cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                    cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                    neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
                }
            }
        }
    }

    //endregion

    //region CT Power Other Enums

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Serialize",
        deserialize = "NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTFoundationPowerNMEnumGenerator<FIQ: FeagiIndexQuantization> {
        ExclusivePower(NMExclusivePowerQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>),
    }

    impl<FIQ: FeagiIndexQuantization> From<CTFoundationPowerNMEnumGenerator<FIQ>> for NMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        fn from(value: CTFoundationPowerNMEnumGenerator<FIQ>) -> Self {
            match value {
                CTFoundationPowerNMEnumGenerator::ExclusivePower(v) => NMEnum::ExclusivePower(v),
            }
        }
    }

    impl<FIQ: FeagiIndexQuantization> From<CTFoundationPowerNMEnumGenerator<FIQ>> for CTFoundationPowerNMEnumStorageOrGenerator<FIQ> {
        fn from(value: CTFoundationPowerNMEnumGenerator<FIQ>) -> Self {
            match value {
                CTFoundationPowerNMEnumGenerator::ExclusivePower(v) => {
                    let v: NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> = v.into();
                    CTFoundationPowerNMEnumStorageOrGenerator::ExclusivePower(v)
                },
            }
        }
    }

    #[cfg(feature = "alloc")]
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMExclusivePowerQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Serialize",
        deserialize = "NMExclusivePowerQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTFoundationPowerNMEnumStorage<FIQ: FeagiIndexQuantization> {
        ExclusivePower(NMExclusivePowerQuantEnum<NMNeurogenesisStorageTag<FIQ>>),
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTFoundationPowerNMEnumStorage<FIQ>> for NMEnum<NMNeurogenesisStorageTag<FIQ>> {
        fn from(value: CTFoundationPowerNMEnumStorage<FIQ>) -> Self {
            match value {
                CTFoundationPowerNMEnumStorage::ExclusivePower(v) => {NMEnum::ExclusivePower(v)}
            }
        }
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTFoundationPowerNMEnumStorage<FIQ>> for CTFoundationPowerNMEnumStorageOrGenerator<FIQ> {
        fn from(value: CTFoundationPowerNMEnumStorage<FIQ>) -> Self {
            match value {
                CTFoundationPowerNMEnumStorage::ExclusivePower(v) => {
                    let v: NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> = v.into();
                    CTFoundationPowerNMEnumStorageOrGenerator::ExclusivePower(v)
                }
            }
        }
    }

    #[cfg(feature = "alloc")]
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Serialize",
        deserialize = "NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTFoundationPowerNMEnumStorageOrGenerator<FIQ: FeagiIndexQuantization> {
        ExclusivePower(NMExclusivePowerQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>),
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTFoundationPowerNMEnumStorageOrGenerator<FIQ>> for NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        fn from(value: CTFoundationPowerNMEnumStorageOrGenerator<FIQ>) -> Self {
            match value {
                CTFoundationPowerNMEnumStorageOrGenerator::ExclusivePower(sog) => NMEnum::ExclusivePower(sog),
            }
        }
    }

    //endregion
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTFoundationSubtypedKind {
    Power(CTFoundationPower),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(
    serialize = "CTFoundationPowerNMEnumGenerator<FIQ>: Serialize",
    deserialize = "CTFoundationPowerNMEnumGenerator<FIQ>: Deserialize<'de>"
))]
pub enum CTFoundationSubtypedGenerator<FIQ: FeagiIndexQuantization> {
    Power(CTFoundationPowerNMEnumGenerator<FIQ>),
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(
    serialize = "CTFoundationPowerNMEnumStorage<FIQ>: Serialize",
    deserialize = "CTFoundationPowerNMEnumStorage<FIQ>: Deserialize<'de>"
))]
pub enum CTFoundationSubtypedStorage<FIQ: FeagiIndexQuantization> {
    Power(CTFoundationPowerNMEnumStorage<FIQ>),
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CTFoundationSubtypedStorage<FIQ> {
    /// Copy out the neurogenesis method as a generator, converting it from storage
    pub fn copy_neurogenesis_as_generator(&self) -> CTFoundationSubtypedGenerator<FIQ> {
        match &self {
            CTFoundationSubtypedStorage::Power(v) => CTFoundationSubtypedGenerator::Power(CTFoundationPower::copy_storage_as_generator(v)),
        }
    }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(
    serialize = "CTFoundationPowerNMEnumStorageOrGenerator<FIQ>: Serialize",
    deserialize = "CTFoundationPowerNMEnumStorageOrGenerator<FIQ>: Deserialize<'de>"
))]
pub enum CTFoundationSubtypedStorageOrGenerator<FIQ: FeagiIndexQuantization> {
    Power(CTFoundationPowerNMEnumStorageOrGenerator<FIQ>),
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CTFoundationSubtypedStorageOrGenerator<FIQ> {
    /// Copy out the neurogenesis method as a generator, converting it if needed
    pub fn copy_neurogenesis_as_generator(&self) -> CTFoundationSubtypedGenerator<FIQ> {
        match &self {
            CTFoundationSubtypedStorageOrGenerator::Power(v) => CTFoundationSubtypedGenerator::Power(CTFoundationPower::copy_storage_or_generator_as_generator(v)),
        }
    }
}


#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum CTFoundationSubtypedSpawningRequest<FIQ: FeagiIndexQuantization> {
    Power(CorticalTypeSpawningRequest<FIQ, CTFoundationPower>),
}

impl<FIQ: FeagiIndexQuantization> CTFoundationSubtypedSpawningRequest<FIQ> {
    /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
    pub fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        match &self {
            CTFoundationSubtypedSpawningRequest::Power(v) => {
                v.roll_valid_cortical_identifier(rng)
            }
        }
    }

    /// Copy out the neurogenesis method as a generator, converting it if needed
    pub fn copy_neurogenesis_as_generator(&self) -> CTFoundationSubtypedGenerator<FIQ> {
        match &self {
            CTFoundationSubtypedSpawningRequest::Power(v) => { CTFoundationSubtypedGenerator::Power(v.copy_neurogenesis_as_generator()) }
        }
    }

    /// Export whatever form of neurogenesis was in this request without conversion
    pub fn export_internal_neurogenesis(self) -> CTFoundationSubtypedStorageOrGenerator<FIQ> {
        match self {
            CTFoundationSubtypedSpawningRequest::Power(v) => { CTFoundationSubtypedStorageOrGenerator::Power(v.neurogenesis) }
        }
    }
}




//endregion

//region CorticalIdentifier

#[repr(C, u8)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CorticalIdentifierFoundation {
    Power(CorticalIdentifierInner<<CTFoundationPower as CorticalType>::InnerCorticalIDEncoder>) = 0,
}

impl CorticalIdentifierFoundation {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(crate) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError> {
        debug_assert_eq!(bytes[0] % 128, 0);
        Ok(match bytes[1] {
            0 => {
                // Power
                let [_, _, last_six @ ..] = bytes;

                let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                CorticalIdentifierFoundation::Power(inner)
            }
            err => return Err(CorticalIdentifierParseError::InvalidCorticalSubtype(err)),
        })
    }

    /// Given the first byte is already written, write the following bytes
    pub(crate) fn write_to_cortical_identifier_bytes(&self, bytes: &mut [u8; 8]) {
        let [_, subtype, inner_bytes @ ..] = bytes;
        match self {
            CorticalIdentifierFoundation::Power(inner) => {
                *subtype = 0;
                inner.copy_to_bytes(inner_bytes);
            }
        }
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifierFoundation::Power(inner) => CorticalIdentifierFoundation::Power(inner.reroll_inner(rng)),
        }
    }
}

//endregion
