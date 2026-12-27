//! Taking an input from a memory area while its source stays. The check that matters most is the one of `area_removal_tests`: the brain
//! goes on as one that never had the input

use super::area_removal_tests::{empty_windows, id, memory_case, Brain, Kind};
use super::combined_tests::edit;
use super::plastic_synapses_tests::Area;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{
    ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditQueryMemoryArea, ConnectomeEditResultantEnum, MemoryAreaReport,
};
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepMemoryInputRemove};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

const SOURCE: usize = 70;
const OTHER: usize = 71;

fn remove_step(source: Area, memory: Area) -> ConnectomeEditEnum<super::plastic_synapses_tests::Fiq> {
    ConnectomeReshapeStepMemoryInputRemove {
        source_index: source,
        memory_index: memory,
    }
    .into()
}

fn remove_input(brain: &mut Brain, memory: usize, source: usize) {
    let step = remove_step(brain.area(source), brain.area(memory));
    assert!(step.pauses_bursting());
    edit(&mut brain.engine, step);
    brain.inputs.retain(|input| *input != (memory, source));
    brain.twins.retain(|twin| twin.memory != memory || twin.source != source);
}

fn report(brain: &mut Brain, area: usize) -> Option<MemoryAreaReport> {
    let query: ConnectomeEditEnum<_> = ConnectomeEditQueryMemoryArea { area: brain.area(area) }.into();
    assert!(!query.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(query)) {
        Ok(ConnectomeEditResultantEnum::QueryMemoryArea(answer)) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

/// A memory area with a depth of 3 and two sources that fire. No twin
fn two_inputs() -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    for source in [SOURCE, OTHER] {
        brain.add(source, 3, Kind::Relay, 1.0);
        brain.link(id::INPUT, source);
    }
    brain.add_memory(id::MEMORY, 3);
    brain.add_memory_input(id::MEMORY, SOURCE);
    brain.add_memory_input(id::MEMORY, OTHER);
    brain
}

/// The twin stays as an area like any other. Taking it and the source away afterwards leaves the brain that never had them, with the twin of
/// the other input playing back as before. On 1 and on 8 threads
#[test]
fn the_brain_goes_on_as_one_that_never_had_the_input() {
    for threads in [1, 8] {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            memory_case(true, |brain| {
                let (source, twin) = (50, 52);
                assert!(matches!(
                    brain.try_remove(twin),
                    Err(ConnectomeReshapeError::CorticalAreaStillConnected(_))
                ));
                remove_input(brain, id::MEMORY, source);
                brain.check_integrity();
                brain.remove(twin);
                brain.remove(source);
            });
        });
    }
}

/// Memories stay while the input is gone, and match again once it is back: the brain goes on as one that kept it, except for the burst and
/// the window it had seen
#[test]
fn an_input_that_comes_back_finds_its_memories() {
    let mut edited = two_inputs();
    let mut reference = two_inputs();
    edited.run(150);
    reference.run(150);
    let before = report(&mut edited, id::MEMORY).unwrap();
    assert!(before.memories > 0 && before.matched > 0, "{before:?}");
    // Both, so that they come back in the same order
    for source in [SOURCE, OTHER] {
        remove_input(&mut edited, id::MEMORY, source);
    }
    assert!(edited.engine.rayon_data.memory_areas.sources.is_empty());
    assert_eq!(report(&mut edited, id::MEMORY), Some(before));
    for source in [SOURCE, OTHER] {
        edited.add_memory_input(id::MEMORY, source);
    }
    empty_windows(&mut reference);
    reference.engine.rayon_data.memory_areas.fingerprints.fill(FiringFingerprint::default());
    assert_eq!(edited.state(), reference.state());
    let (after, after_reference) = (edited.run(300), reference.run(300));
    assert_eq!(after, after_reference);
    assert_eq!(edited.state(), reference.state());
    let last = report(&mut edited, id::MEMORY).unwrap();
    assert!(last.matched > before.matched);
    assert_eq!(Some(last), report(&mut reference, id::MEMORY));
}

/// A memory made after an input went or came never mixes bursts of before and after
#[test]
fn the_window_starts_again_when_the_inputs_change() {
    let mut brain = two_inputs();
    brain.run(50);
    let window = |brain: &Brain| brain.engine.rayon_data.memory_areas.standard_32_bit.areas[0].window.clone();
    assert!(window(&brain).iter().any(|burst| *burst != 0));
    remove_input(&mut brain, id::MEMORY, OTHER);
    assert_eq!(window(&brain), [0; 3]);
    brain.run(50);
    assert!(window(&brain).iter().any(|burst| *burst != 0));
    brain.add_memory_input(id::MEMORY, OTHER);
    assert_eq!(window(&brain), [0; 3]);
}

#[test]
fn every_refusal_changes_nothing() {
    let mut brain = two_inputs();
    brain.run(50);
    let before = brain.state();
    let missing = EngineCorticalIndex::quant_from_usize_unchecked(999);
    let (input, source, memory) = (brain.area(id::INPUT), brain.area(SOURCE), brain.area(id::MEMORY));
    // No input of it, the other way round, no memory area, and areas that don't exist
    for (from, to, is_missing_area) in [
        (input, memory, false),
        (memory, source, false),
        (input, source, false),
        (missing, memory, true),
        (source, missing, true),
    ] {
        let Err(ConnectomeEditError::ConnectomeReshapingError(error)) = block_on_thread(brain.engine.run_connectome_edit(remove_step(from, to)))
        else {
            panic!("the engine takes it");
        };
        match is_missing_area {
            true => assert!(matches!(error, ConnectomeReshapeError::InvalidCorticalAreaIndex(_)), "{error}"),
            false => assert!(matches!(error, ConnectomeReshapeError::MemoryInputMissing(_)), "{error}"),
        }
        assert!(!error.is_corrupted(), "{error}");
        assert_eq!(brain.state(), before);
    }
    assert_eq!(report(&mut brain, SOURCE), None, "not a memory area");
}
