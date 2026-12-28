//! A second quantization of memory neurons, which exists only in the tests. Not a test of its own, because it is in a folder

use crate::connectome_basis::neuron_layout::linear::NeuronLayoutTagLinear;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::neurogenesis::FeagiLegacyMemoryScratchVarianceDefaults;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{
    NMFeagiLegacyMemoryQuantEnum, NMFeagiLegacyMemoryQuantKind,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalScratch,
    NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryDataNeuronScratch,
    NMFeagiLegacyMemoryDataNeuronVariance, NMFeagiLegacyMemoryTrait,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use half::f16;

/// `f16` potentials and periods
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Small;

impl MembranePotentialQuantization for Small {
    type MembranePotentialQuant = f16;
}

impl NMFeagiLegacyMemoryTrait for Small {
    type Period = f16;
    type FireCount = u16;
    type NeuronCount = u32;
}

impl NeuronModel for Small {
    const IS_TRAINABLE: bool = false;
    type NeuronLayoutTag = NeuronLayoutTagLinear;
    type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = FeagiLegacyMemoryScratchVarianceDefaults<FIQ, Self>;
    type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;
    type CorticalDataProperties = NMFeagiLegacyMemoryDataCorticalProperties<Self>;
    type CorticalDataInternal = NMFeagiLegacyMemoryDataCorticalInternal<Self>;
    type CorticalDataScratch = NMFeagiLegacyMemoryDataCorticalScratch<Self>;
    type CorticalDataVariance = NMFeagiLegacyMemoryDataCorticalVariance<Self>;
    type NeuronDataInternal = NMFeagiLegacyMemoryDataNeuronInternal<Self>;
    type NeuronDataScratch = NMFeagiLegacyMemoryDataNeuronScratch<Self>;
    type NeuronDataVariance = NMFeagiLegacyMemoryDataNeuronVariance<Self>;
    type QuantKind = NMFeagiLegacyMemoryQuantKind;
    // Stands in: the enums of the model have no variant for a type that only a test has, and nothing here asks for one
    const QUANT_KIND: Self::QuantKind = NMFeagiLegacyMemoryQuantKind::Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit);
    type QuantEnum<P: NMPayloadTag> = NMFeagiLegacyMemoryQuantEnum<P>;

    fn wrap<P: NMPayloadTag>(_data: P::Of<Self>) -> NMFeagiLegacyMemoryQuantEnum<P> {
        unimplemented!()
    }

    fn try_unwrap<P: NMPayloadTag>(
        _quant_enum: NMFeagiLegacyMemoryQuantEnum<P>,
    ) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMFeagiLegacyMemoryQuantKind>> {
        unimplemented!()
    }
}
