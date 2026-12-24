//! The old `memory-regression` traces (real NPU and plasticity service): memory state, commands, and memory and twin fires per burst
//!
//! Inputs are only which `up` neurons fired and whether the modulator driver `drv` fired. The comparison is the memory list and the
//! commands `register`, `inject .. reactivation=`, `to_ltm` and `removed`; for the first five traces also which memory neurons fired and
//! which twin neurons were replayed. The two `assoc` traces check the lifecycle only.
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{MemoryGate, MemoryNeuronDynamics, MemoryRemovalReason, MemoryStepOutcome};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::pattern::{PatternWindow, PatternWindowPosition};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use serde::Deserialize;
use std::collections::BTreeMap;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::NMMemoryFireHashingTrait;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use support::{burst_of, parse_old_memory_line, settings_of, AreaStorage, Fiq, Model, Removed, Small};

/// Slots of the area. The `cap_lru` trace limits the area by its setting, not by its slots
const SLOTS: usize = 64;
/// Blocks of the replay pool. More than these traces ever hold
const REPLAY_BLOCKS: usize = 512;
/// The harness of the old test makes a memory neuron fire in the burst after its pattern. The constant of the new core is 2, because
/// its step runs a burst later; this test calls the step in the burst of the pattern
const HARNESS_FIRE_DELAY: u8 = 1;

#[derive(Deserialize)]
struct Settings {
    initial_lifespan: u32,
    lifespan_growth_rate: f32,
    longterm_threshold: u32,
    ltm_eviction: String,
    memory_neuron_cap: u32,
    temporal_depth: u32,
}

#[derive(Deserialize)]
struct Burst {
    commands: Vec<String>,
    fired: BTreeMap<String, Vec<String>>,
    memory: Vec<String>,
}

#[derive(Deserialize)]
struct Trace {
    name: String,
    settings: Settings,
    bursts: Vec<Burst>,
}

#[derive(Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

fn load() -> Golden {
    serde_json::from_str(include_str!("memory_traces/memory_regression.json")).expect("the trace file")
}

/// A replay that is due: position `window_position` of the window of the neuron that fired
struct DueReplay {
    slot: u32,
    birth_number: u32,
    fire_clock: u32,
    window_position: u16,
    due_burst: usize,
}

fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort();
    list
}

/// The reward promotions of a trace: a `to_ltm` whose neuron had not reached the threshold in the burst before. The old trace has no
/// other way to show that a reward came, because the reward neuron isn't a source of the memory area
fn reward_promotions(trace: &Trace) -> Vec<(usize, u32)> {
    let mut found = Vec::new();
    for (burst, row) in trace.bursts.iter().enumerate() {
        for command in &row.commands {
            let Some(label) = command.strip_prefix("to_ltm m").and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let before = burst.checked_sub(1).map(|b| &trace.bursts[b].memory[..]).unwrap_or_default();
            let line = before.iter().map(|text| parse_old_memory_line(text)).find(|line| line.label == label);
            if line.is_some_and(|line| !line.long_term && line.lifespan < trace.settings.longterm_threshold) {
                found.push((burst, label));
            }
        }
    }
    found
}

/// Runs a trace through the new parts and lists every difference. `compare_fires` also compares memory and twin fires
fn run<NM: NMMemoryFireHashingTrait>(trace: &Trace, initial_lifespan: u32, compare_fires: bool) -> Vec<String> {
    let s = &trace.settings;
    let depth = s.temporal_depth as usize;
    let config = settings_of::<NM>(
        initial_lifespan,
        s.lifespan_growth_rate as u32,
        s.longterm_threshold,
        (s.memory_neuron_cap > 0).then_some(s.memory_neuron_cap),
        s.ltm_eviction == "Lru",
    );
    let promotions = reward_promotions(trace);
    let mut storage = AreaStorage::<NM>::of(SLOTS);
    let mut ring = vec![0u64; depth];
    let mut position = PatternWindowPosition::default();
    let mut blocks = vec![ReplayBlock::<Fiq>::EMPTY; REPLAY_BLOCKS];
    let mut first_free = NO_REPLAY_BLOCK;
    let mut first_of_slot = vec![NO_REPLAY_BLOCK; SLOTS];
    ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot).link_new_blocks(0);
    // What the source fired in the last `depth` bursts, oldest first: the window's neurons, which the twin replays
    let mut history: Vec<Vec<u32>> = vec![Vec::new(); depth];
    let mut pending: Vec<DueReplay> = Vec::new();
    let mut differences = Vec::new();

    for (burst, row) in trace.bursts.iter().enumerate() {
        let up: Vec<u32> = row
            .fired
            .get("up")
            .map(|names| {
                names
                    .iter()
                    .map(|name| name.strip_prefix("up").and_then(|n| n.parse().ok()).expect("an up neuron"))
                    .collect()
            })
            .unwrap_or_default();
        let driver_fired = row.fired.contains_key("drv");
        history.remove(0);
        history.push(up.clone());

        // Replay comes first in a burst, so a neuron that is removed in this burst still replays what it fired before
        let mut twin: Vec<u32> = Vec::new();
        {
            let pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
            for due in pending.iter().filter(|due| due.due_burst == burst) {
                let neuron = &storage.neurons[due.slot as usize];
                if neuron.is_in_use() && neuron.birth_number == due.birth_number && neuron.was_created_before(due.fire_clock) {
                    pool.play(due.slot, due.window_position, |_source, token| twin.push(token));
                }
            }
        }
        pending.retain(|due| due.due_burst > burst);

        // State before, for `to_ltm`. Promotions by reward come before the step, so they show as a change too
        let before: Vec<(u32, u32, bool)> = (0..SLOTS as u32)
            .filter(|&slot| storage.neurons[slot as usize].is_in_use())
            .map(|slot| {
                (
                    slot,
                    storage.neurons[slot as usize].birth_number,
                    storage.neurons[slot as usize].is_long_term(),
                )
            })
            .collect();
        for &(at, label) in &promotions {
            if at == burst {
                let slot = storage.slot_of_birth(label - 1).expect("the neuron to promote exists");
                assert!(storage.area().promote(slot));
            }
        }

        let gate = match trace.name.as_str() {
            "formation_blocked" => MemoryGate {
                is_frozen: false,
                is_formation_blocked: driver_fired,
            },
            "learning_freeze" => MemoryGate {
                is_frozen: driver_fired,
                is_formation_blocked: false,
            },
            _ => MemoryGate::default(),
        };
        let pattern = PatternWindow::new(&mut ring, &mut position).push(burst_of(&up));
        let mut removed: Vec<Removed> = Vec::new();
        let outcome = storage.area().step(pattern, &config, gate, |gone| removed.push(gone));

        let mut commands = Vec::new();
        let mut pool = ReplayPool::new(&mut blocks, &mut first_free, &mut first_of_slot);
        // Free the replays of removed neurons first: a neuron made in the same step may take the slot
        for gone in &removed {
            pool.forget(gone.slot);
            let reason = match gone.reason {
                MemoryRemovalReason::Expired => "Expired",
                MemoryRemovalReason::MadeRoom => "Evicted",
                MemoryRemovalReason::Requested => "Requested",
            };
            commands.push(format!("removed m{} {reason}", gone.birth_number + 1));
        }
        let frames = history.iter().filter(|fired| !fired.is_empty()).count();
        match outcome {
            MemoryStepOutcome::Created(slot) => {
                for (place, fired) in history.iter().enumerate() {
                    pool.store(slot, place as u16, 0, fired.iter().copied()).expect("the pool has room");
                }
                let label = storage.neurons[slot as usize].birth_number + 1;
                commands.push(format!("inject m{label} reactivation=false replay_frames={frames}"));
                commands.push(format!("register m{label}"));
                storage.neurons[slot as usize].schedule_fire(HARNESS_FIRE_DELAY);
            }
            MemoryStepOutcome::Matched(slot) => {
                let label = storage.neurons[slot as usize].birth_number + 1;
                commands.push(format!("inject m{label} reactivation=true replay_frames={frames}"));
                commands.push(format!("register m{label}"));
                storage.neurons[slot as usize].schedule_fire(HARNESS_FIRE_DELAY);
            }
            MemoryStepOutcome::NoPattern | MemoryStepOutcome::Blocked | MemoryStepOutcome::NoRoom => {}
        }
        for &(slot, birth, was_long_term) in &before {
            let neuron = &storage.neurons[slot as usize];
            if neuron.is_in_use() && neuron.birth_number == birth && neuron.is_long_term() && !was_long_term {
                commands.push(format!("to_ltm m{}", birth + 1));
            }
        }

        // Neurons fire; each one's window plays from the next burst on, one position per burst
        let mut memory_fired = Vec::new();
        let fire_clock = storage.counters.clock;
        for slot in 0..SLOTS as u32 {
            if storage.neurons[slot as usize].is_in_use() && storage.neurons[slot as usize].take_due_fire() {
                let birth_number = storage.neurons[slot as usize].birth_number;
                memory_fired.push(format!("m{}", birth_number + 1));
                for window_position in 0..depth {
                    pending.push(DueReplay {
                        slot,
                        birth_number,
                        fire_clock,
                        window_position: window_position as u16,
                        due_burst: burst + 1 + window_position,
                    });
                }
            }
        }

        let memory: Vec<String> = storage
            .neurons
            .iter()
            .filter(|neuron| neuron.is_in_use())
            .map(|neuron| {
                format!(
                    "m{} long_term={} lifespan={} activations={}",
                    neuron.birth_number + 1,
                    neuron.is_long_term(),
                    neuron.lifespan.deref().quant_to_usize() as u32,
                    neuron.matches
                )
            })
            .collect();
        if sorted(memory) != sorted(row.memory.clone()) {
            differences.push(format!("burst {burst}: memory list"));
        }
        if sorted(commands) != sorted(row.commands.clone()) {
            differences.push(format!("burst {burst}: commands"));
        }
        if compare_fires {
            let expected_memory = sorted(row.fired.get("mem").cloned().unwrap_or_default());
            if sorted(memory_fired) != expected_memory {
                differences.push(format!("burst {burst}: memory fires"));
            }
            twin.sort_unstable();
            twin.dedup();
            let twin_names: Vec<String> = twin.iter().map(|token| format!("twin{token}")).collect();
            if sorted(twin_names) != sorted(row.fired.get("twin").cloned().unwrap_or_default()) {
                differences.push(format!("burst {burst}: twin fires"));
            }
        }
    }
    differences
}

fn trace<'a>(golden: &'a Golden, name: &str) -> &'a Trace {
    golden.traces.iter().find(|trace| trace.name == name).expect("trace")
}

#[test]
fn traces_with_fires_match() {
    let golden = load();
    let mut bursts = 0;
    for name in ["window_depth1", "window_depth3", "cap_lru", "formation_blocked", "learning_freeze"] {
        let one = trace(&golden, name);
        let found = run::<Model>(one, one.settings.initial_lifespan, true);
        assert!(found.is_empty(), "trace {name}: {found:?}");
        let found = run::<Small>(one, one.settings.initial_lifespan, true);
        assert!(found.is_empty(), "trace {name}, second quantization: {found:?}");
        assert!(reward_promotions(one).is_empty(), "no reward in {name}");
        bursts += one.bursts.len();
    }
    println!("regression traces with fires: 5 traces, {bursts} bursts, 0 differences");
}

#[test]
fn associative_traces_match_in_lifecycle() {
    let golden = load();
    let stdp = trace(&golden, "assoc_stdp");
    let rstdp = trace(&golden, "assoc_rstdp");
    for one in [stdp, rstdp] {
        let found = run::<Model>(one, one.settings.initial_lifespan, false);
        assert!(found.is_empty(), "trace {}: {found:?}", one.name);
        let found = run::<Small>(one, one.settings.initial_lifespan, false);
        assert!(found.is_empty(), "trace {}, second quantization: {found:?}", one.name);
    }
    // The threshold promotes in assoc_stdp (80 at 80). Only the reward trace has promotions that the lifespan doesn't explain
    assert_eq!(reward_promotions(stdp).len(), 0);
    assert_eq!(reward_promotions(rstdp).len(), 2);
    println!(
        "regression assoc traces: {} + {} bursts, 0 differences, {} reward promotions passed in",
        stdp.bursts.len(),
        rstdp.bursts.len(),
        reward_promotions(rstdp).len()
    );
}

#[test]
fn a_different_initial_lifespan_is_found_as_a_difference() {
    let golden = load();
    let one = trace(&golden, "window_depth1");
    assert!(!run::<Model>(one, one.settings.initial_lifespan + 1, true).is_empty());
}
