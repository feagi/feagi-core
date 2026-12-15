//! The `MemoryFireHashing` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::memory_fire_hashing`, and its burst engine dynamics
use crate::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;

pub mod data;
pub mod neurogenesis;
pub mod quantizations;


pub use data::*;
use crate::neuron_models::model_basis::neuron_layout::single_stepped_dynamic::NeuronLayoutTagSingleSteppedDynamic;
use crate::neuron_models::model_basis::NeuronModel;

/// Quantization For the Memory type
pub trait NMMemoryFireHashingTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagSingleSteppedDynamic,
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
}
