//! The `ExclusivePower` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::exclusive_power`, and its burst engine dynamics
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;

pub mod data;
pub mod neurogenesis;
pub mod quantizations;

pub use data::*;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;

/// Quantization For the Exclusive Power type
pub trait NMExclusivePowerTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagVoxel,
    CorticalDataProperties = NMExclusivePowerDataCorticalProperties<Self>,
    CorticalDataInternal = NMExclusivePowerDataCorticalInternal<Self>,
    CorticalDataScratch = NMExclusivePowerDataCorticalScratch<Self>,
    CorticalDataVariance = NMExclusivePowerDataCorticalVariance<Self>,
    NeuronDataInternal = NMExclusivePowerDataNeuronInternal<Self>,
    NeuronDataScratch = NMExclusivePowerDataNeuronScratch<Self>,
    NeuronDataVariance = NMExclusivePowerDataNeuronVariance<Self>,
    QuantKind = NMExclusivePowerQuantKind,
>
{
}
