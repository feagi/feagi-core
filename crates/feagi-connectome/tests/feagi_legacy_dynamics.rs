#![cfg(feature = "burst-cpu")]

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use connectome_burst::burst_cpu::shared_structs::AreaDraws;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::{BurstDelta, Draw};

type FIQ = FeagiIndexQuantizationStandard;
type NM = NMFeagiLegacyQuantStandard32Bit;
type Properties = NMFeagiLegacyDataCorticalProperties<NM>;

fn potential(value: f32) -> CorticalAreaNeuronPotential<f32> {
    CorticalAreaNeuronPotential::new(value)
}

/// Fires at 1, keeps its charge without leaking, and has no refractory period
fn properties() -> Properties {
    NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::QUANT_ZERO,
        firing_threshold: potential(1.0),
        leak_coefficient: potential(0.0),
        leak_variability: potential(0.0),
        postsynaptic_current: potential(0.0),
        postsynaptic_current_max: potential(0.0),
        degeneration: potential(0.0),
        firing_threshold_limit: potential(0.0),
        excitability: potential(1.0),
        consecutive_fire_count_max: 0,
        snooze_period: Period::QUANT_ZERO,
        is_accumulating_charge: true,
    }
}

/// Runs a neuron for a burst per input. Gives if it fired ('1') or not ('_') in each, and the charge it
/// has left
fn run(properties: &Properties, inputs: &[f32]) -> (String, f32) {
    run_at_x(properties, 0.0, 0, inputs)
}

/// [`run`], of a neuron at position `x` of an area whose threshold goes up by `threshold_increment_x`
fn run_at_x(properties: &Properties, threshold_increment_x: f32, x: usize, inputs: &[f32]) -> (String, f32) {
    let layout = NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        4, 1, 1, 1,
    ]));
    let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(x);
    let cortical_variance = NMFeagiLegacyDataCorticalVariance::<NM> {
        firing_threshold_increment_x: potential(threshold_increment_x),
        firing_threshold_increment_y: potential(0.0),
        firing_threshold_increment_z: potential(0.0),
    };
    let mut variance = NM::generate_neuron_variance::<FIQ>(&index, &layout, &cortical_variance);
    let mut internal = NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ZERO };
    let mut charge = potential(0.0);

    let mut fires = String::new();
    for (burst, input) in inputs.iter().enumerate() {
        charge += potential(*input);
        let is_firing = <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> as NeuronCPUParallelDynamics<FIQ, NM>>::process_model_neuron_dynamics(
            &mut charge,
            &BurstDelta::default(),
            &layout,
            &index,
            properties,
            &Default::default(),
            &Default::default(),
            &mut internal,
            &mut Default::default(),
            &mut variance,
            &AreaDraws::new(Draw::from_seed(1).with(burst as u32), 2),
        );
        // The burst engine clears the charge of a neuron that fired, once its synapses read it
        if is_firing {
            charge = potential(0.0);
        }
        fires.push(if is_firing { '1' } else { '_' });
    }
    (fires, charge.deref())
}

#[test]
fn charge_accumulates_up_to_the_threshold() {
    assert_eq!(run(&properties(), &[0.25; 8]), ("___1___1".to_string(), 0.0));
    // Kept without any input, if it does not leak
    assert_eq!(run(&properties(), &[0.75, 0.0, 0.0, 0.25, 0.5]), ("___1_".to_string(), 0.5));

    let not_accumulating = Properties { is_accumulating_charge: false, ..properties() };
    assert_eq!(run(&not_accumulating, &[0.75, 0.75, 1.0, 0.75]), ("__1_".to_string(), 0.0));
}

/// V = V * (1 - leak) + input, where the charge left has the leak of the next burst applied already
#[test]
fn charge_leaks_every_burst() {
    let leaking = Properties { leak_coefficient: potential(0.5), ..properties() };
    assert_eq!(run(&leaking, &[0.5, 0.0, 0.0]), ("___".to_string(), 0.0625));
    // 0.75, then 0.375 + 0.75
    assert_eq!(run(&leaking, &[0.75, 0.75]), ("_1".to_string(), 0.0));
    // Never gets past twice the input
    assert_eq!(run(&leaking, &[0.375; 20]).0, "_".repeat(20));
}

#[test]
fn refractory_neurons_skip_bursts_and_lose_their_input() {
    let refractory = |period| Properties { refractory_period: Period::new(period), ..properties() };
    assert_eq!(run(&refractory(1.0), &[1.0; 7]).0, "1_1_1_1");
    assert_eq!(run(&refractory(2.0), &[1.0; 7]).0, "1__1__1");
    assert_eq!(run(&refractory(2.0), &[1.0, 0.75, 0.75, 0.75]), ("1___".to_string(), 0.75));
}

#[test]
fn neurons_only_fire_within_the_threshold_and_its_limit() {
    let limited = Properties { firing_threshold_limit: potential(2.0), is_accumulating_charge: false, ..properties() };
    assert_eq!(run(&limited, &[0.75, 1.0, 2.0, 2.25]).0, "_11_");

    // The threshold is 1 + 0.5 * 2
    assert_eq!(run_at_x(&limited, 0.5, 2, &[1.75, 2.0]).0, "_1");
}

#[test]
fn neurons_without_charge_never_fire() {
    let no_threshold = Properties { firing_threshold: potential(0.0), ..properties() };
    assert_eq!(run(&no_threshold, &[0.0, 0.25, 0.0, 0.25]).0, "_1_1");
}

#[test]
fn excitability_is_the_chance_to_fire() {
    let fires = |excitability| {
        let excitable = Properties { excitability: potential(excitability), ..properties() };
        run(&excitable, &[1.0; 10_000]).0.matches('1').count()
    };
    assert_eq!(fires(0.0), 0);
    assert_eq!(fires(1.0), 10_000);
    for excitability in [0.2, 0.5, 0.9] {
        let chance = fires(excitability) as f32 / 10_000.0;
        assert!((chance - excitability).abs() < 0.03, "{chance} instead of {excitability}");
    }
}
