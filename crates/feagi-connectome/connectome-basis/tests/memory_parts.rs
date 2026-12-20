//! The smaller parts and rules one by one: lowered limit, reused slot, due fires, pattern index, replay pool
#[path = "memory_support/mod.rs"]
mod support;

use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{
    MemoryGate, MemoryNeuron, MemoryRemovalReason, MemoryStepOutcome, MEMORY_FIRE_DELAY_BURSTS,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use support::{pattern_of, settings, AreaStorage, TestRng};

#[test]
fn a_lowered_limit_keeps_the_count_until_neurons_expire() {
    let mut storage = AreaStorage::new(8);
    // No growth and a threshold that is never reached, and a lifespan longer than the test
    let roomy = settings(50, 0, 1_000, Some(4), true);
    for number in 0..4 {
        let outcome = storage.area().step(Some(pattern_of(&[number])), &roomy, MemoryGate::default(), |_| {});
        assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    }
    assert_eq!(storage.counters.in_use(), 4);

    // The limit goes down to 2 while 4 neurons are there. A new pattern makes one go and one come, so the count stays
    let lowered = settings(50, 0, 1_000, Some(2), true);
    let mut gone = Vec::new();
    let outcome = storage.area().step(Some(pattern_of(&[10])), &lowered, MemoryGate::default(), |removed| gone.push(removed));
    assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].reason, MemoryRemovalReason::MadeRoom);
    assert_eq!(storage.counters.in_use(), 4);
    let outcome = storage.area().step(Some(pattern_of(&[11])), &lowered, MemoryGate::default(), |_| {});
    assert!(matches!(outcome, MemoryStepOutcome::Created(_)));
    assert_eq!(storage.counters.in_use(), 4);
    assert_eq!(storage.counters.evicted(), 2);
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
    assert_eq!(storage.counters.no_room(), 1);
    assert_eq!(storage.counters.in_use(), 2);
}

#[test]
fn a_reused_slot_does_not_own_the_fires_of_the_neuron_before_it() {
    let mut storage = AreaStorage::new(1);
    // A lifespan of 1: the neuron of clock 1 expires in clock 2, and the slot is free for the pattern of clock 3
    let short = settings(1, 0, 1_000, None, true);
    storage.area().step(Some(pattern_of(&[1])), &short, MemoryGate::default(), |_| {});
    let old_owner = storage.neurons[0];
    assert_eq!(old_owner.created(), 1);
    storage.area().step(None, &short, MemoryGate::default(), |_| {});
    assert!(!storage.neurons[0].is_in_use());
    storage.area().step(Some(pattern_of(&[2])), &short, MemoryGate::default(), |_| {});
    let new_owner = storage.neurons[0];
    assert_eq!(new_owner.created(), 3);
    // A fire of clock 2 belongs to the old owner; one of clock 4 may be the new one's. The burst of creation itself is not "after"
    assert!(old_owner.was_created_before(2));
    assert!(!new_owner.was_created_before(2));
    assert!(!new_owner.was_created_before(3));
    assert!(new_owner.was_created_before(4));
}

#[test]
fn the_creation_clock_may_wrap() {
    let mut storage = AreaStorage::new(1);
    storage.area().step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    // The saved form is the only way to put a neuron near the end of the clock
    let text = serde_json::to_string(&storage.neurons[0]).expect("serializable").replace("\"created\":1,", "\"created\":4294967295,");
    let neuron: MemoryNeuron = serde_json::from_str(&text).expect("the neuron comes back");
    assert_eq!(neuron.created(), u32::MAX);
    assert!(neuron.was_created_before(1));
    assert!(neuron.was_created_before(100));
    assert!(!neuron.was_created_before(u32::MAX));
    assert!(!neuron.was_created_before(u32::MAX - 1));
}

#[test]
fn a_neuron_older_than_half_the_clock_still_owns_its_fires() {
    let mut storage = AreaStorage::new(1);
    storage.area().step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    // At 100 bursts per second this is 347 days
    assert!(storage.neurons[0].was_created_before(3_000_000_000));
}

#[test]
fn due_fires_move_down_once_per_burst() {
    let mut storage = AreaStorage::new(1);
    storage.area().step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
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
    storage.area().step(Some(pattern_of(&[1])), &settings(5, 0, 100, None, true), MemoryGate::default(), |_| {});
    let neuron = &mut storage.neurons[0];
    neuron.schedule_fire(MEMORY_FIRE_DELAY_BURSTS - 1);
    assert!(!neuron.take_due_fire(), "burst 1");
    assert!(neuron.take_due_fire(), "burst 2");
}

#[test]
fn index_finds_and_removes_with_collisions() {
    assert_eq!(PatternIndex::table_length(0), 1);
    assert_eq!(PatternIndex::table_length(5), 16);
    assert_eq!(PatternIndex::table_length(8), 16);
    assert_eq!(PatternIndex::table_length(9), 32);
    assert!(PatternIndex::new(&mut [0u32; 3]).is_none());

    const SLOTS: usize = 16;
    // Twice the slots is the least, so runs are long and collisions certain
    let mut table = vec![PatternIndex::EMPTY; PatternIndex::table_length(SLOTS)];
    let patterns: Vec<PatternId> = (0..SLOTS as u32).map(|number| pattern_of(&[number])).collect();
    let mut index = PatternIndex::new(&mut table).expect("a power of two");
    index.clear();
    for (slot, pattern) in patterns.iter().enumerate() {
        assert!(index.insert(slot as u32, *pattern));
    }
    let pattern_of_slot = |slot: u32| patterns[slot as usize];
    for (slot, pattern) in patterns.iter().enumerate() {
        assert_eq!(index.find(*pattern, pattern_of_slot), Some(slot as u32));
    }
    let mut rng = TestRng(7);
    let mut present = [true; SLOTS];
    for _ in 0..200 {
        let slot = rng.below(SLOTS as u64) as usize;
        if present[slot] {
            assert!(index.remove(slot as u32, patterns[slot], pattern_of_slot));
            present[slot] = false;
        } else {
            assert!(!index.remove(slot as u32, patterns[slot], pattern_of_slot));
            assert!(index.insert(slot as u32, patterns[slot]));
            present[slot] = true;
        }
        for (other, pattern) in patterns.iter().enumerate() {
            let expected = present[other].then_some(other as u32);
            assert_eq!(index.find(*pattern, pattern_of_slot), expected);
        }
    }
}

fn played(pool: &ReplayPool<'_>, slot: u32, burst: u16) -> Vec<(u8, u32)> {
    let mut list = Vec::new();
    pool.play(slot, burst, |source, neuron| list.push((source, neuron)));
    // The order is not specified, so the tests compare sets
    list.sort_unstable();
    list
}

#[test]
fn replay_pool_stores_plays_and_frees() {
    assert_eq!(ReplayPool::blocks_for(0), 0);
    assert_eq!(ReplayPool::blocks_for(1), 1);
    assert_eq!(ReplayPool::blocks_for(6), 1);
    assert_eq!(ReplayPool::blocks_for(7), 2);

    let mut blocks = vec![ReplayBlock::EMPTY; 4];
    let mut first_free = NO_REPLAY_BLOCK;
    let mut first_of_slot = vec![NO_REPLAY_BLOCK; 3];
    let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(0);
    assert_eq!(pool.free_blocks(), 4);

    // 10 neurons of one burst and source take 2 blocks; 3 of another burst and source take 1
    pool.store(0, 0, 1, 100..110).expect("room");
    pool.store(0, 1, 2, 200..203).expect("room");
    assert_eq!(pool.free_blocks(), 1);
    assert_eq!(played(&pool, 0, 0), (100..110).map(|n| (1, n)).collect::<Vec<_>>());
    assert_eq!(played(&pool, 0, 1), vec![(2, 200), (2, 201), (2, 202)]);
    assert!(played(&pool, 0, 2).is_empty());
    assert!(played(&pool, 1, 0).is_empty());

    // Nothing stored takes nothing
    pool.store(1, 0, 0, core::iter::empty()).expect("nothing to keep");
    assert_eq!(pool.free_blocks(), 1);

    // Slot 1 gets one block, then asks for more than is left: it keeps nothing, not even the block it had
    pool.store(1, 0, 0, 0..4).expect("room");
    assert_eq!(pool.free_blocks(), 0);
    assert!(pool.store(1, 1, 0, 0..13).is_err());
    // 3 of the 4 blocks belong to slot 0
    assert_eq!(pool.free_blocks(), 1);
    assert!(played(&pool, 1, 0).is_empty());
    // The other slot is untouched
    assert_eq!(played(&pool, 0, 0).len(), 10);

    // Forgetting gives the blocks back, and a longer pool can be linked in
    pool.forget(0);
    assert_eq!(pool.free_blocks(), 4);
    blocks.resize(8, ReplayBlock::EMPTY);
    let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(4);
    assert_eq!(pool.free_blocks(), 8);
    pool.store(2, 3, 0, 0..48).expect("8 blocks of 6");
    assert_eq!(pool.free_blocks(), 0);
    assert_eq!(played(&pool, 2, 3).len(), 48);
}

#[test]
fn a_slot_outside_the_pool_has_no_room() {
    let mut blocks = vec![ReplayBlock::EMPTY; 2];
    let mut first_free = NO_REPLAY_BLOCK;
    let mut first_of_slot = vec![NO_REPLAY_BLOCK; 1];
    let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(0);
    assert!(pool.store(5, 0, 0, 0..2).is_err());
    assert_eq!(pool.free_blocks(), 2);
    assert!(played(&pool, 5, 0).is_empty());
}
