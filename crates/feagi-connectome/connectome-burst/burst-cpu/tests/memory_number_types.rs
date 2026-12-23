//! The number types of memory neurons come from their model: a long rest is kept in full, and another
//! quantization, which exists only here, gets converted values or an error

use burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use burst_cpu::shared_structs::{NeuronRandom, SeededRandom};
use connectome_basis::neuron_layout::linear::{NeuronLayoutLinear, NeuronLayoutTagLinear};
use connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryNeuron, MemoryNeuronState};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::neurogenesis::MemoryFireHashingScratchVarianceDefaults;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::{
    NMMemoryFireHashingQuantEnum, NMMemoryFireHashingQuantKind,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::{
    wrapped, NMMemoryFireHashingDataCorticalInternal, NMMemoryFireHashingDataCorticalProperties, NMMemoryFireHashingDataCorticalScratch,
    NMMemoryFireHashingDataCorticalVariance, NMMemoryFireHashingDataNeuronInternal, NMMemoryFireHashingDataNeuronScratch,
    NMMemoryFireHashingDataNeuronVariance, NMMemoryFireHashingTrait,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NeuronModelEnumConversionError;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy, MembranePotentialQuantization};
use connectome_basis::spike_train::SpikeTrain;
use core::num::NonZeroU16;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::BurstDelta;
use half::f16;

type Fiq = FeagiIndexQuantizationLegacy;
type Model = NMMemoryFireHashingQuantStandard32Bit;

//region A Smaller Quantization

/// `f16` potentials and periods, and `u16` lifespans
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
struct Small;

impl MembranePotentialQuantization for Small {
    type MembranePotentialQuant = f16;
}

impl NMMemoryFireHashingTrait for Small {
    type Period = f16;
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

//endregion

fn properties(initial_lifespan: u32, rest: f32, snooze: f32) -> NMMemoryFireHashingDataCorticalProperties<Model> {
    let potential = CorticalAreaNeuronPotential::new;
    NMMemoryFireHashingDataCorticalProperties::new(
        NonZeroU16::MIN,
        wrapped::Lifespan::new(initial_lifespan),
        wrapped::Lifespan::new(1),
        wrapped::Lifespan::new(100),
        None,
        true,
        potential(1.5),
        potential(1.0),
        potential(0.0),
        wrapped::Period::new(rest),
        1,
        wrapped::Period::new(snooze),
    )
}

/// The previous form of these settings cut a rest plus snooze off at 65,535 bursts
#[test]
fn a_rest_and_snooze_above_65_535_bursts_run_in_full() {
    let properties = properties(9, 40_000.0, 40_000.0);
    let layout = NeuronLayoutLinear::<Fiq>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(1));
    let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0);
    let internal = NMMemoryFireHashingDataCorticalInternal::<Model>::default();
    let mut neuron = NMMemoryFireHashingDataNeuronInternal::<Model>::default();
    neuron.memory.state = MemoryNeuronState::LongTerm;
    let fires = |neuron: &mut NMMemoryFireHashingDataNeuronInternal<Model>| {
        let mut input = CorticalAreaNeuronPotential::new(1.0);
        <CPUParallelNeuronDynamics<Fiq, NMMemoryFireHashingQuantKind> as NeuronCPUParallelDynamics<Fiq, Model>>::process_model_neuron_dynamics(
            &mut input,
            &BurstDelta::default(),
            &layout,
            &index,
            &properties,
            &internal,
            &NMMemoryFireHashingDataCorticalScratch::new(),
            neuron,
            &mut NMMemoryFireHashingDataNeuronScratch::new(),
            &mut NMMemoryFireHashingDataNeuronVariance::new(),
            SpikeTrain::new(&[]),
            NeuronRandom::new(SeededRandom::from_seed(0), 0),
        )
    };
    assert!(fires(&mut neuron));
    assert_eq!(neuron.refractory_countdown, wrapped::Period::new(80_000.0));
    for burst in 0..80_000 {
        assert!(!fires(&mut neuron), "burst {burst}");
    }
    assert!(fires(&mut neuron));
}

#[test]
fn settings_and_neurons_are_converted_to_another_quantization() {
    let small = properties(9, 5.0, 2.0).requantize::<Small>().unwrap();
    assert_eq!(small.initial_lifespan, wrapped::Lifespan::new(9u16));
    assert_eq!(small.longterm_threshold, wrapped::Lifespan::new(100u16));
    assert_eq!(small.refractory_period, wrapped::Period::new(f16::from_f32(5.0)));
    assert_eq!(small.snooze_period, wrapped::Period::new(f16::from_f32(2.0)));

    let mut neuron = NMMemoryFireHashingDataNeuronInternal::<Model>::default();
    neuron.memory.lifespan = wrapped::Lifespan::new(65_535);
    neuron.refractory_countdown = wrapped::Period::new(3.0);
    let small = neuron.requantize::<Small>().unwrap();
    assert_eq!(small.memory.lifespan, wrapped::Lifespan::new(u16::MAX));
    assert_eq!(small.refractory_countdown, wrapped::Period::new(f16::from_f32(3.0)));
    assert_eq!(small.requantize::<Model>().unwrap(), neuron);
}

#[test]
fn a_value_that_does_not_fit_is_an_error() {
    assert!(properties(70_000, 0.0, 0.0).requantize::<Small>().is_err());
    assert!(properties(9, 70_000.0, 0.0).requantize::<Small>().is_err());
    assert!(properties(9, 0.0, 70_000.0).requantize::<Small>().is_err());
    let mut memory = MemoryNeuron::<Model>::default();
    memory.initial_lifespan = wrapped::Lifespan::new(70_000);
    assert!(memory.requantize::<Small>().is_err());
    let mut neuron = NMMemoryFireHashingDataNeuronInternal::<Model>::default();
    neuron.refractory_countdown = wrapped::Period::new(70_000.0);
    assert!(neuron.requantize::<Small>().is_err());
}
