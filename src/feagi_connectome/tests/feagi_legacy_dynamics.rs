#![cfg(feature = "burst-cpu")]

use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalScratch, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal, NMFeagiLegacyDataNeuronScratch,
    NMFeagiLegacyDataNeuronVariance,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_burst::burst_cpu::modulator_dynamics::ModulationLevels;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::feagi_legacy::spike_train_bursts;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::feagi_legacy::FeagiLegacyAreaState;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::connectome_burst::burst_cpu::shared_structs::{NeuronRandom, SeededRandom};
use crate::connectome_burst::burst_cpu::spike_train::fires_in_a_row;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::basis::BurstDelta;

type FIQ = FeagiIndexQuantizationStandard;
type NM = NMFeagiLegacyQuantStandard32Bit;
type Properties = NMFeagiLegacyDataCorticalProperties<NM>;
type Dynamics = CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind>;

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
        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
        homeostat: None,
    }
}

/// The cortical scratch of an area with these properties and no modulators, and what the engine keeps of it, as the engine fills them
/// before the neurons run
fn cortical_state(layout: &NeuronLayoutVoxel<FIQ>, properties: &Properties) -> (NMFeagiLegacyDataCorticalScratch<NM>, FeagiLegacyAreaState<NM>) {
    let mut scratch = Default::default();
    let no_modulators = ModulationLevels::new(&[], &[0, 0], &[]).list(ModulatorListIndex::NONE);
    let mut area_state = Default::default();
    <Dynamics as NeuronCPUParallelDynamics<FIQ, NM>>::process_model_cortical_area_dynamics(layout, no_modulators, properties, &mut Default::default(), &mut scratch, &mut area_state);
    (scratch, area_state)
}

/// Bursts a neuron of these tests keeps of what it did. Enough for every fire limit here
const TRAIN_WORDS: usize = 4;

/// One neuron over many bursts. Keeps its scratch, and its spike train as the firing phase does
struct Neuron {
    layout: NeuronLayoutVoxel<FIQ>,
    index: CorticalAreaNeuronLocalIndex<u32>,
    variance: NMFeagiLegacyDataNeuronVariance<NM>,
    internal: NMFeagiLegacyDataNeuronInternal<NM>,
    scratch: NMFeagiLegacyDataNeuronScratch<NM>,
    train: [u32; TRAIN_WORDS],
    charge: CorticalAreaNeuronPotential<f32>,
    burst: u32,
}

impl Neuron {
    /// A neuron at position `x` of an area whose threshold goes up by `threshold_increment_x`
    fn at_x(threshold_increment_x: f32, x: usize) -> Self {
        let layout = NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(
            DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([4, 1, 1, 1]),
        );
        let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(x);
        let cortical_variance = NMFeagiLegacyDataCorticalVariance::<NM> {
            firing_threshold_increment_x: potential(threshold_increment_x),
            firing_threshold_increment_y: potential(0.0),
            firing_threshold_increment_z: potential(0.0),
        };
        let variance = NM::generate_neuron_variance::<FIQ>(&index, &layout, &cortical_variance);
        Self {
            layout,
            index,
            variance,
            internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
            scratch: Default::default(),
            train: [0; TRAIN_WORDS],
            charge: potential(0.0),
            burst: 0,
        }
    }

    /// Runs a burst. A burst with input 0 is one without input, which goes through its own function
    fn burst(&mut self, properties: &Properties, input: f32) -> bool {
        let (cortical_scratch, area_state) = cortical_state(&self.layout, properties);
        let is_firing = if input == 0.0 {
            <Dynamics as NeuronCPUParallelDynamics<FIQ, NM>>::process_model_neuron_without_input(
                &mut self.charge,
                properties,
                &cortical_scratch,
                &area_state,
                &mut self.internal,
                &mut self.scratch,
                || SpikeTrain::new(&self.train),
            );
            false
        } else {
            self.charge += potential(input);
            <Dynamics as NeuronCPUParallelDynamics<FIQ, NM>>::process_model_neuron_dynamics(
                &mut self.charge,
                &BurstDelta::default(),
                &self.layout,
                &self.index,
                properties,
                &Default::default(),
                &cortical_scratch,
                &area_state,
                &mut self.internal,
                &mut self.scratch,
                &mut self.variance,
                || SpikeTrain::new(&self.train),
                NeuronRandom::new(SeededRandom::from_seed(1).with(self.burst), self.index.quant_to_usize()),
            )
        };
        self.burst += 1;
        push_burst(&mut self.train, is_firing);
        // The burst engine clears the charge of a neuron that fired, once its synapses read it
        if is_firing {
            self.charge = potential(0.0);
        }
        is_firing
    }
}

/// Runs a neuron for a burst per input. Gives if it fired ('1') or not ('_') in each, and the charge it
/// has left
fn run(properties: &Properties, inputs: &[f32]) -> (String, f32) {
    run_at_x(properties, 0.0, 0, inputs)
}

/// [`run`], of a neuron at position `x` of an area whose threshold goes up by `threshold_increment_x`
fn run_at_x(properties: &Properties, threshold_increment_x: f32, x: usize, inputs: &[f32]) -> (String, f32) {
    let mut neuron = Neuron::at_x(threshold_increment_x, x);
    let fires = inputs.iter().map(|input| if neuron.burst(properties, *input) { '1' } else { '_' }).collect();
    (fires, neuron.charge.deref())
}

/// What the firing phase does with a train after a burst: the newest burst goes in at bit 0
fn push_burst(train: &mut [u32], is_firing: bool) {
    let mut carry = u32::from(is_firing);
    for word in train {
        let next = *word >> 31;
        *word = (*word << 1) | carry;
        carry = next;
    }
}

/// [`run`], giving the fires in a row after each burst as well, as the next burst reads them from the train
fn run_counting(properties: &Properties, inputs: &[f32]) -> (String, Vec<u32>) {
    let mut neuron = Neuron::at_x(0.0, 0);
    let mut counts = Vec::new();
    let fires = inputs
        .iter()
        .map(|input| {
            let is_firing = neuron.burst(properties, *input);
            let spacing = properties.refractory_period.quant_to_f32().ceil() as usize + 1;
            counts.push(fires_in_a_row(SpikeTrain::new(&neuron.train), spacing as f32, properties.consecutive_fire_count_max));
            if is_firing { '1' } else { '_' }
        })
        .collect();
    (fires, counts)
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

//region Fire limit and snooze

/// A limit of 3 and nothing to rest or snooze with: 3 fires, then the one burst of the pause. The charge of
/// that burst is kept (the neuron accumulates), so the burst after it fires again
#[test]
fn a_fire_limit_pauses_for_a_single_burst() {
    let limited = Properties { consecutive_fire_count_max: 3, ..properties() };
    assert_eq!(run(&limited, &[1.0; 8]).0, "111_111_");
}

/// 1 fire, 1 rest, 1 fire, 1 rest, 1 fire (the third) which adds the snooze of 2 to the rest of 1, 3 bursts
#[test]
fn a_fire_limit_snoozes_after_the_rest() {
    let limited = Properties { consecutive_fire_count_max: 3, refractory_period: Period::new(1.0), snooze_period: Period::new(2.0), ..properties() };
    assert_eq!(run(&limited, &[1.0; 16]).0, "1_1_1___1_1_1___");
}

/// A rest without snooze that ends at the limit ends the run, so the limit never blocks and no spike train is needed.
#[test]
fn a_rest_without_a_snooze_makes_the_limit_do_nothing() {
    let limited = Properties { consecutive_fire_count_max: 3, refractory_period: Period::new(1.0), ..properties() };
    assert_eq!(run(&limited, &[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]).0, "1_1_1_1_1");
    assert_eq!(spike_train_bursts::<NM>(&limited), 0);
    // With a snooze it needs 3 fires, 2 bursts apart
    assert_eq!(
        spike_train_bursts::<NM>(&Properties {
            snooze_period: Period::new(1.0),
            ..limited
        }),
        6
    );
    assert_eq!(
        spike_train_bursts::<NM>(&Properties {
            snooze_period: Period::new(1.0),
            refractory_period: Period::QUANT_ZERO,
            ..limited
        }),
        3
    );
    // A rest of 1.5 lasts 2 bursts, as the countdown goes on while it is above 0. With the snooze of 1 it lasts 3
    let fractional = Properties {
        refractory_period: Period::new(1.5),
        snooze_period: Period::new(1.0),
        ..limited
    };
    assert_eq!(spike_train_bursts::<NM>(&fractional), 9);
    assert_eq!(run(&fractional, &[1.0; 14]).0, "1__1__1___1__1");
}

/// A burst without input in which the neuron does not rest ends the run
#[test]
fn a_quiet_burst_ends_a_run() {
    let limited = Properties { consecutive_fire_count_max: 3, ..properties() };
    let (fires, counts) = run_counting(&limited, &[1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!(fires, "11_111_");
    assert_eq!(counts, [1, 2, 0, 1, 2, 3, 0]);
}

/// The neuron that is blocked by its limit did not fire, so it leaks or clears its charge like any other
#[test]
fn a_blocked_neuron_keeps_and_leaks_its_charge_if_it_accumulates() {
    let limited = Properties { consecutive_fire_count_max: 3, leak_coefficient: potential(0.5), ..properties() };
    // The 4th input of 1 is blocked and half of it stays
    assert_eq!(run(&limited, &[1.0; 4]), ("111_".to_string(), 0.5));
    let not_accumulating = Properties { is_accumulating_charge: false, ..limited };
    assert_eq!(run(&not_accumulating, &[1.0; 4]), ("111_".to_string(), 0.0));
}

/// A neuron at its limit is blocked whatever chance says; the count never exceeds the limit and resets on a burst without a fire.
#[test]
fn the_limit_comes_before_chance_and_no_luck_starts_the_count_again() {
    let limited = Properties { consecutive_fire_count_max: 2, excitability: potential(0.5), is_accumulating_charge: false, ..properties() };
    let (fires, counts) = run_counting(&limited, &[1.0; 4_000]);
    let mut before = 0;
    for (fire, count) in fires.chars().zip(counts) {
        if fire == '1' {
            assert!(before < 2, "fired at the limit");
            assert_eq!(count, before + 1);
        } else {
            assert_eq!(count, 0, "a burst without a fire must leave the count at 0");
        }
        before = count;
    }
    // Some of each happened, so the checks above had something to check
    assert!(fires.contains("11_"), "a run of 2 ended");
    assert!(fires.contains("_1_"), "a fire lasted a single burst, so the count started again with luck");
    assert!(fires.contains("_11"), "a run of 2 started after a burst without fire");
}

/// A limit of 0 is no limit, and its count is never touched
#[test]
fn without_a_fire_limit_a_neuron_never_pauses() {
    let (fires, counts) = run_counting(&properties(), &[1.0; 100]);
    assert_eq!(fires, "1".repeat(100));
    assert!(counts.iter().all(|count| *count == 0));
}

//endregion

//region Without input

/// Neurons that rest while no input arrives lose nothing of the rest, and the charge of one that doesn't
/// leaks every burst
#[test]
fn quiet_bursts_leak_the_charge_and_count_the_rest_down() {
    let leaking = Properties { leak_coefficient: potential(0.5), refractory_period: Period::new(2.0), ..properties() };
    let mut neuron = Neuron::at_x(0.0, 0);
    assert!(neuron.burst(&leaking, 1.0));
    assert!(!neuron.burst(&leaking, 0.0));
    assert!(neuron.internal.refractory_countdown == Period::new(1.0));
    assert!(!neuron.burst(&leaking, 0.0));
    assert!(neuron.internal.refractory_countdown == Period::QUANT_ZERO);
    // Not resting anymore
    assert!(!neuron.burst(&leaking, 0.5));
    assert!(!neuron.burst(&leaking, 0.0));
    assert_eq!(neuron.charge.deref(), 0.125);
}

//endregion
