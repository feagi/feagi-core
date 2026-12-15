//! The `FeagiAdvanced` neuron model: its generated quantization items, reached through
//! `connectome_basis::neuron_model::feagi_advanced`, and its burst engine dynamics
use crate::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;

pub mod data;
pub mod neurogenesis;
pub mod quantizations;
pub use data::*;
use crate::neuron_models::model_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::neuron_models::model_basis::NeuronModel;

/// The main neuron model used by FEAGI, effectively an extended LIF model
pub trait NMFeagiAdvancedTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagVoxel,
    CorticalDataProperties = NMFeagiAdvancedDataCorticalProperties<Self>,
    CorticalDataInternal = NMFeagiAdvancedDataCorticalInternal<Self>,
    CorticalDataScratch = NMFeagiAdvancedDataCorticalScratch<Self>,
    CorticalDataVariance = NMFeagiAdvancedDataCorticalVariance<Self>,
    NeuronDataInternal = NMFeagiAdvancedDataNeuronInternal<Self>,
    NeuronDataScratch = NMFeagiAdvancedDataNeuronScratch<Self>,
    NeuronDataVariance = NMFeagiAdvancedDataNeuronVariance<Self>,
    QuantKind = NMFeagiAdvancedQuantKind,
>
{
    #[doc = "For handling timing"]
    type Period: ::feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
}
