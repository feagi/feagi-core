//! Stopping learning and giving weights back their start, each for one target while its neighbours go on

use super::area_removal_tests::{id, Brain, Kind};
use super::learned_links_tests::{links, props, quiet, report, tick, two_memories, MemorySpec, MEM, MEM2, UP, UP2};
use super::plastic_synapses_tests::{add_plastic_mapping_by, all_to_all, Fiq, PlasticMapping};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{
    ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditLearningSwitch, ConnectomeEditQueryMemoryArea, ConnectomeEditResetWeights,
    ConnectomeEditResultantEnum, LearningTarget, WeightsTarget,
};
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

const RELAY: usize = 60;
const NEURONS: (usize, usize) = (3, 4);

fn switch(brain: &mut Brain, target: LearningTarget<Fiq>, is_frozen: bool) -> Result<(), ConnectomeEditError<Fiq>> {
    let edit: ConnectomeEditEnum<Fiq> = ConnectomeEditLearningSwitch { target, is_frozen }.into();
    assert!(edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit))? {
        ConnectomeEditResultantEnum::LearningSwitch(_) => Ok(()),
        _ => panic!("the engine answered with something else"),
    }
}

fn reset(brain: &mut Brain, target: WeightsTarget<Fiq>) -> Result<(u64, f32), ConnectomeEditError<Fiq>> {
    let edit: ConnectomeEditEnum<Fiq> = ConnectomeEditResetWeights { target }.into();
    assert!(edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit))? {
        ConnectomeEditResultantEnum::ResetWeights(answer) => Ok((answer.synapses, answer.weight)),
        _ => panic!("the engine answered with something else"),
    }
}

/// Two mappings that learn between the same two areas, one after the other in every array of the engine
fn two_plastic_mappings() -> (Brain, [PlasticMapping; 2]) {
    let mut brain = Brain::without_chance();
    brain.add(id::INPUT, NEURONS.0, Kind::Input, 1.0);
    brain.add(RELAY, NEURONS.1, Kind::Relay, 1.0);
    let ends = ((brain.area(id::INPUT), NEURONS.0), (brain.area(RELAY), NEURONS.1));
    let mappings = [0.5, 0.75].map(|start| {
        let mut properties = props(3, 1, 3, 1, PlasticityMode::CoFiring);
        properties.start_weight = start;
        properties.rule.is_associative = false;
        add_plastic_mapping_by(
            &mut brain.engine,
            ends.0 .0,
            ends.1,
            all_to_all(NEURONS.0, NEURONS.1),
            properties,
            SynapticDelay::SHORTEST,
            |_| start,
        )
    });
    (brain, mappings)
}

#[test]
fn a_frozen_axon_bundle_keeps_its_weights_while_the_one_beside_it_learns() {
    let (mut brain, [first, second]) = two_plastic_mappings();
    brain.run(30);
    let before = [first.synapses(&brain.engine), second.synapses(&brain.engine)];
    switch(&mut brain, LearningTarget::AxonBundle(first.axon_bundle), true).unwrap();
    brain.run(30);
    assert_eq!(first.synapses(&brain.engine), before[0]);
    assert_ne!(second.synapses(&brain.engine), before[1]);
    switch(&mut brain, LearningTarget::AxonBundle(first.axon_bundle), false).unwrap();
    brain.run(30);
    assert_ne!(first.synapses(&brain.engine), before[0]);
}

#[test]
fn a_reset_axon_bundle_starts_again_and_the_one_beside_it_does_not_notice() {
    let (mut brain, [first, second]) = two_plastic_mappings();
    let number_synapses = NEURONS.0 * NEURONS.1;
    for (mapping, other, start) in [(&first, &second, 0.5), (&second, &first, 0.75)] {
        brain.run(30);
        // Also while it is frozen
        switch(&mut brain, LearningTarget::AxonBundle(mapping.axon_bundle), true).unwrap();
        let of_other = other.synapses(&brain.engine);
        assert_ne!(mapping.synapses(&brain.engine), vec![SynapseLearning::new(start); number_synapses]);
        assert_eq!(
            reset(&mut brain, WeightsTarget::AxonBundle(mapping.axon_bundle)).unwrap(),
            (number_synapses as u64, start)
        );
        assert_eq!(mapping.synapses(&brain.engine), vec![SynapseLearning::new(start); number_synapses]);
        assert_eq!(other.synapses(&brain.engine), of_other);
        switch(&mut brain, LearningTarget::AxonBundle(mapping.axon_bundle), false).unwrap();
    }
}

/// Two memory areas with a learned mapping from the first to the second, which holds a link
fn learned_brain() -> Brain {
    let mut brain = two_memories(MemorySpec::plain(), MemorySpec::plain(), props(3, 1, 3, 1, PlasticityMode::CoFiring));
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    quiet(&mut brain, 8);
    assert_eq!(links(&mut brain, MEM, MEM2).len(), 1);
    brain
}

/// Known patterns at both ends, by which the link learns, then a new one at the source, which makes a memory and a link
fn play(brain: &mut Brain) {
    for fires in [[(UP, 0), (UP2, 0)], [(UP, 1), (UP2, 0)]] {
        tick(brain, &fires);
        quiet(brain, 8);
    }
}

#[test]
fn a_frozen_learned_mapping_or_memory_area_keeps_its_links_and_is_reported() {
    for by_area in [false, true] {
        let mut brain = learned_brain();
        let (source, destination) = (brain.area(MEM), brain.area(MEM2));
        let target = if by_area {
            LearningTarget::MemoryArea(source)
        } else {
            LearningTarget::LearnedMapping { source, destination }
        };
        let before = links(&mut brain, MEM, MEM2);
        switch(&mut brain, target, true).unwrap();
        assert_eq!(report(&mut brain, MEM, MEM2).unwrap().is_learning_frozen, !by_area);
        let query = ConnectomeEditQueryMemoryArea { area: source };
        let Ok(ConnectomeEditResultantEnum::QueryMemoryArea(memory)) = block_on_thread(brain.engine.run_connectome_edit(query.into())) else {
            panic!("no answer")
        };
        assert_eq!(memory.0.unwrap().is_learning_frozen, by_area);
        play(&mut brain);
        assert_eq!(links(&mut brain, MEM, MEM2), before);
        switch(&mut brain, target, false).unwrap();
        play(&mut brain);
        assert_ne!(links(&mut brain, MEM, MEM2), before);
    }
}

#[test]
fn a_reset_learned_mapping_keeps_its_links_with_the_weight_of_new_ones() {
    let mut brain = learned_brain();
    play(&mut brain);
    play(&mut brain);
    let before = links(&mut brain, MEM, MEM2);
    let (source, destination) = (brain.area(MEM), brain.area(MEM2));
    let (count, weight) = reset(&mut brain, WeightsTarget::LearnedMapping { source, destination }).unwrap();
    let after = links(&mut brain, MEM, MEM2);
    assert_ne!(before, after);
    assert_eq!((count as usize, after.len()), (before.len(), before.len()));
    // The first four say which memories a link joins
    for (was, is) in before.iter().zip(&after) {
        assert_eq!((was.0, was.1, was.2, was.3), (is.0, is.1, is.2, is.3));
        assert_eq!((is.4, is.5), (weight, 0.0));
    }
}

#[test]
fn what_is_not_there_or_does_not_learn_is_refused_without_corruption() {
    let (mut brain, _) = two_plastic_mappings();
    brain.link(id::INPUT, RELAY);
    let fixed = brain.links.last().unwrap().bundle;
    let (source, destination) = (brain.area(id::INPUT), brain.area(RELAY));
    let nothing = EngineAxonBundleIndex::quant_from_usize_unchecked(99);
    let state = brain.state();
    let errors = [
        switch(&mut brain, LearningTarget::AxonBundle(fixed), true).unwrap_err(),
        switch(&mut brain, LearningTarget::MemoryArea(source), true).unwrap_err(),
        reset(&mut brain, WeightsTarget::AxonBundle(fixed)).unwrap_err(),
    ];
    assert!(errors
        .iter()
        .all(|error| matches!(error, ConnectomeEditError::LearningTargetDoesNotLearn) && !error.is_connectome_corrupted()));
    let errors = [
        switch(&mut brain, LearningTarget::AxonBundle(nothing), true).unwrap_err(),
        switch(&mut brain, LearningTarget::LearnedMapping { source, destination }, true).unwrap_err(),
        reset(&mut brain, WeightsTarget::AxonBundle(nothing)).unwrap_err(),
        reset(&mut brain, WeightsTarget::LearnedMapping { source, destination }).unwrap_err(),
    ];
    assert!(errors
        .iter()
        .all(|error| matches!(error, ConnectomeEditError::LearningTargetMissing) && !error.is_connectome_corrupted()));
    assert_eq!(brain.state(), state);
}
