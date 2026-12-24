//! The rules of memory neurons one by one: lowered limit, reused slot, due fires
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{
    MemoryGate, MemoryNeuronDynamics, MemoryRemovalReason, MemoryStepOutcome, MEMORY_FIRE_DELAY_BURSTS,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::NMMemoryFireHashingTrait;
use feagi_basis::prelude::QuantizedDecimalTrait;
use feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
use support::{pattern_of, settings, settings_of, AreaStorage, MemoryNeuron, Model, Small};

/// A lifespan stops growing at the highest number its type counts in ones, and counts down from there
fn a_lifespan_at_the_limit<NM: NMMemoryFireHashingTrait>(expected_most: u32) {
    let most = <NM::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64() as u32;
    assert_eq!(most, expected_most);
    let mut storage = AreaStorage::<NM>::of(1);
    // A threshold no genome can set, so that the neuron stays short-term
    let near = settings_of::<NM>(most - 1, 3, 2 * most, None, true);
    let step = |storage: &mut AreaStorage<NM>, pattern| {
        storage.area().step(pattern, &near, MemoryGate::default(), |_| {});
        storage.neurons[0].lifespan.deref().quant_to_f64()
    };
    let pattern = Some(pattern_of(&[1]));
    assert_eq!(step(&mut storage, pattern), f64::from(most - 1));
    assert_eq!(step(&mut storage, pattern), f64::from(most));
    assert_eq!(step(&mut storage, pattern), f64::from(most));
    assert_eq!(step(&mut storage, None), f64::from(most - 1));
    assert_eq!(step(&mut storage, None), f64::from(most - 2));
}

#[test]
fn a_memory_at_the_limit_neither_grows_past_it_nor_stops_counting_down() {
    a_lifespan_at_the_limit::<Model>(1 << 24);
    a_lifespan_at_the_limit::<Small>(1 << 11);
}

#[test]
fn a_lowered_limit_keeps_the_count_until_neurons_expire() {
    let mut storage = AreaStorage::new(8);
    // No growth and a threshold that is never reached, and a lifespan longer than the test
    let roomy = settings(50, 0, 1_000, Some(4), true);
    for number in 0..4 {
        let outcome = storage.area().step(Some(pattern_of(&[number])), &roomy, MemoryGate::default(), |_| {});
        assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    }
    assert_eq!(storage.counters.in_use, 4);

    // The limit goes down to 2 while 4 neurons are there. A new pattern makes one go and one come, so the count stays
    let lowered = settings(50, 0, 1_000, Some(2), true);
    let mut gone = Vec::new();
    let outcome = storage
        .area()
        .step(Some(pattern_of(&[10])), &lowered, MemoryGate::default(), |removed| gone.push(removed));
    assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].reason, MemoryRemovalReason::MadeRoom);
    assert_eq!(storage.counters.in_use, 4);
    let outcome = storage.area().step(Some(pattern_of(&[11])), &lowered, MemoryGate::default(), |_| {});
    assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    assert_eq!(storage.counters.in_use, 4);
    assert_eq!(storage.counters.evicted, 2);
}

#[test]
fn a_full_area_that_does_not_make_room_drops_the_pattern() {
    let mut storage = AreaStorage::new(2);
    let fixed = settings(50, 0, 1_000, None, false);
    for number in 0..2 {
        storage.area().step(Some(pattern_of(&[number])), &fixed, MemoryGate::default(), |_| {});
    }
    let outcome = storage.area().step(Some(pattern_of(&[5])), &fixed, MemoryGate::default(), |_| {});
    assert_eq!(outcome, MemoryStepOutcome::NoRoom);
    assert_eq!(storage.counters.no_room, 1);
    assert_eq!(storage.counters.in_use, 2);
}

#[test]
fn the_totals_stop_at_the_highest_value() {
    let mut storage = AreaStorage::new(1);
    storage.counters.matched = u32::MAX;
    storage.counters.evicted = u32::MAX;
    storage.counters.no_room = u32::MAX;
    storage.counters.blocked = u32::MAX;
    let making_room = settings(50, 0, 1_000, None, true);
    let fixed = settings(50, 0, 1_000, None, false);
    let frozen = MemoryGate {
        is_frozen: true,
        ..MemoryGate::default()
    };
    let mut step = |number, rules, gate| storage.area().step(Some(pattern_of(&[number])), rules, gate, |_| {});
    // Made, matched, made in the place of the first, dropped for lack of room, dropped while frozen
    assert!(matches!(step(1, &making_room, MemoryGate::default()), MemoryStepOutcome::Created(_)));
    assert!(matches!(step(1, &making_room, MemoryGate::default()), MemoryStepOutcome::Matched(_)));
    assert!(matches!(step(2, &making_room, MemoryGate::default()), MemoryStepOutcome::Created(_)));
    assert_eq!(step(3, &fixed, MemoryGate::default()), MemoryStepOutcome::NoRoom);
    step(4, &making_room, frozen);
    let counters = &storage.counters;
    assert_eq!((counters.matched, counters.evicted, counters.no_room, counters.blocked), (u32::MAX, u32::MAX, u32::MAX, u32::MAX));
}

#[test]
fn a_reused_slot_does_not_own_the_fires_of_the_neuron_before_it() {
    let mut storage = AreaStorage::new(1);
    // A lifespan of 1: the neuron of clock 1 expires in clock 2, and the slot is free for the pattern of clock 3
    let short = settings(1, 0, 1_000, None, true);
    storage.area().step(Some(pattern_of(&[1])), &short, MemoryGate::default(), |_| {});
    let old_owner = storage.neurons[0];
    assert_eq!(old_owner.created, 1);
    storage.area().step(None, &short, MemoryGate::default(), |_| {});
    assert!(!storage.neurons[0].is_in_use());
    storage.area().step(Some(pattern_of(&[2])), &short, MemoryGate::default(), |_| {});
    let new_owner = storage.neurons[0];
    assert_eq!(new_owner.created, 3);
    // A fire of clock 2 belongs to the old owner; one of clock 4 may be the new one's. The burst of creation itself is not "after"
    assert!(old_owner.was_created_before(2));
    assert!(!new_owner.was_created_before(2));
    assert!(!new_owner.was_created_before(3));
    assert!(new_owner.was_created_before(4));
}

#[test]
fn the_creation_clock_may_wrap() {
    let mut storage = AreaStorage::new(1);
    storage
        .area()
        .step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    // The saved form is the only way to put a neuron near the end of the clock
    let text = serde_json::to_string(&storage.neurons[0])
        .expect("serializable")
        .replace("\"created\":1,", "\"created\":4294967295,");
    let neuron: MemoryNeuron = serde_json::from_str(&text).expect("the neuron comes back");
    assert_eq!(neuron.created, u32::MAX);
    assert!(neuron.was_created_before(1));
    assert!(neuron.was_created_before(100));
    assert!(!neuron.was_created_before(u32::MAX));
    assert!(!neuron.was_created_before(u32::MAX - 1));
}

#[test]
fn a_neuron_older_than_half_the_clock_still_owns_its_fires() {
    let mut storage = AreaStorage::new(1);
    storage
        .area()
        .step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    // At 100 bursts per second this is 347 days
    assert!(storage.neurons[0].was_created_before(3_000_000_000));
}

#[test]
fn due_fires_move_down_once_per_burst() {
    let mut storage = AreaStorage::new(1);
    storage
        .area()
        .step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    let neuron = &mut storage.neurons[0];
    neuron.schedule_fire(1);
    neuron.schedule_fire(3);
    let taken: Vec<bool> = (0..5).map(|_| neuron.take_due_fire()).collect();
    assert_eq!(taken, [false, true, false, true, false]);
    // 8 bits is all there is: a later fire is not kept
    neuron.schedule_fire(8);
    assert!(!neuron.take_due_fire());
    neuron.schedule_fire(0);
    assert!(neuron.take_due_fire());
}

#[test]
fn a_pattern_of_burst_t_fires_in_burst_t_plus_2_when_the_step_runs_in_t_plus_1() {
    assert_eq!(MEMORY_FIRE_DELAY_BURSTS, 2);
    let mut storage = AreaStorage::new(1);
    // Burst 1 is the burst after the pattern's burst 0: the step runs there, then the neurons fire (phase 2)
    storage
        .area()
        .step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    let neuron = &mut storage.neurons[0];
    neuron.schedule_fire(MEMORY_FIRE_DELAY_BURSTS - 1);
    assert!(!neuron.take_due_fire(), "burst 1");
    assert!(neuron.take_due_fire(), "burst 2");
}
