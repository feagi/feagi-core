//! The rules of the ESP32-S3 engine against those of `burst-cpu`, bit for bit (-0.0 equals 0.0), in areas with random
//! settings and connections to themselves. The CPU side calls the rules per neuron and synapse, as its engine does
#![cfg(feature = "burst-cpu")]

use crate::burst_cpu::modulator_dynamics::{ModulationLevels, ModulatorList};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy as cpu_legacy;
use crate::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs as cpu;
use crate::burst_cpu::synapse_cpu_parallel_dynamics::{CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use crate::burst_esp32::esp_32_s3::neuron_block::{mark_neuron, NeuronMask, NEURONS_PER_BLOCK};
use crate::burst_esp32::esp_32_s3::neuron_model_dynamics as s3;
use crate::burst_esp32::esp_32_s3::neuron_model_dynamics::feagi_legacy as s3_legacy;
use crate::burst_esp32::esp_32_s3::neuron_model_dynamics::{NeuronS3Dynamics, S3NeuronDynamics};
use crate::burst_esp32::esp_32_s3::potential_loops::PotentialLoops;
use crate::burst_esp32::esp_32_s3::seeded_random::SeededRandom;
use crate::burst_esp32::esp_32_s3::spike_train::{add_burst, fires_in_a_row, fires_in_a_word, with_fires};
use crate::burst_esp32::esp_32_s3::synapse_dynamics::{AreaInputs, S3Row, S3SynapseDynamics, SynapseS3Dynamics};
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalScratch,
    NMExclusivePowerDataNeuronInternal, NMExclusivePowerDataNeuronScratch, NMExclusivePowerDataNeuronVariance,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalInternal, NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalScratch, NMFeagiLegacyDataNeuronInternal,
    NMFeagiLegacyDataNeuronScratch, NMFeagiLegacyDataNeuronVariance,
};
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationStandard};
use crate::connectome_basis::spike_train::{SpikeTrain, BURSTS_PER_WORD};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantDefinition, V2VMultiplier,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::basis::BurstIndex;

type Fiq = FeagiIndexQuantizationStandard;
type Legacy = NMFeagiLegacyQuantStandard32Bit;
type Power = NMExclusivePowerQuantFloat32;
type Multiplier = SMV2VMultiplierFloat32Definition;
type Potential = CorticalAreaNeuronPotential<f32>;
type LocalIndex = CorticalAreaNeuronLocalIndex<<Fiq as FeagiIndexQuantization>::NeuronIndexCountQuant>;
type CpuLegacy = CPUParallelNeuronDynamics<Fiq, NMFeagiLegacyQuantKind>;
type CpuPower = CPUParallelNeuronDynamics<Fiq, NMExclusivePowerQuantKind>;
type CpuSynapse = CPUParallelSynapseDynamics<Fiq, SMV2VMultiplierQuantDefinition>;
type S3Legacy = S3NeuronDynamics<Fiq, NMFeagiLegacyQuantKind>;
type S3Power = S3NeuronDynamics<Fiq, NMExclusivePowerQuantKind>;
type S3Synapse = S3SynapseDynamics<Fiq, SMV2VMultiplierQuantDefinition>;
type Properties = NMFeagiLegacyDataCorticalProperties<Legacy>;

const SEED: u64 = 0x5EED_0FFE_461D;
const CASES_NORMAL: u32 = 5_000;
const CASES_LARGE: u32 = 200_000;

//region Random cases

/// SplitMix64
struct Random(u64);

impl Random {
    fn of_case(index: u32) -> Self {
        Self(SEED ^ u64::from(index).wrapping_mul(0xD6E8_FEB8_6659_FD93))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }

    /// Mostly values that meet each other exactly, so that edges are hit
    fn value(&mut self) -> f32 {
        const EDGES: [f32; 18] = [
            0.0, -0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0, -0.5, -1.0, -2.0, 0.1, 0.7, 1e-3, 1e-37, 0.3, 4.0,
        ];
        if self.chance(70) {
            self.pick(&EDGES)
        } else {
            (self.unit() - 0.4) * 8.0
        }
    }

    fn period(&mut self) -> f32 {
        const PERIODS: [f32; 14] = [0.0, 0.0, 0.0, -0.0, 1.0, 2.0, 3.0, 0.5, 1.5, 2.2, 0.001, -1.0, -0.5, -2.5];
        if self.chance(85) {
            self.pick(&PERIODS)
        } else {
            (self.unit() - 0.3) * 6.0
        }
    }
}

fn properties(random: &mut Random) -> Properties {
    let potential = Potential::new;
    let threshold = if random.chance(15) { 0.0 } else { random.value() };
    let limit = match random.below(5) {
        0 => threshold,
        1 => threshold + random.pick(&[0.0, 0.5, 1.0, 2.0]),
        2 => random.value(),
        _ => 0.0,
    };
    let (leak, excitability) = (random.unit(), random.unit());
    let mut fire_limit = random.pick(&[0u32, 0, 1, 1, 2, 2, 3, 5, 31, 33, 100]);
    let mut rest = random.period();
    let snooze = random.period();
    // Spike trains have to reach over the whole limit, so extreme ones are given where the CPU engine needs none
    if random.chance(2) {
        fire_limit = 0;
        rest = 1e9;
    } else if random.chance(2) && rest > 0.0 && snooze == 0.0 {
        fire_limit = u32::MAX;
    }
    NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::new(rest),
        firing_threshold: potential(threshold),
        leak_coefficient: potential(random.pick(&[0.0, 0.0, 1.0, 0.5, 0.25, 0.999, leak])),
        leak_variability: potential(0.0),
        postsynaptic_current: potential(random.value()),
        postsynaptic_current_max: potential(0.0),
        degeneration: potential(0.0),
        firing_threshold_limit: potential(limit),
        excitability: potential(random.pick(&[0.0, 0.5, 0.9989, 0.999, 1.0, 1.0, 1.0, 1.0, excitability, 0.1, -0.5, 1.5])),
        consecutive_fire_count_max: fire_limit,
        snooze_period: Period::new(snooze),
        is_accumulating_charge: random.chance(60),
        // The engine refuses anything else
        constant_leak: potential(0.0),
        homeostat: None,
    }
}

enum Shape {
    /// The first destination and how many, per source neuron
    InARow(Vec<(usize, usize)>),
    /// Per source neuron. A neuron can be in it more than once
    Listed(Vec<Vec<LocalIndex>>),
    OneToOne,
}

struct Bundle {
    properties: SMV2VMultiplierDataAxonBundleProperties<Multiplier>,
    shape: Shape,
}

impl Bundle {
    fn new(random: &mut Random, neurons: usize) -> Self {
        let shape = match random.below(3) {
            0 => Shape::InARow(
                (0..neurons)
                    .map(|_| {
                        let first = random.below(neurons);
                        (first, random.below(neurons - first + 1))
                    })
                    .collect(),
            ),
            1 => Shape::Listed(
                (0..neurons)
                    .map(|_| {
                        (0..random.below(6))
                            .map(|_| LocalIndex::quant_from_usize_unchecked(random.below(neurons)))
                            .collect()
                    })
                    .collect(),
            ),
            _ => Shape::OneToOne,
        };
        let multiplier = random.pick(&[1.0, 0.5, -1.0, 0.25, 0.1, -0.3, 0.0]);
        Self {
            properties: SMV2VMultiplierDataAxonBundleProperties {
                multiplier: V2VMultiplier::new(multiplier),
            },
            shape,
        }
    }

    fn destinations(&self, source: usize) -> Vec<usize> {
        match &self.shape {
            Shape::InARow(rows) => (rows[source].0..rows[source].0 + rows[source].1).collect(),
            Shape::Listed(lists) => lists[source].iter().map(|destination| destination.quant_to_usize()).collect(),
            Shape::OneToOne => vec![source],
        }
    }
}

//endregion

//region Comparison

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a == 0.0 && b == 0.0)
}

fn all_same(a: &[Potential], b: &[Potential]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a.quant_to_f32(), b.quant_to_f32()))
}

/// How often the cases came to what matters
#[derive(Default, Debug)]
struct Seen {
    neuron_bursts: u32,
    fired: u32,
    rested: u32,
    held_by_the_limit: u32,
    snoozed: u32,
    left_to_chance: u32,
    synapses: u32,
    inputs_that_cancel_out: u32,
    blocks_passed_over: u32,
}

/// The list of an area without any
fn no_modulators() -> ModulatorList<'static, <Fiq as FeagiIndexQuantization>::CorticalAreaIndexCountQuant> {
    ModulationLevels::new(&[], &[0, 0], &[]).list(ModulatorListIndex::quant_from_usize_unchecked(0))
}

fn cpu_flags(universal: (bool, bool)) -> cpu::CorticalAreaUbiquitousFlags {
    let mut flags = cpu::CorticalAreaUbiquitousFlags::default();
    flags.set_property_is_psp_uniform(universal.0);
    flags.set_property_is_psp_using_neuron_potential(universal.1);
    flags
}

fn layout() -> NeuronLayoutVoxel<Fiq> {
    let dimensions = DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1, 1, 1, 1]);
    NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions)
}

fn blocks(neurons: usize) -> impl Iterator<Item = core::ops::Range<usize>> {
    (0..neurons)
        .step_by(NEURONS_PER_BLOCK)
        .map(move |start| start..neurons.min(start + NEURONS_PER_BLOCK))
}

/// Panics at the first difference
fn legacy_case(index: u32, seen: &mut Seen) {
    let random = &mut Random::of_case(index);
    let neurons = 1 + random.below(100);
    let properties = properties(random);
    let universal = NeuronModelUniversalCorticalProperties::<Legacy> {
        cortical_level_psp: Potential::new(random.value()),
        is_psp_uniform: random.chance(50),
        is_psp_using_neuron_potential: random.chance(50),
    };
    let counts: Vec<u32> = (0..neurons)
        .map(|_| random.pick(&[0u32, 1, 2, 3, 7, 1000, 16_777_217, u32::MAX]))
        .collect();
    let has_variance = random.chance(50);
    let mut variance: Vec<_> = (0..neurons)
        .map(|_| NMFeagiLegacyDataNeuronVariance::<Legacy> {
            firing_threshold_offset: Potential::new(if has_variance && random.chance(25) { random.value() } else { 0.0 }),
        })
        .collect();
    // Some start in the middle of a rest, also in areas without one
    let internal: Vec<_> = (0..neurons)
        .map(|_| NMFeagiLegacyDataNeuronInternal::<Legacy> {
            refractory_countdown: Period::new(if random.chance(10) { random.period() } else { 0.0 }),
        })
        .collect();
    // Some also start with a charge, as after loading a brain, even in the middle of a rest
    let charges: Vec<_> = (0..neurons)
        .map(|_| Potential::new(if random.chance(25) { random.value() } else { 0.0 }))
        .collect();
    let bundles: Vec<_> = (0..random.below(4)).map(|_| Bundle::new(random, neurons)).collect();
    let first_neuron = if random.chance(5) {
        u32::MAX as usize - 200
    } else {
        random.below(2_000_000)
    };
    let run_seed = random.next();
    let (run_cpu, run) = (cpu::SeededRandom::from_seed(run_seed), SeededRandom::from_seed(run_seed));
    let input_chance = random.pick(&[0, 5, 30, 95]);

    let bursts_back = cpu_legacy::spike_train_bursts::<Legacy>(&properties);
    assert_eq!(bursts_back, s3_legacy::spike_train_bursts::<Legacy>(&properties), "case {index}");
    let spike_train_words = bursts_back.div_ceil(BURSTS_PER_WORD as usize);
    let takes_negative = <CpuLegacy as NeuronCPUParallelDynamics<Fiq, Legacy>>::is_lowered_by_negative_input(&properties);
    let mut spike_trains = vec![0u32; neurons * spike_train_words];

    // The CPU side
    let (layout, flags_of_area) = (layout(), cpu_flags((universal.is_psp_uniform, universal.is_psp_using_neuron_potential)));
    let mut area_internal = NMFeagiLegacyDataCorticalInternal::<Legacy>::default();
    let mut area_scratch = NMFeagiLegacyDataCorticalScratch::<Legacy>::default();
    let mut area_state = cpu_legacy::FeagiLegacyAreaState::<Legacy>::default();
    let inverse_cpu: Vec<_> = counts
        .iter()
        .map(|count| cpu::InverseOutgoingConnectionCount::<f32>::new_from_count::<Fiq>(*count))
        .collect();
    let mut internal_cpu = internal.clone();
    let mut flags = vec![cpu::PerNeuronUbiquitousFlags::default(); neurons];
    let mut potentials_cpu = charges.clone();

    // The S3 side
    let area_values = <S3Legacy as NeuronS3Dynamics<Fiq, Legacy>>::process_model_cortical_area_properties(&properties);
    let inverse_s3: Vec<_> = counts
        .iter()
        .map(|count| s3::InverseOutgoingConnectionCount::<f32>::new_from_count::<Fiq>(*count))
        .collect();
    // As in the engine, an area only has a place for what its neurons need
    let is_resting = |neuron: &NMFeagiLegacyDataNeuronInternal<Legacy>| neuron.refractory_countdown.quant_to_f32() > 0.0;
    let has_rests = properties.refractory_period.quant_to_f32() != 0.0 || properties.snooze_period.quant_to_f32() != 0.0;
    let mut internal_s3 = (has_rests || internal.iter().any(is_resting)).then_some(internal);
    let mut busy: Vec<_> = blocks(neurons).map(|block| NeuronMask::first(block.len())).collect();
    let variance_s3 = has_variance.then(|| variance.clone());
    let mut got_input = vec![NeuronMask::NONE; neurons.div_ceil(NEURONS_PER_BLOCK)];
    let mut potentials_s3 = charges;

    let mut burst_index = BurstIndex::default();
    for burst in 0..40 + random.below(81) as u32 {
        // Signals from outside come before the burst
        for neuron in 0..neurons {
            let signal = if random.chance(30) {
                properties.firing_threshold.quant_to_f32()
            } else {
                random.value()
            };
            if signal != 0.0 && random.chance(input_chance) {
                flags[neuron].set_scratch_is_getting_incoming_fire(true);
                mark_neuron(&mut got_input, neuron);
                if signal > 0.0 || takes_negative {
                    potentials_cpu[neuron] += Potential::new(signal);
                }
                // As in the engine: a signal is taken in like a sum
                <S3Legacy as NeuronS3Dynamics<Fiq, Legacy>>::process_model_block_inputs(
                    &mut potentials_s3[neuron..=neuron],
                    &mut [Potential::new(signal)],
                    NeuronMask::first(1),
                    &properties,
                );
            }
        }

        let rested: Vec<_> = internal_cpu
            .iter()
            .map(|neuron| neuron.refractory_countdown.quant_to_f32() > 0.0)
            .collect();
        let before = potentials_cpu.clone();
        <CpuLegacy as NeuronCPUParallelDynamics<Fiq, Legacy>>::process_model_cortical_area_dynamics(
            &layout,
            no_modulators(),
            &properties,
            &mut area_internal,
            &mut area_scratch,
            &mut area_state,
        );
        for neuron in 0..neurons {
            <CpuLegacy as NeuronCPUParallelDynamics<Fiq, Legacy>>::process_neuron_dynamics_for_psp(
                &mut potentials_cpu[neuron],
                &burst_index,
                &mut BurstIndex::default(),
                &layout,
                &LocalIndex::quant_from_usize_unchecked(0),
                &properties,
                &area_internal,
                &area_scratch,
                &area_state,
                &mut internal_cpu[neuron],
                &mut NMFeagiLegacyDataNeuronScratch::<Legacy>::default(),
                &mut variance[neuron],
                &flags_of_area,
                &universal.cortical_level_psp,
                &inverse_cpu[neuron],
                &mut flags[neuron],
                || SpikeTrain::new(&spike_trains[neuron * spike_train_words..(neuron + 1) * spike_train_words]),
                cpu::NeuronRandom::new(run_cpu.with(burst), first_neuron + neuron),
            );
        }
        let firing: Vec<_> = blocks(neurons)
            .map(|block| {
                let number = block.start / NEURONS_PER_BLOCK;
                if got_input[number].is_empty() && busy[number].is_empty() {
                    seen.blocks_passed_over += 1;
                    return NeuronMask::NONE;
                }
                <S3Legacy as NeuronS3Dynamics<Fiq, Legacy>>::process_block_dynamics_for_psp(
                    &mut s3::NeuronBlock {
                        potentials: &mut potentials_s3[block.clone()],
                        internal: internal_s3.as_mut().map(|internal| &mut internal[block.clone()]),
                        variance: variance_s3.as_ref().map(|variance| &variance[block.clone()]),
                        inverse_outgoing_connection_counts: (!universal.is_psp_uniform).then(|| &inverse_s3[block.clone()]),
                        busy: &mut busy[number],
                        spike_trains: s3::BlockSpikeTrains::new(
                            &spike_trains[block.start * spike_train_words..block.end * spike_train_words],
                            spike_train_words,
                        ),
                        random: s3::BlockRandom::new(run.with(burst), first_neuron + block.start),
                    },
                    got_input[number],
                    &properties,
                    &area_values,
                    &universal,
                )
            })
            .collect();

        let excitability = properties.excitability.quant_to_f32();
        for neuron in 0..neurons {
            let fired = flags[neuron].scratch_is_firing();
            let countdown = internal_cpu[neuron].refractory_countdown.quant_to_f32();
            let countdown_s3 = internal_s3
                .as_ref()
                .map_or(countdown, |internal| internal[neuron].refractory_countdown.quant_to_f32());
            let (cpu, s3) = (potentials_cpu[neuron].quant_to_f32(), potentials_s3[neuron].quant_to_f32());
            let fired_s3 = firing[neuron / NEURONS_PER_BLOCK].contains(neuron % NEURONS_PER_BLOCK);
            assert!(
                fired == fired_s3 && same(cpu, s3) && same(countdown, countdown_s3),
                "case {index}, burst {burst}, neuron {neuron}: cpu {fired} {cpu:e} {countdown}, s3 {fired_s3} {s3:e} {countdown_s3}\n{properties:?}"
            );

            let charge = before[neuron].quant_to_f32();
            let threshold = properties.firing_threshold.quant_to_f32() + variance[neuron].firing_threshold_offset.quant_to_f32();
            let limit = properties.firing_threshold_limit.quant_to_f32();
            let could_fire =
                flags[neuron].scratch_is_getting_incoming_fire() && !rested[neuron] && charge >= threshold && (limit == 0.0 || charge <= limit);
            seen.neuron_bursts += 1;
            seen.fired += u32::from(fired);
            seen.rested += u32::from(rested[neuron]);
            seen.held_by_the_limit += u32::from(!fired && could_fire && excitability >= 0.999);
            seen.snoozed += u32::from(fired && countdown > properties.refractory_period.quant_to_f32());
            seen.left_to_chance += u32::from(could_fire && excitability > 0.0 && excitability < 0.999);
        }

        // Both sides read the same spike trains, kept as the CPU engine does
        for neuron in 0..neurons {
            let mut carry = u32::from(flags[neuron].scratch_is_firing());
            for word in &mut spike_trains[neuron * spike_train_words..(neuron + 1) * spike_train_words] {
                (*word, carry) = (*word << 1 | carry, *word >> (BURSTS_PER_WORD - 1));
            }
        }

        // On the CPU every synapse has a slot of its own, which the neuron adds up after
        let mut slots: Vec<Vec<Potential>> = vec![Vec::new(); neurons];
        let mut sums = vec![Potential::new(0.0); neurons];
        got_input.fill(NeuronMask::NONE);
        for bundle in &bundles {
            for source in (0..neurons).filter(|source| flags[*source].scratch_is_firing()) {
                for destination in bundle.destinations(source) {
                    let mut slot = Potential::new(0.0);
                    cpu_synapse(&potentials_cpu[source], &mut slot, &bundle.properties);
                    slots[destination].push(slot);
                    seen.synapses += 1;
                }
            }
            for block in blocks(neurons) {
                let fired = firing[block.start / NEURONS_PER_BLOCK];
                let mut inputs = AreaInputs {
                    sums: &mut sums,
                    got_input: &mut got_input,
                };
                match &bundle.shape {
                    Shape::InARow(rows) => {
                        let rows: Vec<_> = rows[block.clone()].iter().map(|(first, count)| row(*first, *count)).collect();
                        <S3Synapse as SynapseS3Dynamics<Fiq, Multiplier>>::process_model_synapses_in_rows(
                            &potentials_s3[block.clone()],
                            fired,
                            &rows,
                            &mut inputs,
                            &bundle.properties,
                        );
                    }
                    Shape::Listed(lists) => {
                        for source in fired.neurons().map(|neuron| block.start + neuron) {
                            <S3Synapse as SynapseS3Dynamics<Fiq, Multiplier>>::process_model_synapses_listed(
                                &potentials_s3[source],
                                &lists[source],
                                &mut inputs,
                                &bundle.properties,
                            );
                        }
                    }
                    Shape::OneToOne => {}
                }
                if matches!(bundle.shape, Shape::OneToOne) {
                    got_input[block.start / NEURONS_PER_BLOCK] |=
                        <S3Synapse as SynapseS3Dynamics<Fiq, Multiplier>>::process_model_synapses_one_to_one(
                            &potentials_s3[block.clone()],
                            fired,
                            &mut sums[block],
                            &bundle.properties,
                        );
                }
            }
        }

        let sums_cpu: Vec<Potential> = slots
            .iter()
            .map(|slots| slots.iter().fold(Potential::new(0.0), |sum, slot| sum + *slot))
            .collect();
        assert!(
            all_same(&sums_cpu, &sums),
            "case {index}, burst {burst}: sums of inputs\n{sums_cpu:?}\n{sums:?}"
        );
        for neuron in 0..neurons {
            let is_getting_input = slots[neuron].iter().any(|slot| slot.quant_to_f32() != 0.0);
            let is_getting_input_s3 = got_input[neuron / NEURONS_PER_BLOCK].contains(neuron % NEURONS_PER_BLOCK);
            assert_eq!(
                is_getting_input, is_getting_input_s3,
                "case {index}, burst {burst}, neuron {neuron}: got input"
            );
            seen.inputs_that_cancel_out += u32::from(is_getting_input && sums[neuron].quant_to_f32() == 0.0);
            if flags[neuron].scratch_is_firing() {
                potentials_cpu[neuron] = Potential::new(0.0);
            }
            if sums[neuron] >= Potential::new(0.0) || takes_negative {
                potentials_cpu[neuron] += sums[neuron];
            }
            flags[neuron].set_scratch_is_getting_incoming_fire(is_getting_input);
        }
        for block in blocks(neurons) {
            let number = block.start / NEURONS_PER_BLOCK;
            PotentialLoops::clear(&mut potentials_s3[block.clone()], firing[number]);
            <S3Legacy as NeuronS3Dynamics<Fiq, Legacy>>::process_model_block_inputs(
                &mut potentials_s3[block.clone()],
                &mut sums[block],
                got_input[number],
                &properties,
            );
        }
        assert!(
            all_same(&sums, &vec![Potential::new(0.0); neurons]),
            "case {index}, burst {burst}: sums not cleared"
        );
        let _ = burst_index.increment_with_rollover();
    }
}

fn row(first: usize, count: usize) -> S3Row<Fiq> {
    S3Row {
        first_destination: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(first),
        count: CorticalAreaNeuronCount::quant_from_usize_unchecked(count),
    }
}

fn cpu_synapse(source: &Potential, slot: &mut Potential, properties: &SMV2VMultiplierDataAxonBundleProperties<Multiplier>) {
    <CpuSynapse as SynapseCPUParallelDynamics<Fiq, Multiplier>>::process_model_synapse_dynamics(
        source,
        slot,
        &BurstIndex::default(),
        &AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(0),
        properties,
        &(),
        &(),
        &(),
        &mut (),
        &mut (),
        &Default::default(),
    );
}

fn compare(cases: u32) {
    let mut seen = Seen::default();
    (0..cases).for_each(|index| legacy_case(index, &mut seen));
    println!("{cases} cases, {seen:?}");
    // Cases that never come to these would show nothing about them
    let Seen {
        neuron_bursts,
        fired,
        rested,
        held_by_the_limit,
        snoozed,
        left_to_chance,
        synapses,
        inputs_that_cancel_out,
        blocks_passed_over,
    } = seen;
    for count in [
        neuron_bursts,
        fired,
        rested,
        held_by_the_limit,
        snoozed,
        left_to_chance,
        synapses,
        inputs_that_cancel_out,
        blocks_passed_over,
    ] {
        assert!(count > 1000, "{count} is too few");
    }
}

//endregion

#[test]
fn areas_run_as_on_the_cpu_engine() {
    compare(CASES_NORMAL);
}

#[test]
#[ignore = "takes long, run in release"]
fn many_areas_run_as_on_the_cpu_engine() {
    compare(CASES_LARGE);
}

#[test]
fn power_fires_as_on_the_cpu_engine() {
    let layout = layout();
    let properties = NMExclusivePowerDataCorticalProperties::<Power>::new();
    for index in 0..CASES_NORMAL {
        let random = &mut Random::of_case(index);
        let neurons = 1 + random.below(NEURONS_PER_BLOCK);
        let universal = NeuronModelUniversalCorticalProperties::<Power> {
            cortical_level_psp: Potential::new(random.value()),
            is_psp_uniform: random.chance(50),
            is_psp_using_neuron_potential: random.chance(50),
        };
        let counts: Vec<u32> = (0..neurons).map(|_| random.pick(&[0u32, 1, 2, 3, 7])).collect();
        let mut potentials_cpu: Vec<_> = (0..neurons).map(|_| Potential::new(random.value())).collect();
        let mut potentials_s3 = potentials_cpu.clone();
        let got_input = NeuronMask::first(neurons).only(|_| random.chance(50));
        for neuron in 0..neurons {
            let mut flags = cpu::PerNeuronUbiquitousFlags::default();
            flags.set_scratch_is_getting_incoming_fire(got_input.contains(neuron));
            <CpuPower as NeuronCPUParallelDynamics<Fiq, Power>>::process_neuron_dynamics_for_psp(
                &mut potentials_cpu[neuron],
                &BurstIndex::default(),
                &mut BurstIndex::default(),
                &layout,
                &LocalIndex::quant_from_usize_unchecked(0),
                &properties,
                &NMExclusivePowerDataCorticalInternal::<Power>::new(),
                &NMExclusivePowerDataCorticalScratch::<Power>::new(),
                &(),
                &mut NMExclusivePowerDataNeuronInternal::<Power>::new(),
                &mut NMExclusivePowerDataNeuronScratch::<Power>::new(),
                &mut NMExclusivePowerDataNeuronVariance::<Power>::new(),
                &cpu_flags((universal.is_psp_uniform, universal.is_psp_using_neuron_potential)),
                &universal.cortical_level_psp,
                &cpu::InverseOutgoingConnectionCount::new_from_count::<Fiq>(counts[neuron]),
                &mut flags,
                || SpikeTrain::new(&[]),
                cpu::NeuronRandom::new(cpu::SeededRandom::from_seed(0), neuron),
            );
            assert!(flags.scratch_is_firing());
        }
        let inverse: Vec<_> = counts
            .iter()
            .map(|count| s3::InverseOutgoingConnectionCount::new_from_count::<Fiq>(*count))
            .collect();
        <S3Power as NeuronS3Dynamics<Fiq, Power>>::process_model_cortical_area_properties(&properties);
        let firing = <S3Power as NeuronS3Dynamics<Fiq, Power>>::process_block_dynamics_for_psp(
            &mut s3::NeuronBlock {
                potentials: &mut potentials_s3,
                internal: None,
                variance: None,
                inverse_outgoing_connection_counts: Some(&inverse),
                busy: &mut NeuronMask::first(neurons),
                spike_trains: s3::BlockSpikeTrains::new(&[], 0),
                random: s3::BlockRandom::new(SeededRandom::from_seed(0), 0),
            },
            got_input,
            &properties,
            &(),
            &universal,
        );
        assert_eq!(firing, NeuronMask::first(neurons), "case {index}");
        assert!(
            all_same(&potentials_cpu, &potentials_s3),
            "case {index}\n{potentials_cpu:?}\n{potentials_s3:?}"
        );
    }
}

/// The engine has its own of both, as each engine has its own dynamics
#[test]
fn chance_and_fires_in_a_row_are_those_of_burst_cpu() {
    let mut random = Random(SEED);
    for _ in 0..20_000 {
        let (seed, burst, position) = (random.next(), random.next() as u32, random.next() as usize >> random.below(60));
        let ours = SeededRandom::from_seed(seed).with(burst).with_position(position);
        let theirs = cpu::SeededRandom::from_seed(seed).with(burst).with_position(position);
        assert_eq!(format!("{ours:?}"), format!("{theirs:?}"));
        let chance = random.below(1_002) as f32 / 1_000.0;
        assert_eq!(ours.happens(chance), theirs.happens(chance));

        let words: Vec<u32> = (0..3)
            .map(|_| random.pick(&[u32::MAX, 0x5555_5555, 0x2492_4924, 0]) ^ (1 << random.below(32)))
            .collect();
        let (train, spacing) = (SpikeTrain::new(&words), 1 + random.below(5));
        let most = random.below(96 / spacing + 1) as u16;
        assert_eq!(
            fires_in_a_row(train, spacing as f32, most),
            crate::burst_cpu::spike_train::fires_in_a_row(train, spacing as f32, most)
        );
    }
}

/// Trains of a single word are checked as bits, and get a burst with one shift
#[test]
fn trains_of_a_word_are_those_of_burst_cpu() {
    let mut random = Random(SEED);
    for _ in 0..20_000 {
        let neurons = 1 + random.below(NEURONS_PER_BLOCK);
        let mut trains: Vec<u32> = (0..neurons)
            .map(|_| random.pick(&[u32::MAX, 0x5555_5555, 0x2492_4924, 0]) ^ (1 << random.below(32)))
            .collect();
        let (spacing, fires) = (1 + random.below(6), random.below(34));
        let some = NeuronMask::first(neurons).only(|_| random.chance(50));
        let Some(bits) = fires_in_a_word(spacing, fires) else {
            assert!(spacing * fires > 32);
            continue;
        };
        assert!(spacing * fires <= 32);
        let have_them = with_fires(&trains, some, bits);
        for (neuron, train) in trains.iter().enumerate() {
            let in_a_row = crate::burst_cpu::spike_train::fires_in_a_row(SpikeTrain::new(&[*train]), spacing as f32, fires as u16);
            let expected = some.contains(neuron) && in_a_row as usize >= fires;
            assert_eq!(have_them.contains(neuron), expected, "{train:b}, {fires} fires {spacing} apart");
        }
        let before = trains.clone();
        add_burst(&mut trains, some);
        for (neuron, train) in trains.iter().enumerate() {
            assert_eq!(*train, before[neuron] << 1 | u32::from(some.contains(neuron)));
        }
    }
}
