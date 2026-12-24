//! A second quantization of memory neurons, which exists only in the tests. Not a test of its own, because it is in a folder

use connectome_basis::neuron_layout::linear::NeuronLayoutTagLinear;
use connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::neurogenesis::MemoryFireHashingScratchVarianceDefaults;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::{
    NMMemoryFireHashingQuantEnum, NMMemoryFireHashingQuantKind,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::{
    NMMemoryFireHashingDataCorticalInternal, NMMemoryFireHashingDataCorticalProperties, NMMemoryFireHashingDataCorticalScratch,
    NMMemoryFireHashingDataCorticalVariance, NMMemoryFireHashingDataNeuronInternal, NMMemoryFireHashingDataNeuronScratch,
    NMMemoryFireHashingDataNeuronVariance, NMMemoryFireHashingTrait,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use half::f16;

/// `f16` potentials and periods, and `u16` lifespans
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Small;

impl MembranePotentialQuantization for Small {
    type MembranePotentialQuant = f16;
}

impl NMMemoryFireHashingTrait for Small {
    type Period = f16;
    type FireCount = u16;
    type NeuronCount = u32;
    type Lifespan = u16;
}

impl NeuronModel for Small {
    type NeuronLayoutTag = NeuronLayoutTagLinear;
    type NeurogenesisScratchVarianceDefaults<FIQ: FeagiIndexQuantization> = MemoryFireHashingScratchVarianceDefaults<FIQ, Self>;
    type NeurogenesisByGenerator<FIQ: FeagiIndexQuantization> = NeurogenesisGeneratorUniformDefault<FIQ, Self>;
    type CorticalDataProperties = NMMemoryFireHashingDataCorticalProperties<Self>;
    type CorticalDataInternal = NMMemoryFireHashingDataCorticalInternal<Self>;
    type CorticalDataScratch = NMMemoryFireHashingDataCorticalScratch<Self>;
    type CorticalDataVariance = NMMemoryFireHashingDataCorticalVariance<Self>;
    type NeuronDataInternal = NMMemoryFireHashingDataNeuronInternal<Self>;
    type NeuronDataScratch = NMMemoryFireHashingDataNeuronScratch<Self>;
    type NeuronDataVariance = NMMemoryFireHashingDataNeuronVariance<Self>;
    type QuantKind = NMMemoryFireHashingQuantKind;
    // Stands in: the enums of the model have no variant for a type that only a test has, and nothing here asks for one
    const QUANT_KIND: Self::QuantKind = NMMemoryFireHashingQuantKind::Standard32Bit(NMMemoryFireHashingQuantStandard32Bit);
    type QuantEnum<P: NMPayloadTag> = NMMemoryFireHashingQuantEnum<P>;

    fn wrap<P: NMPayloadTag>(_data: P::Of<Self>) -> NMMemoryFireHashingQuantEnum<P> {
        unimplemented!()
    }

    fn try_unwrap<P: NMPayloadTag>(
        _quant_enum: NMMemoryFireHashingQuantEnum<P>,
    ) -> Result<P::Of<Self>, NeuronModelEnumConversionError<NMMemoryFireHashingQuantKind>> {
        unimplemented!()
    }
}
