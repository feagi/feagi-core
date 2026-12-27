//! The number types of memory neurons come from their model: a long rest is kept in full, and another
//! quantization, which exists only here, gets converted values or an error

use crate::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs::{NeuronRandom, SeededRandom};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{MemoryNeuron, MemoryNeuronState};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    wrapped, NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalScratch,
    NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryDataNeuronScratch, NMFeagiLegacyMemoryDataNeuronVariance,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::connectome_basis::spike_train::SpikeTrain;
use core::num::NonZeroU16;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::DataValueQuantizationError;
use crate::basis::BurstDelta;
use half::f16;

#[path = "memory_support/small.rs"]
mod small;
use small::Small;

type Fiq = FeagiIndexQuantizationLegacy;
type Model = NMFeagiLegacyMemoryQuantStandard32Bit;

fn properties(initial_lifespan: u32, rest: f32, snooze: f32) -> NMFeagiLegacyMemoryDataCorticalProperties<Model> {
    let potential = CorticalAreaNeuronPotential::new;
    NMFeagiLegacyMemoryDataCorticalProperties::new(
        NonZeroU16::MIN,
        wrapped::Period::new(initial_lifespan as f32),
        wrapped::Period::new(1.0),
        wrapped::Period::new(100.0),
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
    let internal = NMFeagiLegacyMemoryDataCorticalInternal::<Model>::default();
    let mut neuron = NMFeagiLegacyMemoryDataNeuronInternal::<Model>::default();
    neuron.memory.state = MemoryNeuronState::LongTerm;
    let fires = |neuron: &mut NMFeagiLegacyMemoryDataNeuronInternal<Model>| {
        let mut input = CorticalAreaNeuronPotential::new(1.0);
        <CPUParallelNeuronDynamics<Fiq, NMFeagiLegacyMemoryQuantKind> as NeuronCPUParallelDynamics<Fiq, Model>>::process_model_neuron_dynamics(
            &mut input,
            &BurstDelta::default(),
            &layout,
            &index,
            &properties,
            &internal,
            &NMFeagiLegacyMemoryDataCorticalScratch::new(),
            &(),
            neuron,
            &mut NMFeagiLegacyMemoryDataNeuronScratch::new(),
            &mut NMFeagiLegacyMemoryDataNeuronVariance::new(),
            || SpikeTrain::new(&[]),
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
    assert_eq!(small.initial_lifespan, wrapped::Period::new(f16::from_f32(9.0)));
    assert_eq!(small.longterm_threshold, wrapped::Period::new(f16::from_f32(100.0)));
    assert_eq!(small.refractory_period, wrapped::Period::new(f16::from_f32(5.0)));
    assert_eq!(small.snooze_period, wrapped::Period::new(f16::from_f32(2.0)));

    let mut neuron = NMFeagiLegacyMemoryDataNeuronInternal::<Model>::default();
    neuron.memory.lifespan = wrapped::Period::new(2_048.0);
    neuron.refractory_countdown = wrapped::Period::new(3.0);
    let small = neuron.requantize::<Small>().unwrap();
    assert_eq!(small.memory.lifespan, wrapped::Period::new(f16::from_f32(2_048.0)));
    assert_eq!(small.refractory_countdown, wrapped::Period::new(f16::from_f32(3.0)));
    assert_eq!(small.requantize::<Model>().unwrap(), neuron);
}

#[test]
fn a_value_that_does_not_fit_is_an_error() {
    assert!(properties(70_000, 0.0, 0.0).requantize::<Small>().is_err());
    // One above the highest number `f16` counts exactly. It would convert to a finite number, so it is the limit that refuses it
    assert!(properties(2_048, 0.0, 0.0).requantize::<Small>().is_ok());
    assert!(matches!(
        properties(2_049, 0.0, 0.0).requantize::<Small>(),
        Err(DataValueQuantizationError::QuantizationOutOfRange)
    ));
    assert!(properties(9, 70_000.0, 0.0).requantize::<Small>().is_err());
    assert!(properties(9, 0.0, 70_000.0).requantize::<Small>().is_err());
    // The same quantization refuses what is above its own limit
    assert!(properties(1 << 25, 0.0, 0.0).requantize::<Model>().is_err());
    let mut memory = MemoryNeuron::<Model>::default();
    memory.initial_lifespan = wrapped::Period::new(70_000.0);
    assert!(memory.requantize::<Small>().is_err());
    let mut neuron = NMFeagiLegacyMemoryDataNeuronInternal::<Model>::default();
    neuron.refractory_countdown = wrapped::Period::new(70_000.0);
    assert!(neuron.requantize::<Small>().is_err());
}
