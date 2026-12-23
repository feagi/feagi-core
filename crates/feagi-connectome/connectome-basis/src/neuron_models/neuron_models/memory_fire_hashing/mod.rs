//! The `MemoryFireHashing` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::memory_fire_hashing`, and its burst engine dynamics
use crate::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;

pub mod data;
pub mod neurogenesis;
pub mod quantizations;
pub mod pattern;
pub mod lifecycle;
pub mod replay;


pub use data::*;
use crate::neuron_layout::linear::NeuronLayoutTagLinear;
use crate::neuron_models::model_basis::NeuronModel;

/// Quantization For the Memory type
pub trait NMMemoryFireHashingTrait:
    NeuronModel<
    NeuronLayoutTag =NeuronLayoutTagLinear,
    CorticalDataProperties = NMMemoryFireHashingDataCorticalProperties<Self>,
    CorticalDataInternal = NMMemoryFireHashingDataCorticalInternal<Self>,
    CorticalDataScratch = NMMemoryFireHashingDataCorticalScratch<Self>,
    CorticalDataVariance = NMMemoryFireHashingDataCorticalVariance<Self>,
    NeuronDataInternal = NMMemoryFireHashingDataNeuronInternal<Self>,
    NeuronDataScratch = NMMemoryFireHashingDataNeuronScratch<Self>,
    NeuronDataVariance = NMMemoryFireHashingDataNeuronVariance<Self>,
    QuantKind = NMMemoryFireHashingQuantKind,
>
{
    #[doc = " For handling timing"]
    type Period: ::feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;

    #[doc = " For how long a memory lasts, in bursts. Whole numbers, so that taking 1 off always shortens it"]
    type Lifespan: ::feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;

    #[doc = " For how many times in a row a neuron fired when recalled"]
    type FireCount: ::feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;

    #[doc = " For the most neurons an area is set to hold"]
    type NeuronCount: ::feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
}
