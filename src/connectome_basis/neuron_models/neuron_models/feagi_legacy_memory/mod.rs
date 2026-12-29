//! The `FeagiLegacyMemory` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::feagi_legacy_memory`, and its burst engine dynamics
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;

pub mod data;
pub mod neurogenesis;
pub mod quantizations;
pub mod pattern;
pub mod lifecycle;
pub mod replay;
#[cfg(feature = "alloc")]
pub mod stored_links;


pub use data::*;
use crate::connectome_basis::modulation::ModulatorKind;
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutTagLinear;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;

/// The kinds of modulators a memory area of this model can list
pub const MODULATOR_KINDS: &[ModulatorKind] = &[ModulatorKind::MemoryFormation, ModulatorKind::MemoryFreeze];

/// Quantization For the Memory type
pub trait NMFeagiLegacyMemoryTrait:
    NeuronModel<
    NeuronLayoutTag =NeuronLayoutTagLinear,
    CorticalDataProperties = NMFeagiLegacyMemoryDataCorticalProperties<Self>,
    CorticalDataInternal = NMFeagiLegacyMemoryDataCorticalInternal<Self>,
    CorticalDataScratch = NMFeagiLegacyMemoryDataCorticalScratch<Self>,
    CorticalDataVariance = NMFeagiLegacyMemoryDataCorticalVariance<Self>,
    NeuronDataInternal = NMFeagiLegacyMemoryDataNeuronInternal<Self>,
    NeuronDataScratch = NMFeagiLegacyMemoryDataNeuronScratch<Self>,
    NeuronDataVariance = NMFeagiLegacyMemoryDataNeuronVariance<Self>,
    QuantKind = NMFeagiLegacyMemoryQuantKind,
>
{
    #[doc = " For handling timing, lifespans included, which are whole numbers no higher than its `MAX_CONSECUTIVE_INTEGER`"]
    type Period: crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;

    #[doc = " For how many times in a row a neuron fired when recalled"]
    type FireCount: crate::basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;

    #[doc = " For the most neurons an area is set to hold"]
    type NeuronCount: crate::basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
}
