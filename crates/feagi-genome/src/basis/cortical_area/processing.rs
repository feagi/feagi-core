use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::basis::cortical_area::processing::interconnect::{CTProcessingInterconnect, CTProcessingInterconnectNMEnumGenerator};
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::processing::interconnect::{CTProcessingInterconnectNMEnumStorage, CTProcessingInterconnectNMEnumStorageOrGenerator};
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::CorticalType;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::spawning::{CorticalTypeSpawningRequest};

//region Cortical Subtypes

/// Cortical areas for general processing, typically between inputs and outputs
pub trait CorticalTypeProcessing: CorticalType<
    InnerCorticalIDEncoder=CorticalIdentifierInnerEncoderRandom
    // Not locked to any specific layout
>
{}

/// The most common cortical type for general processing between inputs and outputs
pub mod interconnect {
    use crate::basis::cortical_area::processing::CorticalTypeProcessing;
    use crate::basis::cortical_area::{CorticalAllowedRegions, CorticalType};
    use feagi_connectome::connectome_basis::neuron_model::neuron_layout::voxel::{NeuronLayoutRestrictorVoxelUnbound, NeuronLayoutTagVoxel};
    use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor};
    use feagi_connectome::connectome_basis::neuron_model::NeuronModel;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::quantizations::{NMFeagiAdvancedQuantKind, NMFeagiAdvancedQuantEnum};
    use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::quantizations::{NMFeagiSimpleQuantKind, NMFeagiSimpleQuantEnum};
    use feagi_connectome::connectome_models::neuron_models::models::kind::NMKind;
    use feagi_connectome::connectome_models::neuron_models::models::{NMEnum, NMNeurogenesisGeneratorTag};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_models::neuron_models::models::{NMNeurogenesisStorageTag, NMNeurogenesisStorageOrGeneratorTag};
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::NeurogenesisStorageOrGenerator;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_basis::neuron_model::neurogenesis::from_storage::NeurogenesisByStorage;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
    #[cfg(feature = "alloc")]
    use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
    use serde::{Deserialize, Serialize};
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, FauxCorticalIdentifier};
    use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
    use crate::basis::cortical_area::cortical_identifiers::inner::inner_random::CorticalIdentifierInnerEncoderRandom;
    use crate::basis::cortical_area::processing::CorticalIdentifierProcessing;
    //region CorticalType

    /// Cortical Type for general processing. Each variant is a neuron model (and its quantization)
    /// supported by this cortical type
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum CTProcessingInterconnect {
        FeagiAdvanced(NMFeagiAdvancedQuantKind),
        FeagiSimple(NMFeagiSimpleQuantKind),
    }

    impl From<CTProcessingInterconnect> for NMKind {
        fn from(value: CTProcessingInterconnect) -> Self {
            match value {
                CTProcessingInterconnect::FeagiAdvanced(m) => NMKind::FeagiAdvanced(m),
                CTProcessingInterconnect::FeagiSimple(m) => NMKind::FeagiSimple(m),
            }
        }
    }

    impl CorticalType for CTProcessingInterconnect {
        type NeuronLayout = NeuronLayoutTagVoxel;

        type NeuronLayoutRestrictor<FIQ: FeagiIndexQuantization> = NeuronLayoutRestrictorVoxelUnbound<FIQ>;
        type InnerCorticalIDEncoder = CorticalIdentifierInnerEncoderRandom;
        const ALLOWED_REGIONS: CorticalAllowedRegions = CorticalAllowedRegions::InnerOnly;
        const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool = true;

        type NeuronModelNeurogenesisGeneratorEnum<FIQ: FeagiIndexQuantization> = CTProcessingInterconnectNMEnumGenerator<FIQ>;
        type NeuronModelNeurogenesisStorageEnum<FIQ: FeagiIndexQuantization> = CTProcessingInterconnectNMEnumStorage<FIQ>;
        #[cfg(feature = "alloc")]
        type NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ: FeagiIndexQuantization> = CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>;

        fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier {
            CorticalIdentifier::Processing(CorticalIdentifierProcessing::Interconnect(inner))
        }

        fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier {
            FauxCorticalIdentifier::Processing(CorticalIdentifierProcessing::Interconnect(inner))
        }

        /// Storage is converted using this cortical type's default neuron internal data
        #[cfg(feature = "alloc")]
        fn copy_storage_or_generator_as_generator<FIQ: FeagiIndexQuantization>(neurogenesis_model_enum: &Self::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>) -> Self::NeuronModelNeurogenesisGeneratorEnum<FIQ> {
            match neurogenesis_model_enum {
                CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiAdvanced(quant_enum) => {
                    match quant_enum {
                        NMFeagiAdvancedQuantEnum::Standard32Bit(storage_or_generator) => {
                            let defaults = NMFeagiAdvancedQuantStandard32Bit::spawn_neurogenesis_generator::<FIQ, Self::NeuronLayoutRestrictor<FIQ>>();
                            NMFeagiAdvancedQuantStandard32Bit::copy_generator_from_storage_or_generator_wrapped(storage_or_generator, defaults.neuron_internal)
                        }
                    }
                }
                CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiSimple(quant_enum) => {
                    match quant_enum {
                        NMFeagiSimpleQuantEnum::Standard32Bit(storage_or_generator) => {
                            let defaults = NMFeagiSimpleQuantStandard32Bit::spawn_neurogenesis_generator::<FIQ, Self::NeuronLayoutRestrictor<FIQ>>();
                            NMFeagiSimpleQuantStandard32Bit::copy_generator_from_storage_or_generator_wrapped(storage_or_generator, defaults.neuron_internal)
                        }
                    }
                }
            }
        }

        #[cfg(feature = "alloc")]
        fn copy_storage_as_generator<FIQ: FeagiIndexQuantization>(storage_model_enum: &Self::NeuronModelNeurogenesisStorageEnum<FIQ>) -> Self::NeuronModelNeurogenesisGeneratorEnum<FIQ> {
            match storage_model_enum {
                CTProcessingInterconnectNMEnumStorage::FeagiAdvanced(quant_enum) => {
                    match quant_enum {
                        NMFeagiAdvancedQuantEnum::Standard32Bit(storage) => {
                            let defaults = NMFeagiAdvancedQuantStandard32Bit::spawn_neurogenesis_generator::<FIQ, Self::NeuronLayoutRestrictor<FIQ>>();
                            NMFeagiAdvancedQuantStandard32Bit::spawn_neurogenesis_generator_from_storage_wrapped(storage, defaults.neuron_internal)
                        }
                    }
                }
                CTProcessingInterconnectNMEnumStorage::FeagiSimple(quant_enum) => {
                    match quant_enum {
                        NMFeagiSimpleQuantEnum::Standard32Bit(storage) => {
                            let defaults = NMFeagiSimpleQuantStandard32Bit::spawn_neurogenesis_generator::<FIQ, Self::NeuronLayoutRestrictor<FIQ>>();
                            NMFeagiSimpleQuantStandard32Bit::spawn_neurogenesis_generator_from_storage_wrapped(storage, defaults.neuron_internal)
                        }
                    }
                }
            }
        }
    }

    impl CorticalTypeProcessing for CTProcessingInterconnect {}

    //endregion

    //region NeuronModel

    /// The NMs / Quants allowed for this Cortical Type
    pub trait CTProcessingInterconnectNM: NeuronModel
    {
        /// Spawns the generator, effectively the default parameters for creating a cortical area
        fn spawn_neurogenesis_generator<
            FIQ: FeagiIndexQuantization,
            Res: NeuronLayoutRestrictor<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>
        >() -> Self::NeurogenesisByGenerator<FIQ>;

        /// Wraps a generator of this neuron model in this cortical type's enum. Per model, since
        /// each neuron model is a different variant
        fn wrap_generator<FIQ: FeagiIndexQuantization>(
            generator: Self::NeurogenesisByGenerator<FIQ>
        ) -> CTProcessingInterconnectNMEnumGenerator<FIQ>;

        //region Default Impls

        /// [`Self::spawn_neurogenesis_generator`], wrapped in this cortical type's enum
        fn spawn_neurogenesis_generator_wrapped<
            FIQ: FeagiIndexQuantization,
            Res: NeuronLayoutRestrictor<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>
        >() -> CTProcessingInterconnectNMEnumGenerator<FIQ> {
            Self::wrap_generator(Self::spawn_neurogenesis_generator::<FIQ, Res>())
        }

        /// [`NeurogenesisByStorage::to_generator`], wrapped in this cortical type's enum
        #[cfg(feature = "alloc")]
        fn spawn_neurogenesis_generator_from_storage_wrapped<
            FIQ: FeagiIndexQuantization,
        >(
            storage: &NeurogenesisByStorage<FIQ, Self>,
            other_data: NeurogenesisOtherDataForStorageOf<FIQ, Self>,
        ) -> CTProcessingInterconnectNMEnumGenerator<FIQ> {
            Self::wrap_generator(storage.to_generator(other_data))
        }

        /// [`NeurogenesisStorageOrGenerator::copy_as_generator`], wrapped in this cortical type's enum
        #[cfg(feature = "alloc")]
        fn copy_generator_from_storage_or_generator_wrapped<
            FIQ: FeagiIndexQuantization
        >(
            storage_or_generator: &NeurogenesisStorageOrGenerator<FIQ, Self>,
            other_data: NeurogenesisOtherDataForStorageOf<FIQ, Self>,
        ) -> CTProcessingInterconnectNMEnumGenerator<FIQ> {
            Self::wrap_generator(storage_or_generator.copy_as_generator(other_data))
        }

        //endregion
    }

    /// Default dimensions to use for this cortical type
    const DEFAULT_DIMENSIONS: [usize; 4] = [10, 10, 10, 1]; // TODO direct const of DimensionalCorticalAreaDimensions

    // Neuron Model: Feagi Advanced
    pub mod feagi_advanced {
        use crate::basis::cortical_area::processing::interconnect::{CTProcessingInterconnectNM, CTProcessingInterconnectNMEnumGenerator, DEFAULT_DIMENSIONS};
        use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
        use feagi_connectome::connectome_basis::neuron_model::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor};
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::wrapped::Period;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::{NMFeagiAdvancedDataCorticalProperties, NMFeagiAdvancedDataCorticalVariance, NMFeagiAdvancedDataNeuronInternal};

        impl CTProcessingInterconnectNM for NMFeagiAdvancedQuantStandard32Bit {
            fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Res: NeuronLayoutRestrictor<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>>()
                -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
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

            fn wrap_generator<FIQ: FeagiIndexQuantization>(generator: Self::NeurogenesisByGenerator<FIQ>)
                -> CTProcessingInterconnectNMEnumGenerator<FIQ> {
                CTProcessingInterconnectNMEnumGenerator::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(generator))
            }
        }
    }

    // Neuron Model: Feagi Simple
    pub mod feagi_simple {
        use crate::basis::cortical_area::processing::interconnect::{CTProcessingInterconnectNM, CTProcessingInterconnectNMEnumGenerator, DEFAULT_DIMENSIONS};
        use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
        use feagi_connectome::connectome_basis::neuron_model::model_data::NeuronModelUniversalCorticalProperties;
        use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor};
        use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::wrapped::Period;
        use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::{NMFeagiSimpleDataCorticalProperties, NMFeagiSimpleDataCorticalVariance, NMFeagiSimpleDataNeuronInternal};

        impl CTProcessingInterconnectNM for NMFeagiSimpleQuantStandard32Bit {
            fn spawn_neurogenesis_generator<FIQ: FeagiIndexQuantization, Res: NeuronLayoutRestrictor<FIQ, NeuronLayout=NeuronLayoutOf<FIQ, Self>>>()
                -> Self::NeurogenesisByGenerator<FIQ> {
                Self::NeurogenesisByGenerator {
                    universal_properties: NeuronModelUniversalCorticalProperties {
                        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                        is_psp_uniform: false,
                        is_psp_using_neuron_potential: false,
                    },
                    cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize(DEFAULT_DIMENSIONS).unwrap(),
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

            fn wrap_generator<FIQ: FeagiIndexQuantization>(generator: Self::NeurogenesisByGenerator<FIQ>)
                -> CTProcessingInterconnectNMEnumGenerator<FIQ> {
                CTProcessingInterconnectNMEnumGenerator::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(generator))
            }
        }
    }

    //endregion

    //region CT Interconnect Other Enums

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Serialize, NMFeagiSimpleQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Deserialize<'de>, NMFeagiSimpleQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTProcessingInterconnectNMEnumGenerator<FIQ: FeagiIndexQuantization> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>),
        FeagiSimple(NMFeagiSimpleQuantEnum<NMNeurogenesisGeneratorTag<FIQ>>),
    }

    impl<FIQ: FeagiIndexQuantization> From<CTProcessingInterconnectNMEnumGenerator<FIQ>> for NMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        fn from(value: CTProcessingInterconnectNMEnumGenerator<FIQ>) -> Self {
            match value {
                CTProcessingInterconnectNMEnumGenerator::FeagiAdvanced(v) => NMEnum::FeagiAdvanced(v),
                CTProcessingInterconnectNMEnumGenerator::FeagiSimple(v) => NMEnum::FeagiSimple(v),
            }
        }
    }

    impl<FIQ: FeagiIndexQuantization> From<CTProcessingInterconnectNMEnumGenerator<FIQ>> for CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ> {
        fn from(value: CTProcessingInterconnectNMEnumGenerator<FIQ>) -> Self {
            match value {
                CTProcessingInterconnectNMEnumGenerator::FeagiAdvanced(v) => CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiAdvanced(v.into()),
                CTProcessingInterconnectNMEnumGenerator::FeagiSimple(v) => CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiSimple(v.into()),
            }
        }
    }
    
    #[cfg(feature = "alloc")]
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Serialize, NMFeagiSimpleQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Deserialize<'de>, NMFeagiSimpleQuantEnum<NMNeurogenesisStorageTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTProcessingInterconnectNMEnumStorage<FIQ: FeagiIndexQuantization> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageTag<FIQ>>),
        FeagiSimple(NMFeagiSimpleQuantEnum<NMNeurogenesisStorageTag<FIQ>>),
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTProcessingInterconnectNMEnumStorage<FIQ>> for NMEnum<NMNeurogenesisStorageTag<FIQ>> {
        fn from(value: CTProcessingInterconnectNMEnumStorage<FIQ>) -> Self {
            match value {
                CTProcessingInterconnectNMEnumStorage::FeagiAdvanced(v) => NMEnum::FeagiAdvanced(v),
                CTProcessingInterconnectNMEnumStorage::FeagiSimple(v) => NMEnum::FeagiSimple(v),
            }
        }
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTProcessingInterconnectNMEnumStorage<FIQ>> for CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ> {
        fn from(value: CTProcessingInterconnectNMEnumStorage<FIQ>) -> Self {
            match value {
                CTProcessingInterconnectNMEnumStorage::FeagiAdvanced(v) => CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiAdvanced(v.into()),
                CTProcessingInterconnectNMEnumStorage::FeagiSimple(v) => CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiSimple(v.into()),
            }
        }
    }
    

    #[cfg(feature = "alloc")]
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound(
        serialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Serialize, NMFeagiSimpleQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Serialize",
        deserialize = "NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Deserialize<'de>, NMFeagiSimpleQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Deserialize<'de>"
    ))]
    pub enum CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ: FeagiIndexQuantization> {
        FeagiAdvanced(NMFeagiAdvancedQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>),
        FeagiSimple(NMFeagiSimpleQuantEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>),
    }

    #[cfg(feature = "alloc")]
    impl<FIQ: FeagiIndexQuantization> From<CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>> for NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        fn from(value: CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>) -> Self {
            match value {
                CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiAdvanced(sog) => NMEnum::FeagiAdvanced(sog),
                CTProcessingInterconnectNMEnumStorageOrGenerator::FeagiSimple(sog) => NMEnum::FeagiSimple(sog),
            }
        }
    }


    //endregion

}




#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CTProcessingSubtypedKind {
    Interconnect(CTProcessingInterconnect),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(serialize = "CTProcessingInterconnectNMEnumGenerator<FIQ>: Serialize", deserialize = "CTProcessingInterconnectNMEnumGenerator<FIQ>: Deserialize<'de>"))]
pub enum CTProcessingSubtypedGenerator<FIQ: FeagiIndexQuantization> {
    Interconnect(CTProcessingInterconnectNMEnumGenerator<FIQ>)
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(serialize = "CTProcessingInterconnectNMEnumStorage<FIQ>: Serialize", deserialize = "CTProcessingInterconnectNMEnumStorage<FIQ>: Deserialize<'de>"))]
pub enum CTProcessingSubtypedStorage<FIQ: FeagiIndexQuantization> {
    Interconnect(CTProcessingInterconnectNMEnumStorage<FIQ>)
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CTProcessingSubtypedStorage<FIQ> {
    /// Copy out the neurogenesis method as a generator, converting it from storage
    pub fn copy_neurogenesis_as_generator(&self) -> CTProcessingSubtypedGenerator<FIQ> {
        match &self {
            CTProcessingSubtypedStorage::Interconnect(v) => CTProcessingSubtypedGenerator::Interconnect(CTProcessingInterconnect::copy_storage_as_generator(v)),
        }
    }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(serialize = "CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>: Serialize", deserialize = "CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>: Deserialize<'de>"))]
pub enum CTProcessingSubtypedStorageOrGenerator<FIQ: FeagiIndexQuantization> {
    Interconnect(CTProcessingInterconnectNMEnumStorageOrGenerator<FIQ>)
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CTProcessingSubtypedStorageOrGenerator<FIQ> {
    /// Copy out the neurogenesis method as a generator, converting it if needed
    pub fn copy_neurogenesis_as_generator(&self) -> CTProcessingSubtypedGenerator<FIQ> {
        match &self {
            CTProcessingSubtypedStorageOrGenerator::Interconnect(v) => CTProcessingSubtypedGenerator::Interconnect(CTProcessingInterconnect::copy_storage_or_generator_as_generator(v)),
        }
    }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum CTProcessingSubtypedSpawningRequest<FIQ: FeagiIndexQuantization> {
    Interconnect(CorticalTypeSpawningRequest<FIQ, CTProcessingInterconnect>)
}

impl<FIQ: FeagiIndexQuantization> CTProcessingSubtypedSpawningRequest<FIQ> {
    /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
    pub fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        match &self {
            CTProcessingSubtypedSpawningRequest::Interconnect(v) => {
                v.roll_valid_cortical_identifier(rng)
            }
        }
    }

    /// Copy out the neurogenesis method as a generator, converting it if needed
    pub fn copy_neurogenesis_as_generator(&self) -> CTProcessingSubtypedGenerator<FIQ> {
        match &self {
            CTProcessingSubtypedSpawningRequest::Interconnect(v) => { CTProcessingSubtypedGenerator::Interconnect(v.copy_neurogenesis_as_generator()) }
        }
    }

    /// Export whatever form of neurogenesis was in this request without conversion
    pub fn export_internal_neurogenesis(self) -> CTProcessingSubtypedStorageOrGenerator<FIQ> {
        match self {
            CTProcessingSubtypedSpawningRequest::Interconnect(v) => { CTProcessingSubtypedStorageOrGenerator::Interconnect(v.neurogenesis) }
        }
    }
}

//endregion

// TODO this is very noisy in this file, yes, but these will be migrated to macros eventually


//region CorticalIdentifier

#[repr(C, u8)]
#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum CorticalIdentifierProcessing {
    Interconnect(CorticalIdentifierInner<<CTProcessingInterconnect as CorticalType>::InnerCorticalIDEncoder>)
}

impl CorticalIdentifierProcessing {
    /// Must be called from `CorticalIdentifier::try_from_bytes` as it assumes it called the
    /// correct inner!
    pub(crate) fn try_from_cortical_identifier_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError>
    {
        debug_assert_eq!(bytes[0] % 128, 1);
        Ok(
            match bytes[1] {
                0 => {
                    let [_, _, last_six @ ..] = bytes;
                    let inner = CorticalIdentifierInner::try_new_from_bytes(last_six)?;
                    CorticalIdentifierProcessing::Interconnect(inner)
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
                *subtype = 0;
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
        }
    }
}

//endregion
