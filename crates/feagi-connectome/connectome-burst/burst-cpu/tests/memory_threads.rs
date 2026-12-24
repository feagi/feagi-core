//! 16 areas with 2 sources of 10,000 neurons each, 500 bursts: the state must not depend on the number of threads
//!
//! Fingerprints are summed in parallel chunks and merged in whatever order rayon likes, then the areas step in parallel. The final state
//! of all slots, counters, indexes, rings and replay pools, written with Serde, must be equal byte by byte for 1, 2 and 8 threads.
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{MemoryGate, MemoryStepOutcome};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::MemoryCounters;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::SourceKey;
use rayon::prelude::*;
use serde::Serialize;
use support::{settings, AreaStorage, Fiq, MemoryNeuron, MemorySettings};

const AREAS: usize = 16;
const SOURCES: usize = 2;
const NEURONS: usize = 10_000;
const BURSTS: usize = 500;
/// Neurons summed by one parallel task
const CHUNK: usize = 1_000;
const SLOTS: usize = 32;
/// Bursts in a window
const DEPTH: usize = 2;
/// Scenes that come back, as the same neurons firing. One more number stands for a quiet burst
const SCENES: usize = 6;
/// Of 1,000 neurons, so many fire in a scene
const FIRE_PER_THOUSAND: u64 = 30;
const REPLAY_BLOCKS: usize = 8_192;

/// SplitMix64 as a plain function, to decide which neurons fire
fn hash(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The scene of an area in a burst. `SCENES` means quiet
fn scene_of(area: usize, burst: usize) -> usize {
    (hash(((area as u64) << 32) | burst as u64) % (SCENES as u64 + 1)) as usize
}

fn fires(area: usize, source: usize, scene: usize, neuron: usize) -> bool {
    let key = (((area * SOURCES + source) as u64) << 40) | ((scene as u64) << 32) | neuron as u64;
    hash(key) % 1_000 < FIRE_PER_THOUSAND
}

/// What an area sees in a burst, summed in parallel chunks
fn burst_fingerprint(area: usize, burst: usize) -> BurstFingerprint {
    let mut print = BurstFingerprint::default();
    let scene = scene_of(area, burst);
    if scene == SCENES {
        return print;
    }
    for source in 0..SOURCES {
        let fingerprint = (0..NEURONS / CHUNK)
            .into_par_iter()
            .map(|chunk| {
                let mut part = FiringFingerprint::default();
                for neuron in chunk * CHUNK..(chunk + 1) * CHUNK {
                    if fires(area, source, scene, neuron) {
                        part.add(neuron as u64);
                    }
                }
                part
            })
            .reduce(FiringFingerprint::default, FiringFingerprint::merge);
        print.add_source(SourceKey::new(source as u64 + 1), fingerprint);
    }
    print
}

/// The neurons a source fired in a burst, in order. Only asked for when a neuron is created, to store its replay
fn fired_list(area: usize, source: usize, burst: usize) -> Vec<u32> {
    let scene = scene_of(area, burst);
    if scene == SCENES {
        return Vec::new();
    }
    (0..NEURONS)
        .filter(|&neuron| fires(area, source, scene, neuron))
        .map(|neuron| neuron as u32)
        .collect()
}

struct Area {
    storage: AreaStorage,
    ring: Vec<u64>,
    position: PatternWindowPosition,
    blocks: Vec<ReplayBlock<Fiq>>,
    first_free: u32,
    first_of_slot: Vec<u32>,
}

impl Area {
    fn new() -> Self {
        let mut area = Self {
            storage: AreaStorage::new(SLOTS),
            ring: vec![0; DEPTH],
            position: PatternWindowPosition::default(),
            blocks: vec![ReplayBlock::<Fiq>::EMPTY; REPLAY_BLOCKS],
            first_free: NO_REPLAY_BLOCK,
            first_of_slot: vec![NO_REPLAY_BLOCK; SLOTS],
        };
        ReplayPool::new(&mut area.blocks, &mut area.first_free, &mut area.first_of_slot).link_new_blocks(0);
        area
    }

    fn step(&mut self, index: usize, burst: usize, print: BurstFingerprint, config: &MemorySettings) {
        let pattern = PatternWindow::new(&mut self.ring, &mut self.position).push(print);
        let mut removed = Vec::new();
        let outcome = self
            .storage
            .area()
            .step(pattern, config, MemoryGate::default(), |gone| removed.push(gone));
        let mut pool = ReplayPool::new(&mut self.blocks, &mut self.first_free, &mut self.first_of_slot);
        for gone in &removed {
            pool.forget(gone.slot);
        }
        if let MemoryStepOutcome::Created(slot) = outcome {
            for position in 0..DEPTH {
                let Some(window_burst) = (burst + 1 + position).checked_sub(DEPTH) else {
                    continue;
                };
                for source in 0..SOURCES {
                    let neurons = fired_list(index, source, window_burst);
                    if pool.store(slot, position as u16, source as u8, neurons.into_iter()).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

#[derive(Serialize)]
struct AreaView<'a> {
    neurons: &'a [MemoryNeuron],
    table: &'a [u32],
    short_term: &'a [u32],
    counters: &'a MemoryCounters,
    ring: &'a [u64],
    blocks: &'a [ReplayBlock<Fiq>],
    first_free: u32,
    first_of_slot: &'a [u32],
}

/// Runs everything and gives the state as bytes, with the number of matches and of neurons in all areas (so the test can tell the
/// run did something)
fn simulate() -> (Vec<u8>, u64, u64) {
    let config = settings(6, 2, 14, Some(24), true);
    let mut areas: Vec<Area> = (0..AREAS).map(|_| Area::new()).collect();
    for burst in 0..BURSTS {
        // Every area's fingerprint is finished before any area steps
        let prints: Vec<BurstFingerprint> = (0..AREAS).into_par_iter().map(|area| burst_fingerprint(area, burst)).collect();
        areas
            .par_iter_mut()
            .enumerate()
            .for_each(|(index, area)| area.step(index, burst, prints[index], &config));
    }
    let views: Vec<AreaView<'_>> = areas
        .iter()
        .map(|area| AreaView {
            neurons: &area.storage.neurons,
            table: &area.storage.table,
            short_term: &area.storage.short_term,
            counters: &area.storage.counters,
            ring: &area.ring,
            blocks: &area.blocks,
            first_free: area.first_free,
            first_of_slot: &area.first_of_slot,
        })
        .collect();
    let matched = areas.iter().map(|area| u64::from(area.storage.counters.matched)).sum();
    let in_use = areas.iter().map(|area| u64::from(area.storage.counters.in_use)).sum();
    (serde_json::to_vec(&views).expect("serializable"), matched, in_use)
}

#[test]
fn state_is_the_same_for_1_2_and_8_threads() {
    let mut runs = Vec::new();
    for threads in [1, 2, 8] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("a thread pool");
        runs.push(pool.install(simulate));
    }
    assert!(runs[0].1 > 0, "the areas matched patterns");
    assert!(runs[0].2 > 0, "the areas hold neurons");
    assert_eq!(runs[0].0, runs[1].0, "1 and 2 threads");
    assert_eq!(runs[0].0, runs[2].0, "1 and 8 threads");
    println!(
        "threads: {AREAS} areas, {BURSTS} bursts, {} bytes of state equal for 1, 2, 8 threads; {} matches, {} neurons",
        runs[0].0.len(),
        runs[0].1,
        runs[0].2
    );
}
