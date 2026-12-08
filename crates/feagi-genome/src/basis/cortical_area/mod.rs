pub mod cortical_identifiers;
pub mod foundation;
pub mod processing;

use crate::basis::cortical_area::foundation::{CTFoundationSubtypedGenerator, CTFoundationSubtypedKind};
use crate::basis::cortical_area::processing::{CTProcessingSubtypedGenerator, CTProcessingSubtypedKind};
use cortical_identifiers::inner::CorticalIdentifierInner;
use cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutRestrictor, NeuronLayoutTag};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_models::neuron_models::models::kind::NMKind;
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_models::neuron_models::models::{NMNeurogenesisStorageOrGenerator, NMNeurogenesisStorage};
use feagi_connectome::connectome_models::neuron_models::models::{NMModeled, NMNeurogenesisGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_models::neuron_models::models::exclusive_power::quantizations::NMExclusivePowerQuanted;
use feagi_connectome::connectome_models::neuron_models::models::feagi_advanced::quantizations::NMFeagiAdvancedQuanted;
use feagi_connectome::connectome_models::neuron_models::models::feagi_simple::quantizations::NMFeagiSimpleQuanted;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError, FauxCorticalIdentifier};
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;

/// A cortical type is a higher level description of a cortical area. It has a set layout, but
/// could be a variety of neuron layouts (of that given layout). This is first extended by another
/// trait for the specific cortical type, then implemented by an enum for the cortical subtype,
/// where each variant is a neuron model / quant that subtype supports
pub trait CorticalType: Sized + Copy + Into<NMKind> {
    /// What neuron layout is this cortical type restricted to?
    type NeuronLayout: NeuronLayoutTag;

    /// What restrictions, if any, should be on the neuron layout? Layout types must match
    type NeuronLayoutRestrictor<FIQ: FeagiIndexQuantization>
    : NeuronLayoutRestrictor<FIQ, NeuronLayout = <Self::NeuronLayout as NeuronLayoutTag>::Layout<FIQ>, >;

    /// What method of inner ID encoding is used for this cortical type
    type InnerCorticalIDEncoder: CorticalIdentifierInnerEncoder;

    /// What regions is this cortical type allowed within the genome?
    const ALLOWED_REGIONS: CorticalAllowedRegions;
    
    /// If this given cortical type can be added by Augmenting Genome Interface Requests
    const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool;

    /// The default generator enum for this given cortical type, enumed for the neuron model and quant
    type NeuronModelNeurogenesisGeneratorEnum<FIQ: FeagiIndexQuantization>: Into<NMModeled<NMNeurogenesisGenerator<FIQ>>> + Into<Self::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>>;

    #[cfg(feature = "alloc")]
    /// The storage enum
    type NeuronModelNeurogenesisStorageEnum<FIQ: FeagiIndexQuantization>: Into<NMModeled<NMNeurogenesisStorage<FIQ>>> + Into<Self::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>>;

    /// The default storage OR generator enum for this given cortical type, enumed for the neuron model and quant
    #[cfg(feature = "alloc")]
    type NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ: FeagiIndexQuantization>: Into<NMModeled<NMNeurogenesisStorageOrGenerator<FIQ>>>
        + Serialize
        + DeserializeOwned;

    /// Given a relevant cortical ID Inner, wraps it for this cortical type
    fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier;

    fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier;

    /// Given a storage or generator, copies it and returns a generator (converts first if its a storage)
    #[cfg(feature = "alloc")]
    fn copy_storage_or_generator_as_generator<FIQ: FeagiIndexQuantization>(
        sog: &Self::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>
    ) -> Self::NeuronModelNeurogenesisGeneratorEnum<FIQ>;
    
    //region Default impls
    
    /// Wrap a Cortical Identifier for this Cortical Type, after ensuring validity
    fn wrap_cortical_identifier_from_data_and_context<RNG: CorticalIDInnerRNG>(
        data: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        rng: &RNG,
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        CorticalIdentifier::try_new_id_from_data_and_context::<Self, RNG>(data, rng)
    }

    /// Try to init from bytes, after ensuring validity
    fn wrap_cortical_identifier_from_bytes(
        bytes: [u8; 6]
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError>
    {
        CorticalIdentifier::try_new_id_from_bytes::<Self>(bytes)
    }

    /// Get what neuron model / quant is being used here but using the generic NMKind enum
    fn into_neuron_model_enum_generic(self) -> NMKind {
        self.into()
    }
    //endregion
}

/// Logic for spawning Cortical areas by their Cortical Type
#[cfg(feature = "alloc")] // TODO lock behind genome requirement too
pub mod spawning {
    use crate::basis::cortical_area::cortical_identifiers::inner::{CorticalIdentifierCollisionPolicy, CorticalIdentifierInner, CorticalIdentifierInnerEncoder, CorticalIdentifierInnerParseError};
    use crate::basis::cortical_area::{CorticalType, CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use serde::{Deserialize, Serialize};
    use std::fmt::Debug;
    use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
    use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
    use crate::basis::cortical_area::foundation::CTFoundationSubtypedSpawningRequest;
    use crate::basis::cortical_area::processing::CTProcessingSubtypedSpawningRequest;

    /// Cortical typed spawning parameters at the request stage. Contains the neurogenesis,
    /// cortical identifier parameters, and other things needed to keep everything cortical type
    /// linked together for creation
    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(bound = "")]
    pub struct CorticalTypeSpawningRequest<FIQ, CT>
    where
        FIQ: FeagiIndexQuantization,
        CT: CorticalType,
    {
        pub neurogenesis: CT::NeuronModelNeuroGenesisStorageOrGeneratorEnum<FIQ>,
        pub cortical_id_inner_parameters: <CT::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData
    }


    impl<FIQ, CT> CorticalTypeSpawningRequest<FIQ, CT>
    where
        FIQ: FeagiIndexQuantization,
        CT: CorticalType,
    {
        pub fn new_from_storage(
            neurogenesis_from_storage: CT::NeuronModelNeurogenesisStorageEnum<FIQ>,
            cortical_id_inner_parameters: <CT::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData
        ) -> Self {
            Self {
                neurogenesis: neurogenesis_from_storage.into(),
                cortical_id_inner_parameters,
            }
        }

        pub fn new_from_generator(
            neurogenesis_from_generator: CT::NeuronModelNeurogenesisGeneratorEnum<FIQ>,
            cortical_id_inner_parameters: <CT::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData
        ) -> Self {
            Self {
                neurogenesis: neurogenesis_from_generator.into(),
                cortical_id_inner_parameters,
            }
        }

        /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
        pub fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
            CT::wrap_cortical_identifier_from_data_and_context(self.cortical_id_inner_parameters.clone(), rng)
        }

        /// Copy out the neurogenesis method as a generator, converting it if needed
        pub fn copy_neurogenesis_as_generator(&self) -> CT::NeuronModelNeurogenesisGeneratorEnum<FIQ> {
            CT::copy_storage_or_generator_as_generator(&self.neurogenesis)
        }
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(bound = "")]
    pub enum CorticalTypedSpawningRequest<FIQ: FeagiIndexQuantization> {
        Foundation(CTFoundationSubtypedSpawningRequest<FIQ>),
        Processing(CTProcessingSubtypedSpawningRequest<FIQ>)
    }

    impl<FIQ: FeagiIndexQuantization> CorticalTypedSpawningRequest<FIQ> {

        /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
        pub fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
            match &self {
                CorticalTypedSpawningRequest::Foundation(v) => {v.roll_valid_cortical_identifier(rng)}
                CorticalTypedSpawningRequest::Processing(v) => {v.roll_valid_cortical_identifier(rng)}
            }
        }

        /// Copy out the neurogenesis method as a generator, converting it if needed
        pub fn copy_neurogenesis_as_generator(&self) -> CorticalTypedGenerator<FIQ> {
            match &self {
                CorticalTypedSpawningRequest::Foundation(v) => CorticalTypedGenerator::Foundation(v.copy_neurogenesis_as_generator()),
                CorticalTypedSpawningRequest::Processing(v) => CorticalTypedGenerator::Processing(v.copy_neurogenesis_as_generator()),
            }

        }

        /// Export whatever form of neurogenesis was in this request without conversion
        pub fn export_internal_neurogenesis(self) -> CorticalTypedStorageOrGenerator<FIQ> {
            match self {
                CorticalTypedSpawningRequest::Foundation(v) => CorticalTypedStorageOrGenerator::Foundation(v.export_internal_neurogenesis()),
                CorticalTypedSpawningRequest::Processing(v) => CorticalTypedStorageOrGenerator::Processing(v.export_internal_neurogenesis()),
            }
        }

    }


}

/// A nested enum representing the type and the subtype of a cortical area
#[repr(C, u8)]
#[derive(Copy, Clone, Debug)]
pub enum CorticalTypedKind {
    Foundation(CTFoundationSubtypedKind) = 0,
    Processing(CTProcessingSubtypedKind) = 1,
}

/// Allows specifying where a cortical area of the given type can reside in the genome
#[repr(u8)]
#[derive(Copy, Clone, Debug, Hash)]
pub enum CorticalAllowedRegions {
    RootOnly,
    InnerOnly,
    RootOrInner, // look, its a bitset!
}

impl CorticalAllowedRegions {
    pub fn is_root_allowed(&self) -> bool {
        match &self {
            CorticalAllowedRegions::InnerOnly => false,
            _ => true,
        }
    }

    pub fn is_inner_allowed(&self) -> bool {
        match &self {
            CorticalAllowedRegions::RootOnly => false,
            _ => true,
        }
    }
}

//region Data

#[cfg(feature = "alloc")]
use crate::basis::cortical_area::foundation::{
    CTFoundationSubtypedStorage, CTFoundationSubtypedStorageOrGenerator,
};
use crate::basis::cortical_area::foundation::power::CTFoundationPowerNMModeledStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::basis::cortical_area::processing::{
    CTProcessingSubtypedStorage, CTProcessingSubtypedStorageOrGenerator,
};
use crate::basis::cortical_area::processing::interconnect::CTProcessingInterconnectNMModeledStorageOrGenerator;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum CorticalTypedGenerator<FIQ: FeagiIndexQuantization> {
    Foundation(CTFoundationSubtypedGenerator<FIQ>),
    Processing(CTProcessingSubtypedGenerator<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<CTFoundationSubtypedGenerator<FIQ>> for CorticalTypedGenerator<FIQ> {
    fn from(value: CTFoundationSubtypedGenerator<FIQ>) -> Self { CorticalTypedGenerator::Foundation(value) }
}

impl<FIQ: FeagiIndexQuantization> From<CTProcessingSubtypedGenerator<FIQ>> for CorticalTypedGenerator<FIQ> {
    fn from(value: CTProcessingSubtypedGenerator<FIQ>) -> Self { CorticalTypedGenerator::Processing(value) }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum CorticalTypedStorage<FIQ: FeagiIndexQuantization> {
    Foundation(CTFoundationSubtypedStorage<FIQ>),
    Processing(CTProcessingSubtypedStorage<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<CTFoundationSubtypedStorage<FIQ>> for CorticalTypedStorage<FIQ> {
    fn from(value: CTFoundationSubtypedStorage<FIQ>) -> Self { CorticalTypedStorage::Foundation(value) }
}

impl<FIQ: FeagiIndexQuantization> From<CTProcessingSubtypedStorage<FIQ>> for CorticalTypedStorage<FIQ> {
    fn from(value: CTProcessingSubtypedStorage<FIQ>) -> Self { CorticalTypedStorage::Processing(value) }
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum CorticalTypedStorageOrGenerator<FIQ: FeagiIndexQuantization> {
    Foundation(CTFoundationSubtypedStorageOrGenerator<FIQ>),
    Processing(CTProcessingSubtypedStorageOrGenerator<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<CTFoundationSubtypedStorageOrGenerator<FIQ>> for CorticalTypedStorageOrGenerator<FIQ> {
    fn from(value: CTFoundationSubtypedStorageOrGenerator<FIQ>) -> Self { CorticalTypedStorageOrGenerator::Foundation(value) }
}

impl<FIQ: FeagiIndexQuantization> From<CTProcessingSubtypedStorageOrGenerator<FIQ>> for CorticalTypedStorageOrGenerator<FIQ> {
    fn from(value: CTProcessingSubtypedStorageOrGenerator<FIQ>) -> Self { CorticalTypedStorageOrGenerator::Processing(value) }
}

// TODO clean up

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<CorticalTypedStorageOrGenerator<FIQ>> for NMNeurogenesisStorageOrGenerator<FIQ> {
    fn from(value: CorticalTypedStorageOrGenerator<FIQ>) -> Self {
        match value {
            CorticalTypedStorageOrGenerator::Foundation(v) => {
                match v {
                    CTFoundationSubtypedStorageOrGenerator::Power(vv) => {
                        match vv {
                            CTFoundationPowerNMModeledStorageOrGenerator::ExclusivePower(vvv) => {
                                match vvv {
                                    NMExclusivePowerQuanted::Float16(x) => {x.into()}
                                    NMExclusivePowerQuanted::BFloat16(x) => {x.into()}
                                    NMExclusivePowerQuanted::Float32(x) => {x.into()}
                                    NMExclusivePowerQuanted::Float64(x) => {x.into()}
                                }
                            }
                        }
                    }
                }
            }
            CorticalTypedStorageOrGenerator::Processing(v) => {
                match v {
                    CTProcessingSubtypedStorageOrGenerator::Interconnect(vv) => {
                        match vv {
                            CTProcessingInterconnectNMModeledStorageOrGenerator::FeagiAdvanced(vvv) => {
                                match vvv {
                                    NMFeagiAdvancedQuanted::Standard32Bit(x) => {x.into()}
                                }
                            }
                            CTProcessingInterconnectNMModeledStorageOrGenerator::FeagiSimple(vvv) => {
                                match vvv {
                                    NMFeagiSimpleQuanted::Standard32Bit(x) => {x.into()}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

//endregion


