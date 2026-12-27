//! THis neuron model is built to more closely resemble the legacy feagi model, even if there are
//! inefficiencies with this architecture. This is meant as a stepping stone
use crate::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;

pub mod data;
pub mod leak_regulation;
pub mod neurogenesis;
pub mod quantizations;
pub use data::*;
use crate::modulation::ModulatorKind;
use crate::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::neuron_models::model_basis::NeuronModel;

/// The kinds of modulators an area of this model can list
pub const MODULATOR_KINDS: &[ModulatorKind] =
    &[ModulatorKind::FiringThreshold, ModulatorKind::Leak, ModulatorKind::ConstantLeak, ModulatorKind::FiringProbability];

/// The main neuron model used by FEAGI, effectively an extended LIF model
pub trait NMFeagiLegacyTrait:
    NeuronModel<
    NeuronLayoutTag = NeuronLayoutTagVoxel,
    CorticalDataProperties = NMFeagiLegacyDataCorticalProperties<Self>,
    CorticalDataInternal = NMFeagiLegacyDataCorticalInternal<Self>,
    CorticalDataScratch = NMFeagiLegacyDataCorticalScratch<Self>,
    CorticalDataVariance = NMFeagiLegacyDataCorticalVariance<Self>,
    NeuronDataInternal = NMFeagiLegacyDataNeuronInternal<Self>,
    NeuronDataScratch = NMFeagiLegacyDataNeuronScratch<Self>,
    NeuronDataVariance = NMFeagiLegacyDataNeuronVariance<Self>,
    QuantKind = NMFeagiLegacyQuantKind,
>
{
    #[doc = "For handling timing"]
    type Period: ::feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
    #[doc = "For the limit of fires in a row, and their count"]
    type FireCount: ::feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
}
