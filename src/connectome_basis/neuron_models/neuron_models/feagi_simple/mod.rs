//! The `FeagiSimple` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::feagi_simple`, and its burst engine dynamics

pub mod data;
pub mod neurogenesis;
pub mod quantizations;

use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind;

pub use data::*;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;

/// Quantization For the Feagi Simple type
pub trait NMFeagiSimpleTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagVoxel,
    CorticalDataProperties = NMFeagiSimpleDataCorticalProperties<Self>,
    CorticalDataInternal = NMFeagiSimpleDataCorticalInternal<Self>,
    CorticalDataScratch = NMFeagiSimpleDataCorticalScratch<Self>,
    CorticalDataVariance = NMFeagiSimpleDataCorticalVariance<Self>,
    NeuronDataInternal = NMFeagiSimpleDataNeuronInternal<Self>,
    NeuronDataScratch = NMFeagiSimpleDataNeuronScratch<Self>,
    NeuronDataVariance = NMFeagiSimpleDataNeuronVariance<Self>,
    QuantKind = NMFeagiSimpleQuantKind,
>
{
    #[doc = " For handling timing"]
    type Period: crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
}
