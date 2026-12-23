//! The pattern index and the replay pool, one rule at a time
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::pattern_index::PatternIndex;
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use support::{pattern_of, Fiq, TestRng};

#[test]
fn index_finds_and_removes_with_collisions() {
    assert_eq!(PatternIndex::<Fiq>::table_length(0), 1);
    assert_eq!(PatternIndex::<Fiq>::table_length(5), 16);
    assert_eq!(PatternIndex::<Fiq>::table_length(8), 16);
    assert_eq!(PatternIndex::<Fiq>::table_length(9), 32);
    assert!(PatternIndex::<Fiq>::new(&mut [0u32; 3]).is_none());

    const SLOTS: usize = 16;
    // Twice the slots is the least, so runs are long and collisions certain
    let mut table = vec![PatternIndex::<Fiq>::EMPTY; PatternIndex::<Fiq>::table_length(SLOTS)];
    let patterns: Vec<PatternId> = (0..SLOTS as u32).map(|number| pattern_of(&[number])).collect();
    let mut index = PatternIndex::<Fiq>::new(&mut table).expect("a power of two");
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

fn played(pool: &ReplayPool<'_, Fiq>, slot: u32, burst: u16) -> Vec<(u8, u32)> {
    let mut list = Vec::new();
    pool.play(slot, burst, |source, neuron| list.push((source, neuron)));
    // The order is not specified, so the tests compare sets
    list.sort_unstable();
    list
}

#[test]
fn replay_pool_stores_plays_and_frees() {
    assert_eq!(ReplayPool::<Fiq>::blocks_for(0), 0);
    assert_eq!(ReplayPool::<Fiq>::blocks_for(1), 1);
    assert_eq!(ReplayPool::<Fiq>::blocks_for(6), 1);
    assert_eq!(ReplayPool::<Fiq>::blocks_for(7), 2);

    let mut blocks = vec![ReplayBlock::<Fiq>::EMPTY; 4];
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
    blocks.resize(8, ReplayBlock::<Fiq>::EMPTY);
    let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(4);
    assert_eq!(pool.free_blocks(), 8);
    pool.store(2, 3, 0, 0..48).expect("8 blocks of 6");
    assert_eq!(pool.free_blocks(), 0);
    assert_eq!(played(&pool, 2, 3).len(), 48);
}

#[test]
fn a_slot_outside_the_pool_has_no_room() {
    let mut blocks = vec![ReplayBlock::<Fiq>::EMPTY; 2];
    let mut first_free = NO_REPLAY_BLOCK;
    let mut first_of_slot = vec![NO_REPLAY_BLOCK; 1];
    let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(0);
    assert!(pool.store(5, 0, 0, 0..2).is_err());
    assert_eq!(pool.free_blocks(), 2);
    assert!(played(&pool, 5, 0).is_empty());
}
