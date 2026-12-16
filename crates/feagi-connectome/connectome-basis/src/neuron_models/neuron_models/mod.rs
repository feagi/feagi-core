pub mod neurogenesis_generator_uniform_defaults;
pub mod exclusive_death;
pub mod exclusive_power;
pub mod feagi_advanced;
pub mod feagi_simple;
pub mod feagi_legacy;
pub mod memory_fire_hashing;

use crate::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
#[cfg(feature = "alloc")]
use crate::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
use crate::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutEnum, NeuronLayoutParameters};
use crate::neuron_models::model_basis::NeuronModel;
use crate::neuron_models::model_basis::payload_tag::NMPayloadTag;
#[cfg(feature = "alloc")]
use crate::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
use exclusive_death::quantizations::{NMExclusiveDeathQuantEnum, NMExclusiveDeathQuantKind};
use exclusive_power::quantizations::{NMExclusivePowerQuantEnum, NMExclusivePowerQuantKind};
use feagi_advanced::quantizations::{NMFeagiAdvancedQuantEnum, NMFeagiAdvancedQuantKind};
use feagi_simple::quantizations::{NMFeagiSimpleQuantEnum, NMFeagiSimpleQuantKind};
use memory_fire_hashing::quantizations::{NMMemoryFireHashingQuantEnum, NMMemoryFireHashingQuantKind};
use crate::neuron_models::neuron_models::feagi_legacy::quantizations::{NMFeagiLegacyQuantEnum, NMFeagiLegacyQuantKind};
use crate::quantization_levels::FeagiIndexQuantization;


/// Describes the neuron model, with a nested enum then describing the quantization
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum NMKind {
    FeagiAdvanced(NMFeagiAdvancedQuantKind),
    FeagiSimple(NMFeagiSimpleQuantKind),
    FeagiLegacy(NMFeagiLegacyQuantKind),
    ExclusiveDeath(NMExclusiveDeathQuantKind),
    ExclusivePower(NMExclusivePowerQuantKind),
    MemoryFireHashing(NMMemoryFireHashingQuantKind),
}

/// Data of payload tag `P` for any neuron model, with a nested enum specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "NMFeagiAdvancedQuantEnum<P>: ::serde::Serialize, NMFeagiSimpleQuantEnum<P>: ::serde::Serialize, NMExclusiveDeathQuantEnum<P>: ::serde::Serialize, NMExclusivePowerQuantEnum<P>: ::serde::Serialize, NMMemoryFireHashingQuantEnum<P>: ::serde::Serialize, NMFeagiLegacyQuantEnum<P>: ::serde::Serialize",
    deserialize = "NMFeagiAdvancedQuantEnum<P>: ::serde::Deserialize<'de>, NMFeagiSimpleQuantEnum<P>: ::serde::Deserialize<'de>, NMExclusiveDeathQuantEnum<P>: ::serde::Deserialize<'de>, NMExclusivePowerQuantEnum<P>: ::serde::Deserialize<'de>, NMMemoryFireHashingQuantEnum<P>: ::serde::Deserialize<'de>,NMFeagiLegacyQuantEnum<P>: ::serde::Deserialize<'de>"
))]
pub enum NMEnum<P: NMPayloadTag> {
    FeagiAdvanced(NMFeagiAdvancedQuantEnum<P>),
    FeagiSimple(NMFeagiSimpleQuantEnum<P>),
    FeagiLegacy(NMFeagiLegacyQuantEnum<P>),
    ExclusiveDeath(NMExclusiveDeathQuantEnum<P>),
    ExclusivePower(NMExclusivePowerQuantEnum<P>),
    MemoryFireHashing(NMMemoryFireHashingQuantEnum<P>),
}

impl<P: NMPayloadTag> NMEnum<P> {
    /// The neuron model and quantization of the data held
    pub const fn kind(&self) -> NMKind {
        match self {
            Self::FeagiAdvanced(v) => NMKind::FeagiAdvanced(v.quant_kind()),
            Self::FeagiSimple(v) => NMKind::FeagiSimple(v.quant_kind()),
            Self::FeagiLegacy(v) => NMKind::FeagiLegacy(v.quant_kind()),
            Self::ExclusiveDeath(v) => NMKind::ExclusiveDeath(v.quant_kind()),
            Self::ExclusivePower(v) => NMKind::ExclusivePower(v.quant_kind()),
            Self::MemoryFireHashing(v) => NMKind::MemoryFireHashing(v.quant_kind()),
        }
    }
}

impl<P: NMPayloadTag> Clone for NMEnum<P>
where
    NMFeagiAdvancedQuantEnum<P>: Clone,
    NMFeagiSimpleQuantEnum<P>: Clone,
    NMFeagiLegacyQuantEnum<P>: Clone,
    NMExclusiveDeathQuantEnum<P>: Clone,
    NMExclusivePowerQuantEnum<P>: Clone,
    NMMemoryFireHashingQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::FeagiAdvanced(v) => Self::FeagiAdvanced(v.clone()),
            Self::FeagiSimple(v) => Self::FeagiSimple(v.clone()),
            Self::FeagiLegacy(v) => Self::FeagiLegacy(v.clone()),
            Self::ExclusiveDeath(v) => Self::ExclusiveDeath(v.clone()),
            Self::ExclusivePower(v) => Self::ExclusivePower(v.clone()),
            Self::MemoryFireHashing(v) => Self::MemoryFireHashing(v.clone()),
        }
    }
}

impl<P: NMPayloadTag> core::fmt::Debug for NMEnum<P>
where
    NMFeagiAdvancedQuantEnum<P>: core::fmt::Debug,
    NMFeagiSimpleQuantEnum<P>: core::fmt::Debug,
    NMFeagiLegacyQuantEnum<P>: core::fmt::Debug,
    NMExclusiveDeathQuantEnum<P>: core::fmt::Debug,
    NMExclusivePowerQuantEnum<P>: core::fmt::Debug,
    NMMemoryFireHashingQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FeagiAdvanced(v) => f.debug_tuple("FeagiAdvanced").field(v).finish(),
            Self::FeagiSimple(v) => f.debug_tuple("FeagiSimple").field(v).finish(),
            Self::FeagiLegacy(v) => f.debug_tuple("FeagiLegacy").field(v).finish(),
            Self::ExclusiveDeath(v) => f.debug_tuple("ExclusiveDeath").field(v).finish(),
            Self::ExclusivePower(v) => f.debug_tuple("ExclusivePower").field(v).finish(),
            Self::MemoryFireHashing(v) => f.debug_tuple("MemoryFireHashing").field(v).finish(),
        }
    }
}


//region Neurogenesis Tag

/// A NM Payload that represents some form of Neurogenesis: the generator, the storage, or either.
/// Each says how to read its own data, for any neuron model
pub trait NMNeurogenesisTagType<FIQ: FeagiIndexQuantization>: NMPayloadTag {
    /// The cortical level context of the layout of the given neurogenesis, as an enum
    fn get_layout_cortical_context<NM: NeuronModel>(data: &Self::Of<NM>) -> CorticalLayoutContextEnum<FIQ>;

    fn copy_neuron_layout<NM: NeuronModel>(data: &Self::Of<NM>) -> NeuronLayoutEnum<FIQ>;
    
    #[cfg(feature = "alloc")]
    fn neurogenesis_to_storage_or_generator<NM: NeuronModel>(data: Self::Of<NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM>;

    /// `other_data` is only called if a storage is being converted
    fn copy_as_generator<NM: NeuronModel>(
        data: &Self::Of<NM>,
        #[cfg(feature = "alloc")] other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMEnum::FeagiAdvanced(q) => Self::FeagiAdvanced(q.into()),
            NMEnum::FeagiSimple(q) => Self::FeagiSimple(q.into()),
            NMEnum::FeagiLegacy(q) => Self::FeagiLegacy(q.into()),
            NMEnum::ExclusiveDeath(q) => Self::ExclusiveDeath(q.into()),
            NMEnum::ExclusivePower(q) => Self::ExclusivePower(q.into()),
            NMEnum::MemoryFireHashing(q) => Self::MemoryFireHashing(q.into()),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMEnum<NMNeurogenesisStorageTag<FIQ>>> for NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMEnum<NMNeurogenesisStorageTag<FIQ>>) -> Self {
        match value {
            NMEnum::FeagiAdvanced(q) => Self::FeagiAdvanced(q.into()),
            NMEnum::FeagiSimple(q) => Self::FeagiSimple(q.into()),
            NMEnum::FeagiLegacy(q) => Self::FeagiLegacy(q.into()),
            NMEnum::ExclusiveDeath(q) => Self::ExclusiveDeath(q.into()),
            NMEnum::ExclusivePower(q) => Self::ExclusivePower(q.into()),
            NMEnum::MemoryFireHashing(q) => Self::MemoryFireHashing(q.into()),
        }
    }
}

impl<P: NMPayloadTag> NMEnum<P> {
    pub fn get_layout_cortical_context<FIQ: FeagiIndexQuantization>(&self) -> CorticalLayoutContextEnum<FIQ>
    where
        P: NMNeurogenesisTagType<FIQ>,
    {
        match self {
            Self::FeagiAdvanced(v) => v.get_layout_cortical_context(),
            Self::FeagiSimple(v) => v.get_layout_cortical_context(),
            Self::FeagiLegacy(v) => v.get_layout_cortical_context(),
            Self::ExclusiveDeath(v) => v.get_layout_cortical_context(),
            Self::ExclusivePower(v) => v.get_layout_cortical_context(),
            Self::MemoryFireHashing(v) => v.get_layout_cortical_context(),
        }
    }
}

//endregion


/// Describes, as a flat u16 enum, what neuron model and quant a type is
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum FlatNeuronModelQuantEnum {
    
    
    
    ExclusivePowerQuantFloat32 = 0 // TODO move to NM trait
}

/// when going from some enums to others. `K` is the kind enum of the enum being unwrapped, such
/// as the `QuantKind` of a neuron model
#[derive(Debug, thiserror::Error)]
pub enum NeuronModelEnumConversionError<K: core::fmt::Debug> {
    #[error("Unable to unwrap given enum to neuron model and / or quantization! Expected {expected:?}, but the enum holds {actual:?}")]
    IncompatibleUnwrap {
        /// The kind the enum was asked to unwrap to
        expected: K,
        /// The kind the enum actually holds
        actual: K,
    },
    #[error("Unable to unwrap given enum to neuron model! The enum holds a different neuron model")]
    IncompatibleModel,
}

