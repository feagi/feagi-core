//! Removing one learned mapping, and giving one other settings. What is expected comes from a brain that never had the mapping, from one that
//! had the new settings from its start, or from the rules of learning

use super::area_removal_tests::{compare_runs, Brain, Kind, RemoveError};
use super::combined_tests::fired;
use super::learned_links_tests::{
    add_memory_with, give_reward_list, links, memories, memory_fires, props, quiet, report, scene, tick, try_learned, MemorySpec, MEM, MEM2, ORD, UP,
    UP2,
};
use super::plastic_synapses_tests::Fiq;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError};
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepLearnedMappingRemove, ConnectomeReshapeStepLearnedMappingSettingsReplace};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Properties = SMV2VPlasticDataAxonBundleProperties;

const UP3: usize = 7;
const MEM3: usize = 9;
const OTHER: usize = 10;

fn delay(bursts: u8) -> SynapticDelay {
    SynapticDelay::new(bursts).unwrap()
}

fn learning(window: u16) -> Properties {
    props(window, 1, 3, 1, PlasticityMode::CoFiring)
}

fn send(brain: &mut Brain, step: ConnectomeEditEnum<Fiq>) -> Result<(), RemoveError> {
    assert!(step.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(step)) {
        Ok(_) => Ok(()),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        Err(other) => panic!("another error: {other}"),
    }
}

fn remove(brain: &mut Brain, from: usize, to: usize) -> Result<(), RemoveError> {
    let (source_index, destination_index) = (brain.area(from), brain.area(to));
    send(
        brain,
        ConnectomeReshapeStepLearnedMappingRemove {
            source_index,
            destination_index,
        }
        .into(),
    )
}

fn replace(brain: &mut Brain, from: usize, to: usize, properties: Properties, delay: SynapticDelay) -> Result<(), RemoveError> {
    let (source_index, destination_index) = (brain.area(from), brain.area(to));
    let step = ConnectomeReshapeStepLearnedMappingSettingsReplace {
        source_index,
        destination_index,
        properties: SMV2VPlasticQuantEnum::Float32(properties),
        delay,
    };
    send(brain, step.into())
}

fn on_threads(test: impl Fn() + Sync) {
    for threads in [1, 8] {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(&test);
    }
}

/// Three memory areas that each learn onto the same destination, each with a delay of its own, and the first onto another area too. The first
/// sends nothing, so whatever becomes of its mappings changes no other area
fn three(into_memory: bool, first: Option<(Properties, u8)>) -> Brain {
    let mut brain = Brain::without_chance();
    for source in [UP, UP2, UP3] {
        brain.add(source, 4, Kind::Input, 1.0);
    }
    brain.add(OTHER, 3, Kind::Input, 1.0);
    let spec = |id: usize| MemorySpec {
        slots: 16,
        lifespan: 30,
        threshold: 60,
        psp: if id == MEM { 0.0 } else { 1.0 },
        ..MemorySpec::plain()
    };
    for (memory, source) in [(MEM, UP), (MEM2, UP2), (MEM3, UP3)] {
        add_memory_with(&mut brain, memory, spec(memory));
        brain.add_memory_input(memory, source);
    }
    if into_memory {
        add_memory_with(&mut brain, ORD, spec(ORD));
        brain.add_memory_input(ORD, UP2);
    } else {
        brain.add(ORD, 4, Kind::Relay, 1.0);
        brain.link(UP2, ORD);
    }
    if let Some((properties, bursts)) = first {
        try_learned(&mut brain, MEM, ORD, properties, delay(bursts), None).unwrap();
    }
    try_learned(&mut brain, MEM2, ORD, learning(2), delay(1), None).unwrap();
    try_learned(&mut brain, MEM3, ORD, learning(2), delay(2), None).unwrap();
    try_learned(&mut brain, MEM, OTHER, learning(2), delay(1), None).unwrap();
    brain
}

/// The two brains are the same in all but the length of the spike trains, which an area keeps
fn assert_same(edited: &mut Brain, reference: &mut Brain, mappings: &[(usize, usize)], what: &str) {
    for (from, to) in mappings {
        assert_eq!(links(edited, *from, *to), links(reference, *from, *to), "{what}: links {from} to {to}");
        assert_eq!(report(edited, *from, *to), report(reference, *from, *to), "{what}: report {from} to {to}");
    }
    for id in [MEM, MEM2, MEM3] {
        assert_eq!(memories(edited, id), memories(reference, id), "{what}: memories of {id}");
    }
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains(), "{what}");
    edited.check_integrity();
}

const THE_OTHERS: [(usize, usize); 3] = [(MEM2, ORD), (MEM3, ORD), (MEM, OTHER)];

/// The first of three goes, so the slots of the other two move. The delay of the first is the longest, and what the others sent is on its way
#[test]
fn the_brain_goes_on_as_one_that_never_had_the_mapping() {
    on_threads(|| {
        for into_memory in [false, true] {
            let what = format!("into a memory area: {into_memory}");
            let mut edited = three(into_memory, Some((learning(4), 3)));
            let mut reference = three(into_memory, None);
            compare_runs(&edited.run(150), &reference.run(150), &what);
            assert!(!links(&mut edited, MEM, ORD).is_empty(), "{what}: the mapping learned nothing");
            assert!(!links(&mut edited, MEM2, ORD).is_empty(), "{what}: the second learned nothing");
            remove(&mut edited, MEM, ORD).unwrap();
            assert_eq!(report(&mut edited, MEM, ORD), None);
            // How many links leave each source is counted again in the next burst, as after every link that goes
            let (now, never) = (edited.state().without_inverse(), reference.state().without_inverse());
            assert_eq!(now.without_spike_trains(), never.without_spike_trains(), "{what}: right after");
            compare_runs(&edited.run(150), &reference.run(150), &what);
            assert_same(&mut edited, &mut reference, &THE_OTHERS, &what);
        }
    });
}

#[test]
fn a_mapping_can_be_made_again_after_its_removal_and_starts_empty() {
    let mut edited = three(false, Some((learning(4), 3)));
    edited.run(150);
    remove(&mut edited, MEM, ORD).unwrap();
    assert!(matches!(remove(&mut edited, MEM, ORD), Err(RemoveError::LearnedMappingMissing)));
    try_learned(&mut edited, MEM, ORD, learning(2), delay(5), None).unwrap();
    assert!(links(&mut edited, MEM, ORD).is_empty());
    edited.run(100);
    assert!(!links(&mut edited, MEM, ORD).is_empty());
    edited.check_integrity();
}

/// Settings given before the first burst are those the mapping was made with. Windows go across the temporal depth of 1 both ways, and
/// delays need longer and shorter rings
#[test]
fn settings_given_at_the_start_are_as_those_a_mapping_is_made_with() {
    on_threads(|| {
        for into_memory in [false, true] {
            for ((window, bursts), (new_window, new_bursts)) in
                [((1, 1), (6, 1)), ((6, 1), (1, 1)), ((3, 1), (3, 9)), ((3, 9), (2, 1)), ((2, 4), (5, 2))]
            {
                let what = format!("{into_memory}, window {window} to {new_window}, delay {bursts} to {new_bursts}");
                let mut new = props(new_window, 2, 5, 2, PlasticityMode::CoFiring);
                new.is_inhibitory = true;
                let mut edited = three(into_memory, Some((learning(window), bursts)));
                let mut reference = three(into_memory, Some((new.clone(), new_bursts)));
                replace(&mut edited, MEM, ORD, new, delay(new_bursts)).unwrap();
                compare_runs(&edited.run(120), &reference.run(120), &what);
                assert!(!links(&mut edited, MEM, ORD).is_empty(), "{what}: nothing learned");
                assert_same(&mut edited, &mut reference, &[(MEM, ORD), (MEM2, ORD), (MEM3, ORD), (MEM, OTHER)], &what);
            }
        }
    });
}

/// In a brain that has learned: every link stays with its weight and trace, whatever the settings, and so does all else
#[test]
fn the_links_the_limit_and_the_switch_stay() {
    on_threads(|| {
        for (window, bursts) in [(1, 3), (7, 3), (4, 1), (4, 12), (9, 2)] {
            let what = format!("window {window}, delay {bursts}");
            let mut edited = three(false, Some((learning(4), 3)));
            edited.run(150);
            let area = (edited.area(MEM), edited.area(ORD));
            edited
                .engine
                .rayon_data
                .learned_mappings
                .find_mut(area.0, area.1)
                .unwrap()
                .internal
                .is_frozen = true;
            let before: Vec<_> = [(MEM, ORD), (MEM2, ORD), (MEM3, ORD), (MEM, OTHER)]
                .into_iter()
                .map(|(from, to)| (links(&mut edited, from, to), report(&mut edited, from, to)))
                .collect();
            assert!(before.iter().take(2).all(|(links, _)| !links.is_empty()));
            replace(&mut edited, MEM, ORD, props(window, 2, 5, 2, PlasticityMode::CoFiring), delay(bursts)).unwrap();
            let after: Vec<_> = [(MEM, ORD), (MEM2, ORD), (MEM3, ORD), (MEM, OTHER)]
                .into_iter()
                .map(|(from, to)| (links(&mut edited, from, to), report(&mut edited, from, to)))
                .collect();
            assert_eq!(after, before, "{what}");
            assert!(report(&mut edited, MEM, ORD).unwrap().is_learning_frozen);
            edited.check_integrity();
            edited.run(60);
            edited.check_integrity();
        }
    });
}

/// The rules of learning, after an edit: the step is the new one, and what is sent arrives after the new delay
#[test]
fn a_learned_link_goes_on_with_the_new_step_and_the_new_delay() {
    for new_delay in [1u8, 4] {
        let mut brain = scene(MemorySpec::plain());
        brain.add(ORD, 3, Kind::Relay, 1.0);
        // A window of 1 burst, so that only the burst of the fire counts
        try_learned(&mut brain, MEM, ORD, learning(1), delay(2), None).unwrap();
        tick(&mut brain, &[(UP, 0)]);
        quiet(&mut brain, 1);
        tick(&mut brain, &[(ORD, 0)]);
        assert_eq!(links(&mut brain, MEM, ORD), [(0, 0, 0, 0, 3.0, 0.0)]);
        quiet(&mut brain, 4);

        replace(&mut brain, MEM, ORD, props(1, 2, 5, 1, PlasticityMode::CoFiring), delay(new_delay)).unwrap();
        tick(&mut brain, &[(UP, 0)]);
        quiet(&mut brain, 1);
        // The memory fires again, together with its destination: a step up of 2 x 5
        tick(&mut brain, &[(ORD, 0)]);
        assert_eq!(memory_fires(&brain, MEM), [0]);
        assert_eq!(links(&mut brain, MEM, ORD)[0].4, 13.0);
        // What it sent arrives after the new delay, and nothing else makes the neuron fire
        let mut arrivals = vec![];
        for burst in 1..=8u8 {
            quiet(&mut brain, 1);
            if fired(&brain.engine, brain.area(ORD)).contains(&0) {
                arrivals.push(burst);
            }
        }
        assert_eq!(arrivals, [new_delay]);
    }
}

#[test]
fn every_refusal_changes_nothing() {
    let mut brain = three(false, Some((learning(2), 1)));
    brain.run(100);
    let before = (brain.state(), links(&mut brain, MEM, ORD));
    let missing = EngineCorticalIndex::quant_from_usize_unchecked(999);
    let (memory, destination) = (brain.area(MEM), brain.area(ORD));
    for (source_index, destination_index) in [(missing, destination), (memory, missing)] {
        let refusal = send(
            &mut brain,
            ConnectomeReshapeStepLearnedMappingRemove {
                source_index,
                destination_index,
            }
            .into(),
        )
        .unwrap_err();
        assert!(matches!(refusal, RemoveError::InvalidCorticalAreaIndex(_)), "{refusal}");
        assert!(!refusal.is_corrupted());
    }
    for (from, to) in [(ORD, MEM), (UP, MEM), (MEM2, OTHER)] {
        assert!(matches!(remove(&mut brain, from, to), Err(RemoveError::LearnedMappingMissing)));
        assert!(matches!(
            replace(&mut brain, from, to, learning(2), delay(1)),
            Err(RemoveError::LearnedMappingMissing)
        ));
    }
    let mut refused = learning(2);
    refused.rule.is_associative = false;
    assert!(matches!(
        replace(&mut brain, MEM, ORD, refused, delay(1)),
        Err(RemoveError::LearnedMappingNotAssociative)
    ));
    let mut refused = learning(2);
    refused.rule.learning_rate = 0.0;
    assert!(matches!(
        replace(&mut brain, MEM, ORD, refused, delay(9)),
        Err(RemoveError::LearnedMappingSettingsRefused(_))
    ));

    // The memory limit, for a longer ring and for longer spike trains
    let held = brain.engine.rayon_data.estimate_held().needed();
    brain.engine.connectome_allocator.set_most_bytes(held);
    for (window, bursts) in [(2, 200), (3_000, 1), (3_000, 200)] {
        let refusal = replace(&mut brain, MEM, ORD, learning(window), delay(bursts)).unwrap_err();
        assert!(matches!(refusal, RemoveError::WouldExceedMemory { .. }), "{refusal}");
        assert!(!refusal.is_corrupted());
    }
    assert_eq!((brain.state(), links(&mut brain, MEM, ORD)), before);

    // Settings that need no more memory are taken at the limit, and so is a removal, even when more is held than the limit by now
    replace(&mut brain, MEM, ORD, props(1, 2, 5, 2, PlasticityMode::CoFiring), delay(1)).unwrap();
    brain.engine.connectome_allocator.set_most_bytes(held / 2);
    remove(&mut brain, MEM, ORD).unwrap();
    brain.check_integrity();
}

/// A list of modulators names its mapping, so the mapping stays while it has one. Its settings can change, and the list stays
#[test]
fn a_mapping_with_a_list_of_modulators_keeps_it_and_is_not_removed() {
    let mut brain = three(false, Some((learning(2), 1)));
    give_reward_list(&mut brain, MEM, ORD);
    let list = |brain: &Brain| {
        brain
            .engine
            .rayon_data
            .learned_mappings
            .find(brain.area(MEM), brain.area(ORD))
            .unwrap()
            .modulation
    };
    let before = list(&brain);
    assert!(matches!(remove(&mut brain, MEM, ORD), Err(RemoveError::LearnedMappingHasModulatorList)));
    replace(&mut brain, MEM, ORD, props(3, 1, 3, 1, PlasticityMode::RewardGated), delay(2)).unwrap();
    assert_eq!(list(&brain), before);
}
