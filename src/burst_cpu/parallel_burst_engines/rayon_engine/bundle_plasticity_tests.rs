//! Giving a plastic axon bundle new plasticity settings in place. A brain after the step goes on as one that had the new settings from the
//! start and the same weights, traces, burst count and spike history. The helpers are those of the tests of removing an area and a bundle

use super::area_removal_tests::{Brain, Bundle, Kind, Link, RemoveError};
use super::combined_tests::{learns, modulate, modulator};
use super::connectome::RayonDataAxonBundleModelElement;
use crate::burst_cpu::synapse_cpu_parallel_dynamics::plasticity::PlasticBundleState;
use super::memory_limit::bytes_per_spike_train;
use super::plastic_synapses_tests::{add_plastic_mapping_by, all_to_all, Fiq};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepAxonBundlePlasticityReplace, ConnectomeReshapeStepResultantEnum,
};
use crate::connectome_basis::modulation::{ModulatorKind, ModulatorListIndex, ModulatorStrength, ModulatorTiming};
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleError, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError, SMV2VPlasticQuantEnum,
};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Props = SMV2VPlasticDataAxonBundleProperties;
type Def = SMV2VPlasticFloat32Definition;
type Element = RayonDataAxonBundleModelElement<Def>;

/// Bursts a brain learns before the step
const HISTORY: usize = 100;

//region The brains

#[derive(Clone, Copy, Debug)]
enum Shape {
    Plain,
    SelfConnection,
    Delayed,
}

const SHAPES: [Shape; 3] = [Shape::Plain, Shape::SelfConnection, Shape::Delayed];

fn start_weight(place: usize) -> f32 {
    0.1 + 0.04 * place as f32
}

fn window(bursts: u16) -> PlasticityWindow {
    PlasticityWindow::new(bursts).unwrap()
}

/// Learns gently, so the weights move over many bursts and the fires of the brain depend on them
fn gentle() -> Props {
    Props {
        start_weight: 0.1,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: window(1),
            constant: 1,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 0.05,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        },
    }
}

impl Brain {
    /// A plastic mapping with `props`, whose synapses start with `start_weight`
    fn learn_with(&mut self, from: usize, to: usize, props: &Props, delay: SynapticDelay, weights: impl Fn(usize) -> f32) -> Bundle {
        let (a, b) = ((self.area(from), self.placed(from).neurons), (self.area(to), self.placed(to).neurons));
        let mapping = add_plastic_mapping_by(&mut self.engine, a.0, b, all_to_all(a.1, b.1), props.clone(), delay, weights);
        let bundle = mapping.axon_bundle;
        self.links.push(Link {
            from,
            to,
            bundle,
            plastic: Some(mapping),
            delay,
        });
        bundle
    }

    fn link_of(&self, bundle: Bundle) -> &Link {
        self.links.iter().find(|link| link.bundle == bundle).unwrap()
    }

    /// Weight and trace of every synapse of a learning bundle, by source then destination
    fn learned(&self, bundle: Bundle) -> Vec<(u32, u32)> {
        self.link_state(self.link_of(bundle)).learned.unwrap()
    }

    fn element(&self, bundle: Bundle) -> &Element {
        let data = &self.engine.rayon_data;
        let slot = data
            .table_axon_bundle
            .axon_bundle_lookups
            .get(bundle)
            .unwrap()
            .model_axon_bundle_quant_start;
        data.axon_bundle_model_data.voxel_plastic_float_32.get(slot).unwrap()
    }

    fn element_mut(&mut self, bundle: Bundle) -> &mut Element {
        let data = &mut self.engine.rayon_data;
        let slot = data
            .table_axon_bundle
            .axon_bundle_lookups
            .get(bundle)
            .unwrap()
            .model_axon_bundle_quant_start;
        data.axon_bundle_model_data.voxel_plastic_float_32.get_mut(slot).unwrap()
    }

    /// How many bursts back the spike trains of an area reach
    fn train_bursts(&self, id: usize) -> usize {
        self.engine.rayon_data.firing.spike_train_bursts(&self.area(id))
    }

    /// The words of every neuron's spike train
    fn train_words(&self, id: usize) -> Vec<Vec<u32>> {
        let firing = &self.engine.rayon_data.firing;
        let area = self.area(id);
        if !firing.has_spike_trains(&area) {
            return vec![];
        }
        (0..self.placed(id).neurons)
            .map(|neuron| firing.spike_train(&area, neuron).words().to_vec())
            .collect()
    }

    fn replace(&mut self, bundle: Bundle, properties: Props) -> Result<(), RemoveError> {
        let step = ConnectomeReshapeStepAxonBundlePlasticityReplace::<Fiq> {
            bundle,
            properties: SMV2VPlasticQuantEnum::Float32(properties),
        };
        let edit: ConnectomeEditEnum<Fiq> = step.into();
        match block_on_thread(self.engine.run_connectome_edit(edit)) {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundlePlasticityReplace(_))) => Ok(()),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            _ => panic!("the engine answered with something else"),
        }
    }

    fn replaced(&mut self, bundle: Bundle, properties: Props) {
        self.replace(bundle, properties)
            .unwrap_or_else(|error| panic!("the settings were not replaced: {error}"));
    }
}

/// Two input areas feed a relay, which feeds a sink. The bundle in question learns between the areas of its shape, and another learns
/// beside it with settings of its own. The fires of the relay depend on the weights of the bundle, as one input alone does not fire it
fn world(props: &Props, shape: Shape) -> (Brain, Bundle) {
    let mut brain = Brain::without_chance();
    brain.add(1, 4, Kind::Input, 0.5);
    brain.add(2, 3, Kind::Relay, 0.5);
    brain.add(3, 2, Kind::Relay, 0.5);
    brain.link(1, 2);
    let target = match shape {
        Shape::Plain => brain.learn_with(1, 2, props, SynapticDelay::SHORTEST, start_weight),
        Shape::SelfConnection => brain.learn_with(2, 2, props, SynapticDelay::SHORTEST, start_weight),
        Shape::Delayed => brain.learn_with(1, 2, props, SynapticDelay::new(3).unwrap(), start_weight),
    };
    brain.learn_with(2, 3, &learns(), SynapticDelay::SHORTEST, start_weight);
    (brain, target)
}

fn ends(shape: Shape) -> (usize, usize) {
    match shape {
        Shape::Plain | Shape::Delayed => (1, 2),
        Shape::SelfConnection => (2, 2),
    }
}

/// A world that has learned for `HISTORY` bursts, whose weights have moved away from their start
fn learned_world(props: &Props, shape: Shape) -> (Brain, Bundle) {
    let (mut brain, target) = world(props, shape);
    let initial = brain.learned(target);
    brain.run(HISTORY);
    let learned = brain.learned(target);
    let moved = learned.iter().zip(&initial).filter(|(now, start)| now.0 != start.0).count();
    assert!(
        moved > 0,
        "{shape:?}: no weight moved in {HISTORY} bursts, so the step has nothing to keep"
    );
    (brain, target)
}

/// Gives `to` the weights, traces and spike history of `from`, as a brain whose settings were the new ones all along would have them. Both
/// were made the same way and ran as many bursts
fn give_learned_state(from: &Brain, to: &mut Brain) {
    let source = from.engine.rayon_data.synapse_model_data.voxel_plastic_float_32.store();
    let target = to.engine.rayon_data.synapse_model_data.voxel_plastic_float_32.store_mut();
    assert_eq!(source.len(), target.len());
    for (target, source) in target.iter_mut().zip(source.iter()) {
        target.internal = source.internal;
    }
    to.engine.rayon_data.firing = from.engine.rayon_data.firing.clone();
    // What the neurons were left with by the burst that ran last, and what is on its way
    let (from, to) = (&from.engine.rayon_data, &mut to.engine.rayon_data);
    to.delayed_inputs = from.delayed_inputs.clone();
    to.neuron_input_slots = from.neuron_input_slots.clone();
    to.neuron_potentials
        .feagi_legacy_32_bit
        .store_mut()
        .clone_from(from.neuron_potentials.feagi_legacy_32_bit.store());
    to.phase_2_neuron_dynamics
        .neuron_flags
        .store_mut()
        .clone_from(from.phase_2_neuron_dynamics.neuron_flags.store());
}

/// Everything the engine holds that a refusal must leave as it was
#[derive(PartialEq, Debug)]
struct Everything {
    state: super::area_removal_tests::BrainState,
    lengths: Vec<usize>,
    elements: Vec<Element>,
    modulations: Vec<String>,
    train_bursts: Vec<usize>,
}

impl Brain {
    fn everything(&self) -> Everything {
        let data = &self.engine.rayon_data;
        Everything {
            state: self.state(),
            lengths: self.lengths(),
            elements: data.axon_bundle_model_data.voxel_plastic_float_32.store().to_vec(),
            modulations: data
                .table_axon_bundle
                .axon_bundle_lookups
                .store()
                .iter()
                .map(|table| format!("{:?}", table.modulation))
                .collect(),
            train_bursts: self.areas.iter().map(|placed| self.train_bursts(placed.id)).collect(),
        }
    }
}

//endregion

//region Each setting in turn

fn with_rule(base: &Props, change: impl FnOnce(&mut PlasticityRuleSettings)) -> Props {
    let mut props = base.clone();
    change(&mut props.rule);
    props
}

/// The settings that change, by name, from the one they were and to the one they become
fn changes() -> Vec<(&'static str, Props, Props)> {
    let base = gentle();
    let long = with_rule(&base, |rule| rule.window = window(40));
    vec![
        ("window grows", base.clone(), with_rule(&base, |rule| rule.window = window(40))),
        ("window shrinks", long.clone(), with_rule(&long, |rule| rule.window = window(3))),
        ("constant", base.clone(), with_rule(&base, |rule| rule.constant = 2)),
        ("ltp multiplier", base.clone(), with_rule(&base, |rule| rule.ltp_multiplier = 5)),
        ("ltd multiplier", base.clone(), with_rule(&base, |rule| rule.ltd_multiplier = 2)),
        ("learning rate", base.clone(), with_rule(&base, |rule| rule.learning_rate = 0.2)),
        ("trace decay", base.clone(), with_rule(&base, |rule| rule.trace_decay_bursts = 4)),
        ("max weight", base.clone(), with_rule(&base, |rule| rule.max_weight = Some(0.8))),
        (
            "one sided firing",
            base.clone(),
            with_rule(&base, |rule| rule.one_sided_firing = OneSidedFiring::IsIgnored),
        ),
        ("associative", base.clone(), with_rule(&base, |rule| rule.is_associative = true)),
        (
            "mode off",
            base.clone(),
            Props {
                mode: PlasticityMode::Off,
                ..base.clone()
            },
        ),
        (
            "mode reward gated",
            base.clone(),
            Props {
                mode: PlasticityMode::RewardGated,
                ..base.clone()
            },
        ),
    ]
}

#[test]
fn each_setting_changed_in_turn_keeps_weights_and_traces_and_renews_the_engine_state() {
    for (name, old, new) in changes() {
        for shape in SHAPES {
            let (mut brain, target) = learned_world(&old, shape);
            let before = brain.state().without_spike_trains();
            let (internal, variance) = (brain.element(target).internal, brain.element(target).variance);
            let learned = brain.learned(target);
            brain.replaced(target, new.clone());
            let what = format!("{name}, {shape:?}");
            assert_eq!(brain.learned(target), learned, "{what}: weights and traces");
            assert_eq!(brain.state().without_spike_trains(), before, "{what}: everything but the spike trains");
            let element = brain.element(target);
            assert_eq!(element.properties, new, "{what}: properties");
            assert_eq!(
                element.engine_state,
                PlasticBundleState::<f32>::default(),
                "{what}: nothing is left of what the old settings came to, the next burst works it out anew"
            );
            assert_eq!(
                (element.internal, element.variance),
                (internal, variance),
                "{what}: what belongs to the brain"
            );
            brain.check_integrity();
        }
    }
}

/// A brain made with the new settings, that ran as long as `edited`, and has its weights, traces and spike history
fn reference_of(edited: &Brain, new: &Props, shape: Shape) -> Brain {
    let (mut reference, _) = world(new, shape);
    reference.run(HISTORY);
    give_learned_state(edited, &mut reference);
    reference
}

#[test]
fn over_200_bursts_a_brain_after_the_step_is_one_that_had_the_settings_from_the_start() {
    for (name, old, new) in changes() {
        for shape in SHAPES {
            let what = format!("{name}, {shape:?}");
            let (mut edited, target) = learned_world(&old, shape);
            let mut control = learned_world(&old, shape).0;
            edited.replaced(target, new.clone());
            let mut reference = reference_of(&edited, &new, shape);
            assert_eq!(edited.state(), reference.state(), "{what}: the brains start alike");

            let fires = edited.run(200);
            let fires_reference = reference.run(200);
            let mut changes_fires = false;
            for (burst, (edited, reference)) in fires.iter().zip(&fires_reference).enumerate() {
                assert_eq!(edited, reference, "{what}: fires in burst {burst}");
                changes_fires |= edited.iter().any(|(_, neurons)| !neurons.is_empty());
            }
            assert!(changes_fires, "{what}: nothing fires");
            assert_eq!(edited.learned(target), reference.learned(target), "{what}: weights and traces");
            assert_eq!(edited.state(), reference.state(), "{what}: everything after 200 bursts");

            // Without the step the brain learns otherwise, so the comparison says something. A relay that feeds itself fires in every burst
            // whatever the settings, so its weights say nothing
            if !matches!(shape, Shape::SelfConnection) {
                control.run(200);
                assert_ne!(
                    control.learned(target),
                    reference.learned(target),
                    "{what}: the new settings change what is learned"
                );
            }
        }
    }
}

//endregion

//region A longer window

#[test]
fn a_longer_window_lengthens_the_trains_of_both_ends_and_learning_goes_on() {
    let old = gentle();
    let new = with_rule(&old, |rule| rule.window = window(70));
    for shape in SHAPES {
        let what = format!("{shape:?}");
        let (mut brain, target) = learned_world(&old, shape);
        let (source, destination) = ends(shape);
        let touched = [source, destination];
        let ids: Vec<usize> = brain.areas.iter().map(|placed| placed.id).collect();
        let before: Vec<(usize, usize, Vec<Vec<u32>>)> = ids.iter().map(|id| (*id, brain.train_bursts(*id), brain.train_words(*id))).collect();
        for end in touched {
            assert_eq!(brain.train_bursts(end), 32, "{what}: area {end} keeps one word");
        }

        brain.replaced(target, new.clone());
        for (id, bursts, words) in &before {
            if touched.contains(id) {
                assert_eq!(brain.train_bursts(*id), 96, "{what}: area {id} keeps three words");
                for (neuron, now) in brain.train_words(*id).iter().enumerate() {
                    assert_eq!(now[..1], words[neuron][..], "{what}: what area {id} held stays");
                    assert!(now[1..].iter().all(|word| *word == 0), "{what}: the new part of area {id} reads silent");
                }
            } else {
                assert_eq!(brain.train_bursts(*id), *bursts, "{what}: area {id} is not at an end");
                assert_eq!(brain.train_words(*id), *words, "{what}: area {id} is not at an end");
            }
        }
        brain.check_integrity();

        // Learning goes on at once, with what the trains hold
        let weights = brain.learned(target);
        brain.run(40);
        assert_ne!(brain.learned(target), weights, "{what}: learning goes on");
        assert!(
            brain.train_words(destination).iter().flatten().any(|word| *word != 0),
            "{what}: the trains fill up"
        );
        brain.check_integrity();
    }
}

//endregion

//region Frozen, off, a lowered limit, a list of modulators

#[test]
fn a_frozen_bundle_stays_frozen_and_its_weights_do_not_move() {
    for shape in SHAPES {
        let what = format!("{shape:?}");
        let (mut brain, target) = learned_world(&gentle(), shape);
        brain.element_mut(target).internal.is_frozen = true;
        let learned = brain.learned(target);
        brain.replaced(
            target,
            with_rule(&gentle(), |rule| {
                rule.window = window(40);
                rule.learning_rate = 0.2;
            }),
        );
        assert!(brain.element(target).internal.is_frozen, "{what}: still frozen");
        brain.run(60);
        assert_eq!(brain.learned(target), learned, "{what}: nothing moves");
        brain.element_mut(target).internal.is_frozen = false;
        brain.run(40);
        assert_ne!(brain.learned(target), learned, "{what}: it learns when thawed");
    }
}

/// An input that fires by the script, a sink that only it can fire through a learning bundle, and the weights of that bundle
fn passing(props: &Props) -> (Brain, Bundle) {
    let mut brain = Brain::without_chance();
    brain.add(1, 1, Kind::Input, 1.0);
    brain.add(2, 1, Kind::Relay, 1.0);
    let target = brain.learn_with(1, 2, props, SynapticDelay::SHORTEST, |_| 5.0);
    (brain, target)
}

fn fires_of(runs: &[Vec<(usize, Vec<usize>)>], id: usize) -> Vec<bool> {
    runs.iter()
        .map(|burst| burst.iter().any(|(area, neurons)| *area == id && !neurons.is_empty()))
        .collect()
}

#[test]
fn mode_off_stops_the_learning_and_not_the_signals_and_co_firing_goes_on_from_there() {
    let on = with_rule(&gentle(), |rule| rule.learning_rate = 0.01);
    let off = Props {
        mode: PlasticityMode::Off,
        ..on.clone()
    };
    let (mut brain, target) = passing(&on);
    brain.run(HISTORY);
    let learned = brain.learned(target);
    assert_ne!(
        learned.iter().map(|(weight, _)| *weight).collect::<Vec<_>>(),
        vec![5.0f32.to_bits()],
        "it learned"
    );

    brain.replaced(target, off.clone());
    let fires = brain.run(90);
    assert_eq!(brain.learned(target), learned, "weights and traces stop");
    let (mut always_off, _) = passing(&off);
    always_off.run(HISTORY);
    let fires_off = always_off.run(90);
    assert_eq!(fires, fires_off, "the same fires as a brain that never learned");
    let sink = fires_of(&fires, 2);
    assert!(sink.iter().filter(|fired| **fired).count() > 10, "the sink still gets the signals");

    brain.replaced(target, on.clone());
    let mut reference = passing(&on).0;
    reference.run(HISTORY + 90);
    give_learned_state(&brain, &mut reference);
    assert_eq!(brain.state(), reference.state(), "co-firing starts from the weights it was left with");
    let fires = brain.run(60);
    let fires_reference = reference.run(60);
    assert_eq!(fires, fires_reference);
    assert_ne!(brain.learned(target), learned, "learning goes on");
    assert_eq!(brain.learned(target), reference.learned(target));
}

#[test]
fn a_lowered_max_weight_changes_no_weight_and_brings_them_down_as_they_learn() {
    let (mut brain, target) = learned_world(&gentle(), Shape::Plain);
    let weights: Vec<f32> = brain.learned(target).iter().map(|(weight, _)| f32::from_bits(*weight)).collect();
    let (lowest, highest) = weights
        .iter()
        .fold((f32::MAX, f32::MIN), |(low, high), weight| (low.min(*weight), high.max(*weight)));
    let limit = (lowest + highest) / 2.0;
    assert!(weights.iter().any(|weight| *weight > limit), "some weight is above the new limit");
    let learned = brain.learned(target);
    let new = with_rule(&gentle(), |rule| rule.max_weight = Some(limit));
    brain.replaced(target, new.clone());
    assert_eq!(brain.learned(target), learned, "no weight changes with the step");

    let mut reference = reference_of(&brain, &new, Shape::Plain);
    brain.run(300);
    reference.run(300);
    assert_eq!(brain.learned(target), reference.learned(target));
    let now: Vec<f32> = brain.learned(target).iter().map(|(weight, _)| f32::from_bits(*weight)).collect();
    assert!(
        now.iter().all(|weight| *weight <= limit),
        "every weight is at the limit or below: {now:?} against {limit}"
    );
}

#[test]
fn a_bundle_with_a_list_of_modulators_keeps_it() {
    let (mut brain, target) = learned_world(&gentle(), Shape::Plain);
    brain.add(9, 1, Kind::Relay, 1.0);
    let driver = brain.area(9);
    modulate(
        &mut brain.engine,
        vec![(
            modulator(
                driver,
                ModulatorKind::TransmissionGain,
                50.0,
                ModulatorStrength::Fixed,
                ModulatorTiming::EVERY_FIRE,
            ),
            target,
        )],
        None,
    );
    let modulation = brain
        .engine
        .rayon_data
        .table_axon_bundle
        .axon_bundle_lookups
        .get(target)
        .unwrap()
        .modulation;
    assert!(modulation != ModulatorListIndex::NONE, "it has a list");
    brain.replaced(target, with_rule(&gentle(), |rule| rule.window = window(40)));
    let after = brain
        .engine
        .rayon_data
        .table_axon_bundle
        .axon_bundle_lookups
        .get(target)
        .unwrap()
        .modulation;
    assert!(after == modulation, "it keeps the list");
    brain.run(40);
    brain.check_integrity();
}

//endregion

//region Refusals

fn refused(brain: &mut Brain, bundle: Bundle, props: Props, what: &str) -> RemoveError {
    let before = brain.everything();
    let error = brain.replace(bundle, props).expect_err(what);
    assert!(brain.everything() == before, "{what}: the engine is as it was");
    brain.check_integrity();
    error
}

#[test]
fn each_refusal_leaves_the_engine_as_it_was() {
    let (mut brain, target) = learned_world(&gentle(), Shape::Plain);
    let feeder = brain.bundle_of(1, 2);
    let grown = with_rule(&gentle(), |rule| rule.window = window(70));

    let missing = Bundle::quant_from_usize_unchecked(99);
    assert!(
        matches!(refused(&mut brain, missing, grown.clone(), "missing"), ConnectomeReshapeError::PlasticityReplaceBundleMissing(bundle) if bundle == missing)
    );
    assert!(
        matches!(refused(&mut brain, feeder, grown.clone(), "not plastic"), ConnectomeReshapeError::PlasticityReplaceBundleNotPlastic(bundle) if bundle == feeder)
    );

    let rate = with_rule(&gentle(), |rule| rule.learning_rate = 0.0);
    assert!(matches!(
        refused(&mut brain, target, rate, "rate"),
        ConnectomeReshapeError::PlasticityReplaceInvalidSettings(_, SMV2VPlasticPropertiesError::Rule(PlasticityRuleError::InvalidLearningRate(_)))
    ));
    let limit = with_rule(&grown, |rule| rule.max_weight = Some(-1.0));
    assert!(matches!(
        refused(&mut brain, target, limit, "limit"),
        ConnectomeReshapeError::PlasticityReplaceInvalidSettings(_, SMV2VPlasticPropertiesError::Rule(PlasticityRuleError::InvalidMaxWeight(_)))
    ));
    let start = Props {
        start_weight: -1.0,
        ..grown.clone()
    };
    assert!(matches!(
        refused(&mut brain, target, start, "start weight"),
        ConnectomeReshapeError::PlasticityReplaceInvalidSettings(_, SMV2VPlasticPropertiesError::InvalidStartWeight(_))
    ));

    // The memory limit holds the longer trains of both ends to the byte
    let extra = (brain.placed(1).neurons + brain.placed(2).neurons) * (bytes_per_spike_train(96) - bytes_per_spike_train(32));
    let held = brain.engine.rayon_data.estimate_held().needed();
    brain.engine.connectome_allocator.set_most_bytes(held + extra as u64 - 1);
    assert!(matches!(
        refused(&mut brain, target, grown.clone(), "limit"),
        ConnectomeReshapeError::WouldExceedMemory { .. }
    ));
    // A window that needs no longer trains is not held to it
    brain.engine.connectome_allocator.set_most_bytes(held.saturating_sub(1));
    brain.replaced(target, with_rule(&gentle(), |rule| rule.learning_rate = 0.1));
    brain.engine.connectome_allocator.set_most_bytes(held + extra as u64);
    brain.replaced(target, grown);
    brain.run(10);
    brain.check_integrity();

    let (mut brain, target) = learned_world(&gentle(), Shape::Plain);
    brain.try_remove_bundle(target).unwrap();
    assert!(matches!(
        refused(&mut brain, target, gentle(), "removed"),
        ConnectomeReshapeError::PlasticityReplaceBundleMissing(_)
    ));
}

//endregion
