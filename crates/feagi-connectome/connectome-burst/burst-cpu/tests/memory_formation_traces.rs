//! The old `memory-formation` traces: events, lifespans, long-term flags and match counts of memory neurons, every burst
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{MemoryGate, MemoryRemovalReason, MemoryStepOutcome};
use serde::Deserialize;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::NMMemoryFireHashingTrait;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use support::{pattern_of, settings, settings_of, AreaStorage, Model, Small};

/// The old traces run this many bursts
const BURSTS: u64 = 48;
/// Room enough that no trace reaches a limit: these traces have no cap
const SLOTS: usize = 16;

#[derive(Deserialize, Clone)]
struct Settings {
    initial_lifespan: u32,
    lifespan_growth_rate: f32,
    longterm_threshold: u32,
    presentations: Vec<(u64, u64)>,
    reward_promotions: Vec<(u64, u64)>,
    formation_driver_bursts: Vec<u64>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
struct Event {
    pattern: u64,
    kind: String,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
struct NeuronState {
    pattern: u64,
    lifespan: u32,
    long_term: bool,
    activations: u32,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
struct Row {
    burst: u64,
    presented: Vec<u64>,
    suppressing: bool,
    events: Vec<Event>,
    neurons: Vec<NeuronState>,
}

#[derive(Deserialize)]
struct Trace {
    name: String,
    settings: Settings,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

fn load() -> Golden {
    serde_json::from_str(include_str!("memory_traces/memory_formation.json")).expect("the trace file")
}

fn event(pattern: u64, kind: &str) -> Event {
    Event {
        pattern,
        kind: kind.to_string(),
    }
}

fn run<NM: NMMemoryFireHashingTrait>(s: &Settings) -> Vec<Row> {
    let mut patterns: Vec<u64> = s.presentations.iter().map(|&(_, pattern)| pattern).collect();
    patterns.sort_unstable();
    patterns.dedup();
    let ids: Vec<_> = patterns.iter().map(|&pattern| pattern_of(&[pattern as u32])).collect();
    // The old harness can present two patterns to one area in one burst, and the new step takes one. Such a trace runs with one area per
    // pattern. That is the same thing here: nothing is capped, so no neuron makes room for another, and the rules (long-term check,
    // match, create, age) look at each neuron on its own, so patterns don't affect each other. The shared clock is the same because every
    // area steps in every burst
    let has_two_in_one_burst = s
        .presentations
        .iter()
        .any(|&(burst, _)| s.presentations.iter().filter(|&&(other, _)| other == burst).count() > 1);
    let area_of = |pattern_number: usize| if has_two_in_one_burst { pattern_number } else { 0 };
    let area_count = if has_two_in_one_burst { patterns.len() } else { 1 };
    let mut areas: Vec<AreaStorage<NM>> = (0..area_count).map(|_| AreaStorage::of(SLOTS)).collect();
    let config = settings_of::<NM>(s.initial_lifespan, s.lifespan_growth_rate as u32, s.longterm_threshold, None, true);
    let mut birth_patterns: Vec<(usize, u32, u64)> = Vec::new();

    let mut rows = Vec::new();
    for burst in 0..BURSTS {
        // The old modulator engine commits a driver's fire at the end of its burst, so the block starts one burst later
        let suppressing = s.formation_driver_bursts.iter().any(|&driver| driver + 1 == burst);

        // State before: is each pattern's neuron there, and is it long-term
        let before: Vec<Option<bool>> = (0..patterns.len())
            .map(|number| {
                areas[area_of(number)]
                    .slot_of(ids[number])
                    .map(|slot| areas[area_of(number)].neurons[slot as usize].is_long_term())
            })
            .collect();

        // Reward promotions come after the long-term check and before the pattern in the old order. Calling `promote` before `step` gives
        // the same neuron (see `promote_before_step_matches_the_old_order`). If the lifespan already reaches the threshold, the old order
        // converts it by the threshold first, and the reward finds it long-term already, so no reward event then
        let mut reward_events = Vec::new();
        let mut rewarded: Vec<u64> = Vec::new();
        for &(at, pattern) in &s.reward_promotions {
            if at != burst {
                continue;
            }
            let number = patterns.iter().position(|&known| known == pattern).expect("a presented pattern");
            let area = area_of(number);
            if let Some(slot) = areas[area].slot_of(ids[number]) {
                let would_convert = areas[area].neurons[slot as usize].lifespan.deref().quant_to_usize() >= s.longterm_threshold as usize;
                if areas[area].area().promote(slot) && !would_convert {
                    reward_events.push(event(pattern, "promoted_reward"));
                    rewarded.push(pattern);
                }
            }
        }

        let presented: Vec<u64> = s
            .presentations
            .iter()
            .filter(|&&(at, _)| at == burst)
            .map(|&(_, pattern)| pattern)
            .collect();
        let mut presented_kinds: Vec<(u64, &str)> = Vec::new();
        let mut expired: Vec<u64> = Vec::new();
        let gate = MemoryGate {
            is_frozen: false,
            is_formation_blocked: suppressing,
        };
        #[allow(clippy::needless_range_loop)] // `area` also tells the patterns apart, not only the storage
        for area in 0..area_count {
            let seen = presented.iter().find(|&&pattern| {
                let number = patterns.iter().position(|&known| known == pattern).expect("known");
                area_of(number) == area
            });
            let pattern_id = seen.map(|&pattern| ids[patterns.iter().position(|&known| known == pattern).expect("known")]);
            let mut removed = Vec::new();
            let outcome = areas[area].area().step(pattern_id, &config, gate, |gone| removed.push(gone));
            match (outcome, seen) {
                (MemoryStepOutcome::Matched(_), Some(&pattern)) => presented_kinds.push((pattern, "reactivated")),
                (MemoryStepOutcome::Blocked, Some(&pattern)) => presented_kinds.push((pattern, "suppressed")),
                (MemoryStepOutcome::Created(slot), Some(&pattern)) => {
                    presented_kinds.push((pattern, "created"));
                    birth_patterns.push((area, areas[area].neurons[slot as usize].birth_number, pattern));
                }
                (MemoryStepOutcome::NoPattern, None) => {}
                other => panic!("unexpected outcome {other:?}"),
            }
            for gone in removed {
                assert_eq!(gone.reason, MemoryRemovalReason::Expired);
                let pattern = birth_patterns
                    .iter()
                    .find(|&&(a, birth, _)| a == area && birth == gone.birth_number)
                    .expect("a known neuron")
                    .2;
                expired.push(pattern);
            }
        }
        expired.sort_unstable();

        let mut events = Vec::new();
        for (number, was) in before.iter().enumerate() {
            let now = areas[area_of(number)]
                .slot_of(ids[number])
                .map(|slot| areas[area_of(number)].neurons[slot as usize].is_long_term());
            if *was == Some(false) && now == Some(true) && !rewarded.contains(&patterns[number]) {
                events.push(event(patterns[number], "promoted_long_term"));
            }
        }
        events.extend(reward_events);
        for &pattern in &presented {
            let kind = presented_kinds.iter().find(|&&(known, _)| known == pattern).expect("an outcome").1;
            events.push(event(pattern, kind));
        }
        events.extend(expired.iter().map(|&pattern| event(pattern, "expired")));

        let neurons = (0..patterns.len())
            .filter_map(|number| {
                let storage = &areas[area_of(number)];
                let neuron = storage.neurons[storage.slot_of(ids[number])? as usize];
                Some(NeuronState {
                    pattern: patterns[number],
                    lifespan: neuron.lifespan.deref().quant_to_usize() as u32,
                    long_term: neuron.is_long_term(),
                    activations: neuron.matches,
                })
            })
            .collect();
        rows.push(Row {
            burst,
            presented,
            suppressing,
            events,
            neurons,
        });
    }
    rows
}

fn differences(expected: &[Row], got: &[Row]) -> usize {
    assert_eq!(expected.len(), got.len());
    expected.iter().zip(got).filter(|(a, b)| a != b).count()
}

#[test]
fn all_formation_traces_match() {
    let golden = load();
    assert_eq!(golden.traces.len(), 6);
    let mut rows = 0;
    for trace in &golden.traces {
        let got = run::<Model>(&trace.settings);
        assert_eq!(differences(&trace.rows, &got), 0, "trace {}", trace.name);
        assert_eq!(
            differences(&trace.rows, &run::<Small>(&trace.settings)),
            0,
            "trace {}, second quantization",
            trace.name
        );
        rows += got.len();
    }
    println!("formation traces: {} traces, {rows} rows, 0 differences", golden.traces.len());
}

#[test]
fn a_different_growth_is_found_as_a_difference() {
    let golden = load();
    let trace = golden
        .traces
        .iter()
        .find(|trace| trace.name == "returns_every_2_bursts_stays_alive")
        .expect("trace");
    let mut changed = trace.settings.clone();
    changed.lifespan_growth_rate = 2.0;
    assert!(differences(&trace.rows, &run::<Model>(&changed)) > 0);
}

/// The old order is: long-term check, then reward promotion, then the pattern, then ageing. `promote` before `step` puts the promotion
/// before the check, which can only matter if the check would have converted the same neuron, and then both give a long-term neuron
/// with the same lifespan. Without the check, the neuron is long-term before it can age
#[test]
fn promote_before_step_matches_the_old_order() {
    let pattern = pattern_of(&[7]);
    // The threshold is reached at once: the check and the reward agree
    let at_threshold = settings(5, 1, 5, None, true);
    let mut base = AreaStorage::new(4);
    base.area().step(Some(pattern), &at_threshold, MemoryGate::default(), |_| {});
    let mut with_reward = base.clone();
    let mut without = base.clone();
    assert!(with_reward.area().promote(0));
    with_reward.area().step(None, &at_threshold, MemoryGate::default(), |_| {});
    without.area().step(None, &at_threshold, MemoryGate::default(), |_| {});
    assert_eq!(with_reward.neurons, without.neurons);
    assert_eq!(with_reward.counters, without.counters);
    assert_eq!(with_reward.short_term_listed_count(), 0);

    // Below the threshold: the promoted neuron doesn't age in the burst of its promotion
    let below = settings(5, 1, 100, None, true);
    let mut area = AreaStorage::new(4);
    area.area().step(Some(pattern), &below, MemoryGate::default(), |_| {});
    assert!(area.area().promote(0));
    area.area().step(None, &below, MemoryGate::default(), |_| {});
    assert!(area.neurons[0].is_long_term());
    assert_eq!(area.neurons[0].lifespan.deref(), 5);
}
