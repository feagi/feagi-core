use core::hash::Hash;
use serde::{Deserialize, Serialize};
use crate::basis::prelude::{QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait};
use crate::basis::feagi_basis_proc_common::enum_leveled_builder;

/// The quantization level that is for structures that must be of the same quantization across
/// all burst engines in the Neural Processing Unit
pub trait FeagiIndexQuantization: Clone + Copy + Hash + PartialEq + Eq
+ core::fmt::Debug + Sync + Send + serde::Serialize + serde::de::DeserializeOwned + 'static {
    const LEVEL: FeagiIndexQuantizationLevel;

    /// Cortical area indexing
    type CorticalAreaIndexCountQuant: QuantizedUnsignedIntegerUnwrappedTrait;

    /// Defines all neuron indexing (linear, voxel, etc)
    type NeuronIndexCountQuant: QuantizedUnsignedIntegerUnwrappedTrait;

    /// Indexing of cortical mapping entries within a burst engine.
    type AxonBundleIndexCountQuant: QuantizedUnsignedIntegerUnwrappedTrait;

    /// Indexing of synapses within a burst engine
    type SynapseIndexCountQuant: QuantizedUnsignedIntegerUnwrappedTrait;

    /// Max (theoretical) number of cortical areas per burst engine
    const MAX_CORTICAL_AREA_COUNT: u64 = Self::CorticalAreaIndexCountQuant::QUANT_CLAMPED_U64;

    /// Max (theoretical) number of neurons per burst engine
    const MAX_NEURON_COUNT: u64 = Self::NeuronIndexCountQuant::QUANT_CLAMPED_U64;

    /// Max (theoretical) number of mapping entries per burst engine
    const MAX_CORTICAL_MAPPING_ENTRIES_COUNT: u64 = Self::AxonBundleIndexCountQuant::QUANT_CLAMPED_U64;

    /// Max (theoretical) number of synapses per burst engine.
    const MAX_SYNAPSES_ENTRIES_COUNT: u64 = Self::SynapseIndexCountQuant::QUANT_CLAMPED_U64;

}

//region Quantization Levels


/// Oops, all 32 bits! Most similar to legacy sizes
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationLegacy;

impl FeagiIndexQuantization for FeagiIndexQuantizationLegacy {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::Legacy;
    type CorticalAreaIndexCountQuant = u32;
    type NeuronIndexCountQuant = u32;
    type AxonBundleIndexCountQuant = u32;
    type SynapseIndexCountQuant = u32;
}

/// Can hold 32k synapses / neurons, and 256 cortical areas / mappings. Mainly intended for small
/// deployments that are static, because while this loses a lot less memory, its very limiting.
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationMini;

impl FeagiIndexQuantization for FeagiIndexQuantizationMini {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::Mini;
    type CorticalAreaIndexCountQuant = u8;
    type NeuronIndexCountQuant = u16;
    type AxonBundleIndexCountQuant = u8;
    type SynapseIndexCountQuant = u16;
}

/// Can hold 32k neurons, cortical areas, mappings, and 4b synapses. Good for memory restrained
/// setups but still gives wiggle room
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationLow;

impl FeagiIndexQuantization for FeagiIndexQuantizationLow {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::Low;
    type CorticalAreaIndexCountQuant = u16;
    type NeuronIndexCountQuant = u16;
    type AxonBundleIndexCountQuant = u16;
    type SynapseIndexCountQuant = u32;
}


/// Can hold 4b synapses and neurons, and hold 32k cortical areas  / mappings. Should be suitable
/// for the vast majority of deployments
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationStandard;

impl FeagiIndexQuantization for FeagiIndexQuantizationStandard {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::Standard;
    type CorticalAreaIndexCountQuant = u16;
    type NeuronIndexCountQuant = u32;
    type AxonBundleIndexCountQuant = u16;
    type SynapseIndexCountQuant = u32;
}

/// Can hold 4b cortical areas, mappings, and neurons, and a lot of synapses
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationHigh;

impl FeagiIndexQuantization for FeagiIndexQuantizationHigh {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::High;
    type CorticalAreaIndexCountQuant = u32;
    type NeuronIndexCountQuant = u32;
    type AxonBundleIndexCountQuant = u32;
    type SynapseIndexCountQuant = u64;
}

/// Can hold mappings, and neurons, and a lot of synapses and neurons
#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct FeagiIndexQuantizationSupah;

impl FeagiIndexQuantization for FeagiIndexQuantizationSupah {
    const LEVEL: FeagiIndexQuantizationLevel = FeagiIndexQuantizationLevel::Supah;
    type CorticalAreaIndexCountQuant = u32;
    type NeuronIndexCountQuant = u64;
    type AxonBundleIndexCountQuant = u32;
    type SynapseIndexCountQuant = u64;

}


//endregion

/// The quantization level that is for structures that must be of the same quantization across
/// all burst engines in the Neural Processing Unit as an Enum
#[repr(u8)]
#[derive(Default, Clone, Copy, Hash, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum FeagiIndexQuantizationLevel {
    /// ONLY used in compiled specific cases, where the absolute minimum possible indexing is picked
    /// for a single genome
    Custom = 0,

    /// All u32's to best emulate legacy feagi
    Legacy = 1,

    Mini = 2,

    Low = 3,

    #[default]
    Standard = 4,

    High = 5,


    Supah = 6,

}

// TODO delete me?
/*
enum_leveled_builder!(
    (Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize),
    FeagiIndexQuantization, FIQ, {
        (StandardQuantization, FeagiIndexQuantizationStandard)
        (LowQuantization, FeagiIndexQuantizationLow)
        (MiniQuantization, FeagiIndexQuantizationMini)
    }
);

 */

