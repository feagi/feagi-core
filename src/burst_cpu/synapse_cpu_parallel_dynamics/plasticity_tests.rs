//! The maths of this engine against the maths it replaces, which is kept here and nowhere else, bit for bit on random inputs

use super::*;
use crate::burst_cpu::modulator_dynamics::{ModulationLevels, ModulatorSignal};
use crate::burst_cpu::synapse_cpu_parallel_dynamics::CPUParallelSynapseDynamics;
use crate::connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantDefinition,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::basis::BurstIndex;

type SM = SMV2VPlasticFloat32Definition;
type Dynamics = CPUParallelSynapseDynamics<FeagiIndexQuantizationStandard, SMV2VPlasticQuantDefinition>;

/// The maths as it was
mod old {
    use super::*;

    pub struct Step {
        trace_decay: f32,
        scale: f32,
        direction: i8,
        step_up: f32,
        step_down: f32,
        max_weight: Option<f32>,
        does_one_sided_firing_weaken: bool,
        is_associative: bool,
    }

    pub fn this_burst(settings: &PlasticityRuleSettings, signal: f32) -> Option<Step> {
        let trace_decay = match settings.trace_decay_bursts {
            0 => 0.0,
            bursts => libm::expf(-1.0 / bursts as f32),
        };
        let step_up = f32::from(step_size(settings.constant, settings.ltp_multiplier));
        let step_down = f32::from(step_size(settings.constant, settings.ltd_multiplier));
        if step_up == 0.0 && step_down == 0.0 && signal == 0.0 {
            return None;
        }
        Some(Step {
            trace_decay,
            scale: settings.learning_rate * signal,
            direction: match signal {
                signal if signal > 0.0 => 1,
                signal if signal < 0.0 => -1,
                _ => 0,
            },
            step_up,
            step_down,
            max_weight: settings.max_weight,
            does_one_sided_firing_weaken: settings.one_sided_firing == OneSidedFiring::Weakens
                && step_down > 0.0
                && !settings.is_associative,
            is_associative: settings.is_associative,
        })
    }

    impl Step {
        pub fn learn(&self, synapse: &mut SynapseLearning<f32>, ends: FiredInWindow) -> LearningResult {
            let mut trace = synapse.trace * self.trace_decay;
            match ends {
                FiredInWindow::Both => trace += 1.0,
                FiredInWindow::OnlyOne if self.does_one_sided_firing_weaken => trace -= 1.0,
                _ => {}
            }
            synapse.trace = trace;

            let is_held_back = self.is_associative && ends != FiredInWindow::Both;
            if self.direction == 0 || trace == 0.0 || is_held_back {
                return LearningResult::NONE;
            }

            let change = match (self.direction, trace > 0.0) {
                (1, true) => self.scale * trace * self.step_up,
                (-1, false) => 0.0,
                _ => self.scale * trace * self.step_down,
            };
            let before = synapse.weight;
            let mut weight = before + change;
            if change >= 0.0 {
                if let Some(max_weight) = self.max_weight {
                    if weight > max_weight {
                        weight = max_weight;
                    }
                }
            } else if weight < 0.0 {
                weight = 0.0;
            }
            synapse.weight = weight;
            LearningResult {
                was_strengthened: change > 0.0,
                is_weight_changed: weight != before,
            }
        }
    }
}

/// Xorshift, so every run tries the same inputs
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    fn of<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u64) as usize]
    }

    /// From 0 to `most`, with all 24 bits of an f32 in use
    fn up_to(&mut self, most: f32) -> f32 {
        (self.below(1 << 24) as f32 / (1 << 24) as f32) * most
    }
}

fn random_properties(random: &mut Random) -> SMV2VPlasticDataAxonBundleProperties {
    let (usual, odd) = (random.up_to(3.0) + f32::MIN_POSITIVE, random.up_to(40.0) + f32::MIN_POSITIVE);
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.0,
        is_inhibitory: random.below(2) == 0,
        mode: random.of(&[PlasticityMode::Off, PlasticityMode::CoFiring, PlasticityMode::CoFiring, PlasticityMode::RewardGated, PlasticityMode::RewardGated]),
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(1 + random.below(70) as u16).unwrap(),
            constant: random.of(&[0, 1, 1, 2, 7, 100, 1000, -3, i64::MAX]),
            ltp_multiplier: random.of(&[-128, -1, 0, 1, 2, 127]),
            ltd_multiplier: random.of(&[-128, -1, 0, 1, 3, 127]),
            learning_rate: random.of(&[1.0, 0.5, 1e-45, 1e38, usual, usual]),
            trace_decay_bursts: random.of(&[0, 1, 3, 20, 1000, u32::MAX]),
            max_weight: random.of(&[None, None, Some(1.0), Some(odd), Some(odd), Some(f32::MAX)]),
            one_sided_firing: random.of(&[OneSidedFiring::Weakens, OneSidedFiring::Weakens, OneSidedFiring::IsIgnored]),
            is_associative: random.below(3) == 0,
        },
    }
}

/// What a mapping gets from up to one reward and one learning rate modulator
fn random_modulation(random: &mut Random) -> MappingModulation {
    let usual = random.up_to(2.0) - 1.0;
    let mut signals = Vec::new();
    if random.below(2) == 0 {
        let signal = random.of(&[-1.0, 0.0, -0.0, 0.5, 1.0, usual, usual]);
        signals.push(ModulatorSignal { kind: ModulatorKind::Reward, signal });
    }
    if random.below(2) == 0 {
        let signal = random.of(&[-1.0, 0.0, 1.0, usual, usual]);
        signals.push(ModulatorSignal { kind: ModulatorKind::LearningRate, signal });
    }
    let entries: Vec<ModulatorIndex<u32>> = (0..signals.len() as u32).map(ModulatorIndex::new).collect();
    ModulationLevels::new(&signals, &[0, 0, entries.len() as u32], &entries).mapping(ModulatorListIndex::<u32>::new(1))
}

fn random_synapse(random: &mut Random, max_weight: Option<f32>) -> SynapseLearning<f32> {
    let limit = max_weight.unwrap_or(100.0);
    let (usual_weight, usual_trace) = (random.up_to(60.0), random.up_to(6.0) - 3.0);
    SynapseLearning {
        weight: random.of(&[0.0, -0.0, limit, limit * 1.5, 1e-45, 1e38, usual_weight, usual_weight, usual_weight]),
        trace: random.of(&[0.0, -0.0, 1.0, -1.0, 1e-45, -1e-45, usual_trace, usual_trace]),
    }
}

fn bits(synapse: &SynapseLearning<f32>) -> (u32, u32) {
    (synapse.weight.to_bits(), synapse.trace.to_bits())
}

fn learn_new(
    learning: BurstLearning,
    is_associative: bool,
    state: &PlasticBundleState<f32>,
    synapse: &mut SynapseLearning<f32>,
    ends: FiredInWindow,
) -> LearningResult {
    match (learning, is_associative) {
        (BurstLearning::Rests, _) => LearningResult::NONE,
        (BurstLearning::TracesOnly, false) => learn_synapse::<SM, PlainPairs, TracesOnly>(state, synapse, ends),
        (BurstLearning::TracesOnly, true) => learn_synapse::<SM, AssociativePairs, TracesOnly>(state, synapse, ends),
        (BurstLearning::Reward, false) => learn_synapse::<SM, PlainPairs, Rewarded>(state, synapse, ends),
        (BurstLearning::Reward, true) => learn_synapse::<SM, AssociativePairs, Rewarded>(state, synapse, ends),
        (BurstLearning::Punishment, false) => learn_synapse::<SM, PlainPairs, Punished>(state, synapse, ends),
        (BurstLearning::Punishment, true) => learn_synapse::<SM, AssociativePairs, Punished>(state, synapse, ends),
    }
}

/// Every synapse learns for several bursts, so that what one leaves goes into the next, in the settings and in the state
#[test]
fn every_burst_gives_the_same_bits_as_before() {
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let mut state = PlasticBundleState::<f32>::default();
    // Bursts by what they do, then changed weights, weights brought down to the limit and down to 0
    let (mut seen, mut changed, mut limited, mut emptied) = ([[0u32; 2]; 4], 0u32, 0u32, 0u32);

    for case in 0..100_000 {
        let mut properties = random_properties(&mut random);
        let mut old_synapse = random_synapse(&mut random, properties.rule.max_weight);
        let mut new_synapse = old_synapse;
        let mut through_trait = old_synapse;
        for burst in 0..8 {
            let internal = SMV2VPlasticDataAxonBundleInternal { is_frozen: random.below(12) == 0 };
            let window = u32::from(properties.rule.window.bursts());
            let inputs = AxonBundleLearningInputs {
                modulation: random_modulation(&mut random),
                bursts_recorded: random.of(&[window - 1, window, window + 1, 1_000, 1_000, 1_000]),
            };

            let is_learning = properties.mode != PlasticityMode::Off
                && !internal.is_frozen
                && !inputs.modulation.learning_rate().is_closed()
                && inputs.bursts_recorded >= window;
            let needs_reward = properties.mode == PlasticityMode::RewardGated;
            let step = is_learning
                .then(|| inputs.modulation.learning_signal(needs_reward))
                .and_then(|signal| old::this_burst(&properties.rule, signal));
            <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::prepare_model_learning(&inputs, &properties, &internal, &mut (), &mut state);
            let (learning, is_associative) =
                <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::burst_learning(&properties, &(), &state);

            // The ends by when each last fired, as a train holds it
            let mut trains = [[0u32; 3]; 2];
            let fired = trains.each_mut().map(|train| {
                let any = random.below(96) as u32;
                let ago = random.of(&[0, window - 1, window, any]).min(95);
                train[ago as usize / 32] |= 1 << (ago % 32);
                ago < window
            });
            let ends = FiredInWindow::new(fired[0], fired[1]);
            let (source, destination) = (SpikeTrain::new(&trains[0]), SpikeTrain::new(&trains[1]));
            assert_eq!((saw_fire(properties.rule.window, source), saw_fire(properties.rule.window, destination)), (fired[0], fired[1]));

            let old_result = step.as_ref().map_or(LearningResult::NONE, |step| step.learn(&mut old_synapse, ends));
            let new_result = learn_new(learning, is_associative, &state, &mut new_synapse, ends);
            match (learning, is_associative) {
                (BurstLearning::Rests, _) => {}
                (BurstLearning::TracesOnly, false) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    PlainPairs,
                    TracesOnly,
                >(source, destination, &properties, &(), &state, &mut through_trait),
                (BurstLearning::TracesOnly, true) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    AssociativePairs,
                    TracesOnly,
                >(source, destination, &properties, &(), &state, &mut through_trait),
                (BurstLearning::Reward, false) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    PlainPairs,
                    Rewarded,
                >(source, destination, &properties, &(), &state, &mut through_trait),
                (BurstLearning::Reward, true) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    AssociativePairs,
                    Rewarded,
                >(source, destination, &properties, &(), &state, &mut through_trait),
                (BurstLearning::Punishment, false) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    PlainPairs,
                    Punished,
                >(source, destination, &properties, &(), &state, &mut through_trait),
                (BurstLearning::Punishment, true) => <Dynamics as LearningSynapseCPUParallelDynamics<_, SM>>::process_model_synapse_learning::<
                    AssociativePairs,
                    Punished,
                >(source, destination, &properties, &(), &state, &mut through_trait),
            }

            let what = format!("case {case}, burst {burst}: {properties:?}, {inputs:?}, {ends:?}");
            assert_eq!(bits(&new_synapse), bits(&old_synapse), "{what}");
            assert_eq!(bits(&through_trait), bits(&old_synapse), "{what}");
            assert_eq!(new_result, old_result, "{what}");
            assert_eq!(learning == BurstLearning::Rests, step.is_none(), "{what}");

            seen[learning as usize][usize::from(is_associative)] += 1;
            changed += u32::from(new_result.is_weight_changed);
            limited += u32::from(new_result.is_weight_changed && Some(new_synapse.weight) == properties.rule.max_weight);
            emptied += u32::from(new_result.is_weight_changed && new_synapse.weight == 0.0);

            // Settings can change between bursts, the window of the trains stays
            if random.below(10) == 0 {
                properties.rule.one_sided_firing = OneSidedFiring::IsIgnored;
                properties.rule.trace_decay_bursts = random.of(&[0, 5]);
            }
        }
    }
    assert!(seen.iter().flatten().all(|bursts| *bursts > 1_000), "{seen:?}");
    assert!(changed > 10_000 && limited > 1_000 && emptied > 1_000, "{changed}, {limited}, {emptied}");
}

#[test]
fn a_new_synapse_starts_with_the_same_weight_as_before() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..10_000 {
        let rule = random_properties(&mut random).rule;
        assert_eq!(weight_of_new_synapse::<f32>(&rule), f32::from(step_size(rule.constant, rule.ltp_multiplier)));
    }
}

/// An inhibitory axon bundle subtracted what it passed on, now it adds it times -1
#[test]
fn sending_gives_the_same_bits_as_before() {
    let mut random = Random(0xD1B5_4A32_D192_ED03);
    for case in 0..100_000 {
        let mut properties = random_properties(&mut random);
        properties.is_inhibitory = random.below(2) == 0;
        let mut internal = SMV2VPlasticDataAxonBundleInternal::default();
        let mut state = PlasticBundleState::<f32>::default();
        let burst_index = BurstIndex::default();
        <Dynamics as SynapseCPUParallelDynamics<_, SM>>::process_model_axon_bundle_dynamics(&burst_index, &properties, &mut internal, &mut (), &mut state);

        let usual = random.up_to(500.0) - 250.0;
        let source = random.of(&[0.0, -0.0, 1.0, usual, usual]);
        let start = random.of(&[0.0, -0.0, 1.5, -usual]);
        let mut synapse = random_synapse(&mut random, properties.rule.max_weight);
        let passed_on = source * synapse.weight;
        let expected = if properties.is_inhibitory { start - passed_on } else { start + passed_on };

        let mut destination = CorticalAreaNeuronPotential::<f32>::from_quantization(start);
        <Dynamics as SynapseCPUParallelDynamics<_, SM>>::process_model_synapse_dynamics(
            &CorticalAreaNeuronPotential::<f32>::from_quantization(source),
            &mut destination,
            &burst_index,
            &AxonBundleLocalSynapseIndex::new(0u32),
            &properties,
            &internal,
            &(),
            &state,
            &mut synapse,
            &mut (),
            &(),
        );
        assert_eq!(destination.deref().to_bits(), expected.to_bits(), "case {case}: {source} {}", synapse.weight);
    }
}

const BOTH: FiredInWindow = FiredInWindow::Both;
const ONE: FiredInWindow = FiredInWindow::OnlyOne;
const NEITHER: FiredInWindow = FiredInWindow::Neither;
const REWARD: f32 = 1.0;
const PUNISHMENT: f32 = -1.0;

fn settings() -> PlasticityRuleSettings {
    PlasticityRuleSettings {
        window: PlasticityWindow::new(1).unwrap(),
        constant: 1,
        ltp_multiplier: 2,
        ltd_multiplier: 1,
        learning_rate: 1.0,
        trace_decay_bursts: 0,
        max_weight: None,
        one_sided_firing: OneSidedFiring::Weakens,
        is_associative: false,
    }
}

fn a_burst(settings: &PlasticityRuleSettings, signal: f32) -> PlasticBundleState<f32> {
    let mut state = PlasticBundleState::default();
    start_burst(&mut state, settings, Some(signal));
    state
}

fn learn_at(settings: &PlasticityRuleSettings, signal: f32, synapse: &mut SynapseLearning<f32>, ends: FiredInWindow) -> LearningResult {
    let state = a_burst(settings, signal);
    learn_new(state.learning, settings.is_associative, &state, synapse, ends)
}

/// Weight and trace after the bursts, each a signal and the ends that fired, starting from a weight of 20
fn play(settings: &PlasticityRuleSettings, bursts: &[(f32, FiredInWindow)]) -> (f32, f32) {
    let mut synapse = SynapseLearning::new(20.0);
    for (signal, ends) in bursts {
        learn_at(settings, *signal, &mut synapse, *ends);
    }
    (synapse.weight, synapse.trace)
}

#[test]
fn every_pair_of_signal_and_firing_takes_its_own_step() {
    let after = |signal, ends| play(&settings(), &[(signal, ends)]);
    assert_eq!(after(REWARD, BOTH), (22.0, 1.0));
    assert_eq!(after(REWARD, ONE), (19.0, -1.0));
    assert_eq!(after(REWARD, NEITHER), (20.0, 0.0));
    assert_eq!(after(PUNISHMENT, BOTH), (19.0, 1.0));
    // Punishment never raises a weight
    assert_eq!(after(PUNISHMENT, ONE), (20.0, -1.0));
    assert_eq!(after(PUNISHMENT, NEITHER), (20.0, 0.0));
    // Without a signal only the trace changes
    assert_eq!(after(0.0, BOTH), (20.0, 1.0));
    assert_eq!(after(0.0, ONE), (20.0, -1.0));
}

#[test]
fn a_step_of_0_turns_off_its_direction() {
    let no_up = PlasticityRuleSettings { ltp_multiplier: 0, ..settings() };
    assert_eq!(play(&no_up, &[(REWARD, BOTH)]).0, 20.0);
    assert_eq!(play(&no_up, &[(PUNISHMENT, BOTH)]).0, 19.0);

    // Without a step down, firing apart does not lower the trace either
    let no_down = PlasticityRuleSettings { ltd_multiplier: 0, ..settings() };
    assert_eq!(play(&no_down, &[(PUNISHMENT, BOTH)]).0, 20.0);
    assert_eq!(play(&no_down, &[(REWARD, ONE)]), (20.0, 0.0));
}

#[test]
fn nothing_happens_without_steps_and_signal() {
    let no_steps = PlasticityRuleSettings {
        ltp_multiplier: 0,
        ltd_multiplier: 0,
        ..settings()
    };
    assert_eq!(a_burst(&no_steps, 0.0).learning, BurstLearning::Rests);
    // With a signal the traces still change, and the limit still applies
    assert_eq!(a_burst(&no_steps, REWARD).learning, BurstLearning::Reward);
    // Nor in a burst in which the synapses must not learn
    let mut state = a_burst(&settings(), REWARD);
    start_burst(&mut state, &settings(), None);
    assert_eq!(state.learning, BurstLearning::Rests);
}

#[test]
fn a_late_reward_reaches_a_faded_trace() {
    let fading = PlasticityRuleSettings {
        trace_decay_bursts: 10,
        ..settings()
    };
    let decay = libm::expf(-1.0 / 10.0);
    let mut bursts = vec![(0.0, BOTH)];
    bursts.extend([(0.0, NEITHER); 4]);
    assert_eq!(play(&fading, &bursts).0, 20.0);
    bursts.push((REWARD, NEITHER));
    let trace = (0..5).fold(1.0f32, |trace, _| trace * decay);
    assert_eq!(play(&fading, &bursts), (20.0 + trace * 2.0, trace));

    // Without memory of earlier bursts, the same reward comes too late
    assert_eq!(play(&settings(), &bursts).0, 20.0);
}

/// The exact values, rounded to the nearest number of 32 bits
#[test]
fn traces_fade_the_same_on_every_platform() {
    for (trace_decay_bursts, bits) in [(1, 0x3ebc_5ab2), (20, 0x3f73_83c6), (60, 0x3f7b_c4c9)] {
        let fading = PlasticityRuleSettings { trace_decay_bursts, ..settings() };
        assert_eq!(play(&fading, &[(0.0, BOTH), (0.0, NEITHER)]).1.to_bits(), bits, "{trace_decay_bursts} bursts");
    }
}

#[test]
fn ignoring_one_sided_firing_keeps_the_credit() {
    let bursts = [(0.0, BOTH), (0.0, ONE), (0.0, ONE), (REWARD, NEITHER)];
    let weakens = PlasticityRuleSettings {
        trace_decay_bursts: 10,
        ..settings()
    };
    let ignores = PlasticityRuleSettings {
        one_sided_firing: OneSidedFiring::IsIgnored,
        ..weakens.clone()
    };
    assert!(play(&weakens, &bursts).0 < 20.0);
    assert!(play(&ignores, &bursts).0 > 20.0);
}

#[test]
fn weights_stay_between_0_and_the_limit() {
    let limited = PlasticityRuleSettings {
        max_weight: Some(21.0),
        ..settings()
    };
    assert_eq!(play(&limited, &[(REWARD, BOTH)]).0, 21.0);
    assert_eq!(play(&limited, &[(PUNISHMENT, BOTH); 30]).0, 0.0);

    // A weight that starts above the limit comes down to it with any change that isn't negative
    let low_limit = PlasticityRuleSettings {
        max_weight: Some(5.0),
        ..settings()
    };
    assert_eq!(play(&low_limit, &[(PUNISHMENT, ONE)]).0, 5.0);
    assert_eq!(play(&low_limit, &[(PUNISHMENT, BOTH)]).0, 19.0);
    assert_eq!(play(&low_limit, &[(0.0, BOTH)]).0, 20.0);
}

#[test]
fn associative_synapses_change_only_while_both_ends_fired() {
    let associative = PlasticityRuleSettings {
        is_associative: true,
        trace_decay_bursts: 10,
        ..settings()
    };
    assert_eq!(play(&associative, &[(REWARD, ONE)]), (20.0, 0.0));
    assert_eq!(play(&associative, &[(0.0, BOTH), (REWARD, NEITHER)]).0, 20.0);
    assert!(play(&associative, &[(0.0, BOTH), (REWARD, BOTH)]).0 > 22.0);
}

#[test]
fn strengthening_is_reported_at_the_limit_too() {
    let limited = PlasticityRuleSettings {
        max_weight: Some(20.0),
        ..settings()
    };
    let mut synapse = SynapseLearning::new(20.0);
    let result = learn_at(&limited, REWARD, &mut synapse, BOTH);
    assert_eq!(
        result,
        LearningResult {
            was_strengthened: true,
            is_weight_changed: false
        }
    );
    let result = learn_at(&limited, PUNISHMENT, &mut synapse, BOTH);
    assert_eq!(
        result,
        LearningResult {
            was_strengthened: false,
            is_weight_changed: true
        }
    );
}

#[test]
fn steps_come_from_the_constant_and_its_multiplier() {
    assert_eq!(step_size(5, 2), 10);
    assert_eq!(step_size(100, 127), 255);
    assert_eq!(step_size(1, -3), 0);
    assert_eq!(step_size(-1, -3), 3);
    assert_eq!(step_size(i64::MAX, 2), 255);
    assert_eq!(step_size(i64::MIN, 2), 0);
}

/// A train of the whole longest window, with a single fire that many bursts ago
fn fired_ago(bursts: usize) -> Vec<u32> {
    let mut words = vec![0; usize::from(PlasticityWindow::MAX_BURSTS).div_ceil(32)];
    words[bursts / 32] = 1 << (bursts % 32);
    words
}

fn sees(window: PlasticityWindow, bursts: usize) -> bool {
    saw_fire(window, SpikeTrain::new(&fired_ago(bursts)))
}

#[test]
fn a_window_holds_its_own_burst_and_no_more_than_its_length() {
    let window = PlasticityWindow::new(3).unwrap();
    assert!(sees(window, 0) && sees(window, 2) && !sees(window, 3));

    let only_now = PlasticityWindow::new(1).unwrap();
    assert!(sees(only_now, 0) && !sees(only_now, 1));
}

#[test]
fn the_longest_window_reaches_exactly_its_length() {
    let longest = PlasticityWindow::new(PlasticityWindow::MAX_BURSTS).unwrap();
    let length = usize::from(PlasticityWindow::MAX_BURSTS);
    assert!(sees(longest, length - 1) && !sees(longest, length));
    assert!(!saw_fire(longest, SpikeTrain::new(&vec![0; length.div_ceil(32)])));
}

#[test]
fn a_window_is_covered_once_the_history_is_as_long() {
    let window = PlasticityWindow::new(4).unwrap();
    assert_eq!(
        [0, 1, 3, 4, u32::MAX].map(|bursts| is_covered_by(window, bursts)),
        [false, false, false, true, true]
    );
    assert!(is_covered_by(PlasticityWindow::new(1).unwrap(), 1));
}
