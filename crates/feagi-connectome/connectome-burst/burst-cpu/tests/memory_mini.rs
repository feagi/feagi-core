//! A small memory area whose neurons are indexed by 16 bits: patterns are made, found again, given up for room and replayed
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{MemoryArea, MemoryGate, MemoryStepOutcome};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::pattern_index::PatternIndex;
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryCounters, MemoryNeuron, MemorySettings};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use connectome_basis::quantization_levels::FeagiIndexQuantizationMini as Mini;
use core::num::NonZeroU32;

const SLOTS: usize = 2;

#[test]
fn an_area_with_16_bit_indexes_learns_recalls_makes_room_and_replays() {
    let settings = MemorySettings {
        initial_lifespan: NonZeroU32::new(10).unwrap(),
        lifespan_growth: 1,
        longterm_threshold: NonZeroU32::new(1_000).unwrap(),
        most_neurons: None,
        makes_room: true,
    };
    let mut neurons = [MemoryNeuron::default(); SLOTS];
    let mut table = [PatternIndex::<Mini>::EMPTY; PatternIndex::<Mini>::table_length(SLOTS)];
    let mut short_term = [0u16; SLOTS];
    let mut counters = MemoryCounters::default();
    let index = PatternIndex::<Mini>::new(&mut table).unwrap();
    let mut area = MemoryArea::new(&mut neurons[..], index, &mut short_term, &mut counters).unwrap();
    let mut see = |number: u64| area.step(Some(PatternId::new(number)), &settings, MemoryGate::default(), |_| {});

    assert_eq!(see(1), MemoryStepOutcome::Created(0u16));
    assert_eq!(see(2), MemoryStepOutcome::Created(1));
    assert_eq!(see(1), MemoryStepOutcome::Matched(0));
    // Full: the neuron with the least lifespan goes
    assert_eq!(see(3), MemoryStepOutcome::Created(1));
    assert_eq!(counters.evicted, 1);

    let mut blocks = [ReplayBlock::<Mini>::EMPTY; 2];
    let mut first_free = NO_REPLAY_BLOCK;
    let mut first_of_slot = [NO_REPLAY_BLOCK; SLOTS];
    let mut pool = ReplayPool::<Mini>::new(&mut blocks, &mut first_free, &mut first_of_slot);
    pool.link_new_blocks(0);
    pool.store(1, 0, 0, [7u16, 40_000].into_iter()).unwrap();
    let mut played = Vec::new();
    pool.play(1, 0, |_, neuron| played.push(neuron));
    assert_eq!(played, [7, 40_000]);
}
