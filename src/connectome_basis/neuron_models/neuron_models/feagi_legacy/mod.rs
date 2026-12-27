//! THis neuron model is built to more closely resemble the legacy feagi model, even if there are
//! inefficiencies with this architecture. This is meant as a stepping stone
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;

pub mod data;
pub mod leak_regulation;
pub mod neurogenesis;
pub mod quantizations;
pub use data::*;
use crate::connectome_basis::modulation::ModulatorKind;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;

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
    type Period: crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
    #[doc = "For the limit of fires in a row, and their count"]
    type FireCount: crate::basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
}
