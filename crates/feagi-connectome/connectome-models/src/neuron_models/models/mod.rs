use crate::neuron_models::models::exclusive_death::quantizations::{NMExclusiveDeathQuantEnum, NMExclusiveDeathQuantKind};
use crate::neuron_models::models::exclusive_power::quantizations::{NMExclusivePowerQuantEnum, NMExclusivePowerQuantKind};
use crate::neuron_models::models::feagi_advanced::quantizations::{NMFeagiAdvancedQuantEnum, NMFeagiAdvancedQuantKind};
use crate::neuron_models::models::feagi_simple::quantizations::{NMFeagiSimpleQuantEnum, NMFeagiSimpleQuantKind};
use crate::neuron_models::models::memory_fire_hashing::quantizations::{NMMemoryFireHashingQuantEnum, NMMemoryFireHashingQuantKind};
#[cfg(feature = "alloc")]
use connectome_basis::neuron_model::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
#[cfg(feature = "alloc")]
use connectome_basis::neuron_model::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_model::neurogenesis::NeurogenesisMethod;
#[cfg(feature = "alloc")]
use connectome_basis::neuron_model::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_model::neuron_layout::{CorticalLayoutContextEnum, NeuronLayout, NeuronLayoutOf};
use connectome_basis::neuron_model::NeuronModel;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::marker::PhantomData;

pub mod exclusive_death;
pub mod exclusive_power;
pub mod feagi_advanced;
pub mod feagi_simple;
pub mod memory_fire_hashing;

/// Extends 'NeuronModel' (IE is a neuron model) To add the ability to wrap and unwrap
/// quantized enums of various `NMPayloadTag`s. The only reason it is separate from NeuronModel
/// is due to crate division, where the root crate is unaware of the models here
pub trait NeuronModelExtension: NeuronModel {
    /// The `NM*QuantEnum` enum of this neuron model
    type QuantEnum<P: NMPayloadTag>: Into<NMEnum<P>> + TryFrom<NMEnum<P>>;

    fn wrap<P: NMPayloadTag>(data: P::Of<Self>) -> Self::QuantEnum<P>;

    fn try_unwrap<P: NMPayloadTag>(quant_enum: Self::QuantEnum<P>) -> Result<P::Of<Self>, NeuronModelEnumConversionError<Self::QuantKind>>;
}

//region Payload Tags

/// A tag selecting a kind of data held per neuron model and quantization, such as the generator of
/// a cortical area. A tag holds no data itself: the enums [`NMEnum`] and `NM*QuantEnum` hold the
/// data it selects
pub trait NMPayloadTag {
    /// The data held for neuron model `NM`
    type Of<NM: NeuronModel>;
}

/// A NM Payload that represents some form of Neurogenesis: the generator, the storage, or either.
/// Each says how to read its own data, for any neuron model
pub trait NMNeurogenesisTagType<FIQ: FeagiIndexQuantization>: NMPayloadTag {
    /// The cortical level context of the layout of the given neurogenesis, as an enum
    fn get_layout_cortical_context<NM: NeuronModel>(data: &Self::Of<NM>) -> CorticalLayoutContextEnum<FIQ>;

    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<NM: NeuronModel>(data: Self::Of<NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM>;

    /// `other_data` is only called if a storage is being converted
    fn copy_as_generator<NM: NeuronModel>(
        data: &Self::Of<NM>,
        #[cfg(feature = "alloc")] other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ>;
}

/// Tag selecting the generator of a neuron model's cortical area
pub struct NMNeurogenesisGeneratorTag<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisGeneratorTag<FIQ> {
    type Of<NM: NeuronModel> = NM::NeurogenesisByGenerator<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisGeneratorTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NM::NeurogenesisByGenerator<FIQ>) -> CorticalLayoutContextEnum<FIQ> {
        layout_cortical_context_of::<FIQ, NM, _>(data)
    }

    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<NM: NeuronModel>(data: NM::NeurogenesisByGenerator<FIQ>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Generator(data)
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NM::NeurogenesisByGenerator<FIQ>,
        #[cfg(feature = "alloc")] _other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        data.clone()
    }
}

/// Tag selecting the stored neuron data of a cortical area
#[cfg(feature = "alloc")]
pub struct NMNeurogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisStorageTag<FIQ> {
    type Of<NM: NeuronModel> = NeurogenesisByStorage<FIQ, NM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisStorageTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NeurogenesisByStorage<FIQ, NM>) -> CorticalLayoutContextEnum<FIQ> {
        layout_cortical_context_of::<FIQ, NM, _>(data)
    }

    fn into_storage_or_generator<NM: NeuronModel>(data: NeurogenesisByStorage<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Storage(data)
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NeurogenesisByStorage<FIQ, NM>,
        other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        data.to_generator(other_data())
    }
}

/// Tag selecting the stored neuron data or the generator of a cortical area
#[cfg(feature = "alloc")]
pub struct NMNeurogenesisStorageOrGeneratorTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisStorageOrGeneratorTag<FIQ> {
    type Of<NM: NeuronModel> = NeurogenesisStorageOrGenerator<FIQ, NM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisStorageOrGeneratorTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> CorticalLayoutContextEnum<FIQ> {
        match data {
            NeurogenesisStorageOrGenerator::Storage(storage) => layout_cortical_context_of::<FIQ, NM, _>(storage),
            NeurogenesisStorageOrGenerator::Generator(generator) => layout_cortical_context_of::<FIQ, NM, _>(generator),
        }
    }

    fn into_storage_or_generator<NM: NeuronModel>(data: NeurogenesisStorageOrGenerator<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        data
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NeurogenesisStorageOrGenerator<FIQ, NM>,
        other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        match data {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.to_generator(other_data()),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.clone(),
        }
    }
}

/// Tag for selecting cortical level properties of a cortical area of a neuron model
pub struct NMCorticalPropertiesTag;

impl NMPayloadTag for NMCorticalPropertiesTag {
    type Of<NM: NeuronModel> = NM::CorticalDataProperties;
}

//endregion

//region Enum

/// Describes the neuron model, with a nested enum then describing the quantization
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum NMKind {
    FeagiAdvanced(NMFeagiAdvancedQuantKind),
    FeagiSimple(NMFeagiSimpleQuantKind),
    ExclusiveDeath(NMExclusiveDeathQuantKind),
    ExclusivePower(NMExclusivePowerQuantKind),
    MemoryFireHashing(NMMemoryFireHashingQuantKind),
}

/// Data of payload tag `P` for any neuron model, with a nested enum specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "NMFeagiAdvancedQuantEnum<P>: ::serde::Serialize, NMFeagiSimpleQuantEnum<P>: ::serde::Serialize, NMExclusiveDeathQuantEnum<P>: ::serde::Serialize, NMExclusivePowerQuantEnum<P>: ::serde::Serialize, NMMemoryFireHashingQuantEnum<P>: ::serde::Serialize",
    deserialize = "NMFeagiAdvancedQuantEnum<P>: ::serde::Deserialize<'de>, NMFeagiSimpleQuantEnum<P>: ::serde::Deserialize<'de>, NMExclusiveDeathQuantEnum<P>: ::serde::Deserialize<'de>, NMExclusivePowerQuantEnum<P>: ::serde::Deserialize<'de>, NMMemoryFireHashingQuantEnum<P>: ::serde::Deserialize<'de>"
))]
pub enum NMEnum<P: NMPayloadTag> {
    FeagiAdvanced(NMFeagiAdvancedQuantEnum<P>),
    FeagiSimple(NMFeagiSimpleQuantEnum<P>),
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
    NMExclusiveDeathQuantEnum<P>: Clone,
    NMExclusivePowerQuantEnum<P>: Clone,
    NMMemoryFireHashingQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::FeagiAdvanced(v) => Self::FeagiAdvanced(v.clone()),
            Self::FeagiSimple(v) => Self::FeagiSimple(v.clone()),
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
    NMExclusiveDeathQuantEnum<P>: core::fmt::Debug,
    NMExclusivePowerQuantEnum<P>: core::fmt::Debug,
    NMMemoryFireHashingQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FeagiAdvanced(v) => f.debug_tuple("FeagiAdvanced").field(v).finish(),
            Self::FeagiSimple(v) => f.debug_tuple("FeagiSimple").field(v).finish(),
            Self::ExclusiveDeath(v) => f.debug_tuple("ExclusiveDeath").field(v).finish(),
            Self::ExclusivePower(v) => f.debug_tuple("ExclusivePower").field(v).finish(),
            Self::MemoryFireHashing(v) => f.debug_tuple("MemoryFireHashing").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<NMEnum<NMNeurogenesisGeneratorTag<FIQ>>> for NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: NMEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            NMEnum::FeagiAdvanced(q) => Self::FeagiAdvanced(q.into()),
            NMEnum::FeagiSimple(q) => Self::FeagiSimple(q.into()),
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
            Self::ExclusiveDeath(v) => v.get_layout_cortical_context(),
            Self::ExclusivePower(v) => v.get_layout_cortical_context(),
            Self::MemoryFireHashing(v) => v.get_layout_cortical_context(),
        }
    }
}

/// Describes, as a flat u16 enum, what neuron model and quant a type is
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum FlatNeuronModelQuantEnum {
    ExclusivePowerQuantFloat32 = 0 // TODO move to NM trait
}

//endregion

/// The cortical level context of the layout of any neurogenesis method, as an enum
fn layout_cortical_context_of<FIQ, NM, Method>(method: &Method) -> CorticalLayoutContextEnum<FIQ>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
    Method: NeurogenesisMethod<FIQ, NM>,
{
    <NeuronLayoutOf<FIQ, NM> as NeuronLayout<FIQ>>::cortical_layout_context_as_enum(method.get_cortical_layout_context())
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

