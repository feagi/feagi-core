//! The `ExclusiveDeath` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::exclusive_death`, and its burst engine dynamics

pub mod data;
pub mod neurogenesis;
pub mod quantizations;

pub use data::*;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;

/// Quantization For the Exclusive Death type
pub trait NMExclusiveDeathTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagVoxel,
    CorticalDataProperties = NMExclusiveDeathDataCorticalProperties<Self>,
    CorticalDataInternal = NMExclusiveDeathDataCorticalInternal<Self>,
    CorticalDataScratch = NMExclusiveDeathDataCorticalScratch<Self>,
    CorticalDataVariance = NMExclusiveDeathDataCorticalVariance<Self>,
    NeuronDataInternal = NMExclusiveDeathDataNeuronInternal<Self>,
    NeuronDataScratch = NMExclusiveDeathDataNeuronScratch<Self>,
    NeuronDataVariance = NMExclusiveDeathDataNeuronVariance<Self>,
    QuantKind = NMExclusiveDeathQuantKind,
>
{
}
