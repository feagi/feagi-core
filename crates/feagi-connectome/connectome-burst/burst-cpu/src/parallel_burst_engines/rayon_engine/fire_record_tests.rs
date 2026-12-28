//! The records of past fires against what the engine itself said fired in each burst, and the neuron state against the engine's data

use super::area_removal_tests::{Brain, Kind};
use super::learned_links_tests::{memories, quiet, scene, tick, MemorySpec, MEM, UP};
use super::plastic_synapses_tests::{fire, run_burst, Fiq};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditAreaReset, ConnectomeEditEnum, ConnectomeEditResultantEnum};
use burst_basis::fire_record::{
    ConnectomeEditQueryFireRecord, ConnectomeEditResultantQueryFireRecord, ConnectomeEditSetFireRecording, FireRecordingChange, FiredInBursts,
};
use burst_basis::neuron_inspection::{ConnectomeEditQueryNeuronState, NMNeuronStateTag, NeuronStatePiece, MOST_NEURONS_PER_ANSWER};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use std::num::NonZeroU32;
use std::time::Instant;

fn ask(brain: &mut Brain, query: ConnectomeEditEnum<Fiq>) -> ConnectomeEditResultantEnum<Fiq> {
    assert!(!query.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(query)) {
        Ok(answer) => answer,
        Err(error) => panic!("{error}"),
    }
}

fn set(brain: &mut Brain, id: usize, change: FireRecordingChange) -> Option<u32> {
    let area = brain.area(id);
    match ask(brain, ConnectomeEditSetFireRecording { area, change }.into()) {
        ConnectomeEditResultantEnum::SetFireRecording(answer) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn keep(brain: &mut Brain, id: usize, bursts: u32) -> Option<u32> {
    set(brain, id, FireRecordingChange::Keep(NonZeroU32::new(bursts).unwrap()))
}

fn page(brain: &mut Brain, query: ConnectomeEditQueryFireRecord<Fiq>) -> ConnectomeEditResultantQueryFireRecord<Fiq> {
    match ask(brain, query.into()) {
        ConnectomeEditResultantEnum::QueryFireRecord(answer) => answer,
        _ => panic!("the engine answered with something else"),
    }
}

fn all_of(brain: &mut Brain, id: usize) -> ConnectomeEditQueryFireRecord<Fiq> {
    ConnectomeEditQueryFireRecord {
        area: brain.area(id),
        at: None,
        ages: 1..u32::MAX,
        is_oldest_first: false,
        from_neuron: 0,
    }
}

/// Every (age, neuron or birth number) of an area, the newest first, over as many answers as it takes. Also the number of answers
fn read_all(brain: &mut Brain, id: usize) -> (Vec<(u32, u32)>, usize) {
    let mut query = all_of(brain, id);
    let (mut all, mut answers) = (vec![], 0);
    loop {
        let answer = page(brain, query.clone());
        answers += 1;
        match &answer.fired {
            FiredInBursts::Neurons(list) => all.extend(list.iter().copied()),
            FiredInBursts::Memories(list) => all.extend(list.iter().copied()),
        }
        let Some((age, neuron)) = answer.reached else { return (all, answers) };
        query.at = Some(answer.at);
        query.ages.start = age;
        query.from_neuron = neuron;
    }
}

/// What the engine said fired in `history`, as `read_all` gives it
fn expected(history: &[Vec<(usize, Vec<usize>)>], id: usize) -> Vec<(u32, u32)> {
    let mut all = vec![];
    for (step, fires) in history.iter().rev().enumerate() {
        let neurons = &fires.iter().find(|(of, _)| *of == id).unwrap().1;
        all.extend(neurons.iter().map(|neuron| (step as u32 + 1, *neuron as u32)));
    }
    all
}

fn brain() -> Brain {
    let mut brain = Brain::without_chance();
    for (id, neurons) in [(1, 5), (2, 70), (3, 2000)] {
        brain.add(id, neurons, Kind::Input, 0.0);
    }
    brain
}

#[test]
fn what_fired_comes_back_exactly_and_no_more_than_the_window() {
    let mut brain = brain();
    brain.run(3);
    assert_eq!(keep(&mut brain, 2, 20), Some(20));
    assert_eq!(keep(&mut brain, 3, 20), Some(20));
    let history = brain.run(12);
    assert_eq!(read_all(&mut brain, 2).0, expected(&history, 2));
    let (large, answers) = read_all(&mut brain, 3);
    assert_eq!(large, expected(&history, 3));
    assert!(answers > 12, "a burst of the large area takes more than one answer");

    // Only the newest of the window stay, and a longer window keeps what is held
    assert_eq!(keep(&mut brain, 2, 5), Some(5));
    assert_eq!(read_all(&mut brain, 2).0, expected(&history[7..], 2));
    assert_eq!(keep(&mut brain, 2, 8), Some(8));
    let both: Vec<_> = history[7..].iter().cloned().chain(brain.run(2)).collect();
    assert_eq!(read_all(&mut brain, 2).0, expected(&both, 2));

    // Bursts that ran since the first answer don't shift the ages of the next
    let mut query = all_of(&mut brain, 2);
    query.ages = 1..3;
    let first = page(&mut brain, query.clone());
    brain.run(2);
    query.at = Some(first.at);
    assert_eq!(page(&mut brain, query.clone()).fired, first.fired);

    // The oldest first
    query.at = None;
    query.ages = 7..9;
    query.is_oldest_first = true;
    let FiredInBursts::Neurons(list) = page(&mut brain, query).fired else {
        panic!("not neurons")
    };
    assert_eq!(list.first().unwrap().0, 8);

    // Resumed at an age that was overwritten since: the position is not carried over to another burst
    let mut query = all_of(&mut brain, 2);
    query.ages = 1..10;
    query.is_oldest_first = true;
    let whole = page(&mut brain, query.clone()).fired;
    query.from_neuron = 60;
    assert_eq!(page(&mut brain, query).fired, whole);

    assert_eq!(set(&mut brain, 2, FireRecordingChange::Drop), None);
    let dropped = all_of(&mut brain, 2);
    assert_eq!(page(&mut brain, dropped).record, None);
}

#[test]
fn a_record_that_does_not_fit_is_shorter_and_says_so() {
    let mut brain = brain();
    // 63 words a frame for the large area, which leaves no room for one frame of another
    let most = super::DEFAULT_MOST_FIRE_RECORD_BYTES / (63 * 4);
    assert_eq!(keep(&mut brain, 3, u32::MAX), Some(most as u32));
    assert_eq!(keep(&mut brain, 2, 1), None);
}

#[test]
fn a_record_goes_with_its_area_and_the_others_stay_right() {
    let mut brain = brain();
    for id in [1, 2, 3] {
        keep(&mut brain, id, 20);
    }
    let mut history = brain.run(3);
    brain.remove(2);
    history.extend(brain.run(3));
    assert_eq!(read_all(&mut brain, 1).0, expected(&history, 1));
    // One added into its place has no record, and neither has a resized one
    brain.add(7, 70, Kind::Input, 0.0);
    brain.resize(1, 40);
    for id in [7, 1] {
        let query = all_of(&mut brain, id);
        assert_eq!(page(&mut brain, query).record, None);
    }
    history.extend(brain.run(3));
    assert_eq!(read_all(&mut brain, 3).0, expected(&history, 3));

    // A reset keeps the record
    let area = brain.area(3);
    block_on_thread(brain.engine.run_connectome_edit(ConnectomeEditAreaReset { area }.into()))
        .ok()
        .unwrap();
    assert_eq!(read_all(&mut brain, 3).0, expected(&history, 3));
}

#[test]
fn a_memory_area_names_the_memory_that_was_in_the_slot_then() {
    let mut brain = scene(MemorySpec {
        slots: 1,
        lifespan: 3,
        threshold: 100,
        ..MemorySpec::plain()
    });
    keep(&mut brain, MEM, 40);
    let memory_area = brain.area(MEM);
    let mut fired = 0;
    // Two patterns, each forgotten before the next, so both use the one slot
    for neuron in [0, 1] {
        tick(&mut brain, &[(UP, neuron)]);
        for _ in 0..6 {
            quiet(&mut brain, 1);
            fired += usize::from(!super::combined_tests::fired(&brain.engine, memory_area).is_empty());
        }
    }
    assert!(memories(&brain, MEM).is_empty(), "both are forgotten");
    assert_eq!(fired, 2, "each memory fires once, at its formation");
    // Both are gone, so neither is named
    assert!(read_all(&mut brain, MEM).0.is_empty());

    // A third pattern: only its own fire is named, and not those of the memories that had the slot before
    tick(&mut brain, &[(UP, 2)]);
    quiet(&mut brain, 2);
    let held = memories(&brain, MEM);
    assert_eq!(held.len(), 1);
    assert_eq!(read_all(&mut brain, MEM).0, [(1, held[0].1)]);

    // Cleared, the record keeps its window and holds nothing
    let allocator = &mut brain.engine.connectome_allocator;
    allocator.forget_memories(memory_area, &mut brain.engine.rayon_data).unwrap();
    let query = all_of(&mut brain, MEM);
    let record = page(&mut brain, query).record.unwrap();
    assert_eq!((record.window, record.held), (40, 0));
}

fn state(brain: &mut Brain, id: usize, first: u32, end: u32) -> NeuronStatePiece<NMFeagiLegacyQuantStandard32Bit> {
    let area = brain.area(id);
    match ask(brain, ConnectomeEditQueryNeuronState { area, neurons: first..end }.into()) {
        ConnectomeEditResultantEnum::QueryNeuronState(answer) => match answer.0.unwrap() {
            NMEnum::<NMNeuronStateTag>::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(piece)) => piece,
            _ => panic!("another neuron model"),
        },
        _ => panic!("the engine answered with something else"),
    }
}

#[test]
fn neuron_state_is_what_the_engine_holds() {
    let mut brain = Brain::without_chance();
    brain.add_leaking(1, 3000, Kind::Relay, 1.0, 0.25);
    brain.set_homeostat(1);
    brain.run_silent(1);
    let area = brain.area(1);
    fire(&mut brain.engine, &area, 2999);
    run_burst(&mut brain.engine);
    run_burst(&mut brain.engine);
    let start = brain
        .engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .model_neuron_quant_start
        .quant_to_usize();
    // The homeostat has measured the fire, so the neurons differ and the comparison below says something
    let store = brain.engine.rayon_data.neuron_model_data.feagi_legacy_32_bit.store();
    assert!(store[start + 2999].scratch.leak_state.average != store[start].scratch.leak_state.average);
    let mut first = 0;
    while first < 3000 {
        let piece = state(&mut brain, 1, first, u32::MAX);
        assert_eq!(piece.potentials.len(), MOST_NEURONS_PER_ANSWER.min(3000 - first as usize));
        for (place, potential) in piece.potentials.iter().enumerate() {
            let at = start + first as usize + place;
            assert_eq!(*potential, brain.engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store()[at]);
            let neuron = &brain.engine.rayon_data.neuron_model_data.feagi_legacy_32_bit.store()[at];
            assert_eq!(piece.internal[place].refractory_countdown, neuron.internal.refractory_countdown);
            assert_eq!(piece.variance[place].firing_threshold_offset, neuron.variance.firing_threshold_offset);
            assert_eq!(piece.scratch[place].leak_state.average, neuron.scratch.leak_state.average);
            assert_eq!(piece.scratch[place].leak_state.drive, neuron.scratch.leak_state.drive);
        }
        first += piece.potentials.len() as u32;
    }
    assert!(state(&mut brain, 1, 3000, 3010).potentials.is_empty());

    // A memory area has no such neurons
    let mut memory = scene(MemorySpec::plain());
    let area = memory.area(MEM);
    let answer = match ask(&mut memory, ConnectomeEditQueryNeuronState { area, neurons: 0..10 }.into()) {
        ConnectomeEditResultantEnum::QueryNeuronState(answer) => answer.0.unwrap(),
        _ => panic!("the engine answered with something else"),
    };
    let NMEnum::<NMNeuronStateTag>::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(piece)) = answer else {
        panic!("another neuron model")
    };
    assert!(piece.potentials.is_empty());
}

/// The median time of a burst, in microseconds, over `bursts` bursts
fn median_burst(brain: &mut Brain, bursts: usize) -> u128 {
    let mut times: Vec<u128> = (0..bursts)
        .map(|_| {
            let start = Instant::now();
            run_burst(&mut brain.engine);
            start.elapsed().as_micros()
        })
        .collect();
    times.sort_unstable();
    times[bursts / 2]
}

/// Prints what a record costs a burst. Run it with `--release` on a quiet machine
#[test]
#[ignore = "timing"]
fn fire_record_timing_report() {
    let mut brain = Brain::without_chance();
    brain.add(1, 1_000_000, Kind::Input, 0.0);
    brain.run_silent(100);
    for round in 0..3 {
        set(&mut brain, 1, FireRecordingChange::Drop);
        let without = median_burst(&mut brain, 500);
        keep(&mut brain, 1, 100);
        let recording = median_burst(&mut brain, 500);
        println!("round {round}: a burst of 1,000,000 neurons takes {without} us, recorded {recording} us");
    }
}
