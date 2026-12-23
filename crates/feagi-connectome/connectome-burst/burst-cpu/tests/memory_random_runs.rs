//! 10,000 random bursts per setting against a naive model written from the rules, with `Vec` and linear search
//!
//! Every burst compares the outcome, the neurons that went, every slot and the counters. Every 100 bursts a rebuild of a copy must give
//! the same index, list and counts.
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::memory_fire_hashing::lifecycle::{MemoryGate, MemoryRemovalReason, MemoryStepOutcome};
use burst_cpu::neuron_model_dynamics::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryNeuron, MemorySettings};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use support::{pattern_of, settings, AreaStorage, Fiq, Removed, TestRng};

const BURSTS: usize = 10_000;
/// How often a rebuild is compared
const REBUILD_EVERY: usize = 100;
/// A burst has no pattern this often (out of 100)
const NO_PATTERN_PERCENT: u64 = 25;
/// A pattern comes from the first few this often (out of 100), so some neurons grow
const HOT_PERCENT: u64 = 35;
/// How many patterns are hot
const HOT_PATTERNS: u64 = 3;
/// A random promotion happens this often (out of 100), and a random removal half as often
const PROMOTE_PERCENT: u64 = 2;
const REMOVE_PERCENT: u64 = 1;
/// The frozen and blocked phases inside each period of bursts
const PHASE_PERIOD: usize = 2_000;
const FROZEN_PHASE: std::ops::Range<usize> = 1_000..1_300;
const BLOCKED_PHASE: std::ops::Range<usize> = 1_500..1_800;

#[derive(Clone, Copy, PartialEq, Debug)]
struct NaiveNeuron {
    pattern: usize,
    birth: u32,
    lifespan: u32,
    last_match: u32,
    matches: u32,
    created: u32,
    growth: u32,
    initial: u32,
    long_term: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Outcome {
    NoPattern,
    Matched(u32),
    Created(u32),
    Blocked,
    NoRoom,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Gone {
    slot: u32,
    birth: u32,
    was_long_term: bool,
    reason: &'static str,
}

fn reason_name(reason: MemoryRemovalReason) -> &'static str {
    match reason {
        MemoryRemovalReason::Expired => "expired",
        MemoryRemovalReason::MadeRoom => "made room",
        MemoryRemovalReason::Requested => "requested",
    }
}

/// The rules, in the simplest way that could be right
struct Naive {
    slots: Vec<Option<NaiveNeuron>>,
    clock: u32,
    next_birth: u32,
    matched: u64,
    evicted: u64,
    no_room: u64,
    blocked: u64,
}

impl Naive {
    fn new(slots: usize) -> Self {
        Self {
            slots: vec![None; slots],
            clock: 0,
            next_birth: 0,
            matched: 0,
            evicted: 0,
            no_room: 0,
            blocked: 0,
        }
    }

    fn count(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    fn remove(&mut self, slot: usize, reason: &'static str, gone: &mut Vec<Gone>) {
        let neuron = self.slots[slot].take().expect("a neuron");
        gone.push(Gone {
            slot: slot as u32,
            birth: neuron.birth,
            was_long_term: neuron.long_term,
            reason,
        });
    }

    fn promote(&mut self, slot: usize) -> bool {
        match self.slots.get_mut(slot) {
            Some(Some(neuron)) if !neuron.long_term => {
                neuron.long_term = true;
                true
            }
            _ => false,
        }
    }

    fn step(&mut self, pattern: Option<usize>, config: &MemorySettings, gate: MemoryGate, gone: &mut Vec<Gone>) -> Outcome {
        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;
        if !gate.is_frozen {
            for neuron in self.slots.iter_mut().flatten() {
                if !neuron.long_term && neuron.lifespan >= config.longterm_threshold.get() {
                    neuron.long_term = true;
                }
            }
        }
        let outcome = match pattern {
            None => Outcome::NoPattern,
            Some(pattern) => match self.slots.iter().position(|slot| slot.is_some_and(|neuron| neuron.pattern == pattern)) {
                Some(slot) => {
                    self.matched += 1;
                    if !gate.is_frozen {
                        let neuron = self.slots[slot].as_mut().expect("a neuron");
                        neuron.last_match = now;
                        neuron.matches += 1;
                        if !neuron.long_term {
                            neuron.lifespan = neuron.lifespan.saturating_add(neuron.growth);
                        }
                    }
                    Outcome::Matched(slot as u32)
                }
                None if gate.is_frozen || gate.is_formation_blocked => {
                    self.blocked += 1;
                    Outcome::Blocked
                }
                None => self.create(pattern, config, gone),
            },
        };
        if !gate.is_frozen {
            let mut expired: Vec<(u32, usize)> = Vec::new();
            for (slot, entry) in self.slots.iter_mut().enumerate() {
                if let Some(neuron) = entry {
                    if !neuron.long_term && neuron.last_match != now {
                        neuron.lifespan = neuron.lifespan.saturating_sub(1);
                        if neuron.lifespan == 0 {
                            expired.push((neuron.birth, slot));
                        }
                    }
                }
            }
            expired.sort_unstable();
            for (_, slot) in expired {
                self.remove(slot, "expired", gone);
            }
        }
        outcome
    }

    fn create(&mut self, pattern: usize, config: &MemorySettings, gone: &mut Vec<Gone>) -> Outcome {
        let now = self.clock;
        let limit = config
            .most_neurons
            .map_or(self.slots.len(), |most| (most.get() as usize).min(self.slots.len()));
        if self.count() >= limit {
            if !config.makes_room {
                self.no_room += 1;
                return Outcome::NoRoom;
            }
            let short = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, entry)| {
                    entry
                        .filter(|n| !n.long_term && n.last_match != now)
                        .map(|n| ((n.lifespan, n.birth), slot))
                })
                .min();
            let victim = short.map(|(_, slot)| slot).or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, entry)| {
                        entry
                            .filter(|n| n.long_term && n.last_match != now)
                            .map(|n| (now.wrapping_sub(n.last_match), n.birth, slot))
                    })
                    // The oldest match first, and the lowest birth number among equals
                    .min_by_key(|&(age, birth, _)| (std::cmp::Reverse(age), birth))
                    .map(|(_, _, slot)| slot)
            });
            match victim {
                Some(slot) => {
                    self.remove(slot, "made room", gone);
                    self.evicted += 1;
                }
                None => {
                    self.no_room += 1;
                    return Outcome::NoRoom;
                }
            }
        }
        let Some(slot) = self.slots.iter().position(Option::is_none) else {
            self.no_room += 1;
            return Outcome::NoRoom;
        };
        self.slots[slot] = Some(NaiveNeuron {
            pattern,
            birth: self.next_birth,
            lifespan: config.initial_lifespan.get(),
            last_match: now,
            matches: 1,
            created: now,
            growth: config.lifespan_growth,
            initial: config.initial_lifespan.get(),
            long_term: false,
        });
        self.next_birth = self.next_birth.wrapping_add(1);
        Outcome::Created(slot as u32)
    }
}

struct Config {
    name: &'static str,
    slots: usize,
    initial: u32,
    growth: u32,
    threshold: u32,
    most: Option<u32>,
    makes_room: bool,
    universe: usize,
    /// From this burst on, `most_neurons` is this (the limit is lowered while the area holds more)
    lowered_most: Option<(usize, u32)>,
}

fn configs() -> Vec<Config> {
    let base = Config {
        name: "",
        slots: 16,
        initial: 5,
        growth: 2,
        threshold: 12,
        most: None,
        makes_room: true,
        universe: 40,
        lowered_most: None,
    };
    vec![
        Config { name: "plain", ..base },
        Config {
            name: "small cap",
            most: Some(4),
            initial: 3,
            growth: 1,
            threshold: 8,
            ..base
        },
        Config {
            name: "no room made",
            slots: 8,
            initial: 6,
            threshold: 10,
            makes_room: false,
            universe: 20,
            ..base
        },
        Config {
            name: "no growth",
            slots: 12,
            initial: 4,
            growth: 0,
            threshold: 6,
            ..base
        },
        Config {
            name: "long-term at once",
            slots: 10,
            initial: 7,
            growth: 1,
            threshold: 7,
            universe: 30,
            ..base
        },
        Config {
            name: "threshold never reached",
            slots: 20,
            growth: 3,
            threshold: 1_000,
            universe: 60,
            ..base
        },
        Config {
            name: "one neuron at most",
            slots: 6,
            initial: 2,
            growth: 1,
            threshold: 5,
            most: Some(1),
            universe: 12,
            ..base
        },
        Config {
            name: "long-term full area",
            slots: 6,
            initial: 3,
            growth: 6,
            threshold: 4,
            universe: 25,
            ..base
        },
        Config {
            name: "lowered limit",
            slots: 64,
            initial: 20,
            growth: 3,
            threshold: 100,
            most: Some(50),
            universe: 200,
            lowered_most: Some((5_000, 10)),
            ..base
        },
    ]
}

fn compare_state(burst: usize, storage: &AreaStorage, model: &Naive, ids: &[PatternId], differences: &mut Vec<String>) {
    for (slot, expected) in model.slots.iter().enumerate() {
        let neuron: &MemoryNeuron = &storage.neurons[slot];
        let same = match expected {
            None => !neuron.is_in_use(),
            Some(n) => {
                neuron.is_in_use()
                    && neuron.pattern == ids[n.pattern]
                    && neuron.birth_number == n.birth
                    && neuron.lifespan == n.lifespan
                    && neuron.last_match == n.last_match
                    && neuron.matches == n.matches
                    && neuron.created == n.created
                    && neuron.lifespan_growth == n.growth
                    && neuron.initial_lifespan == n.initial
                    && neuron.is_long_term() == n.long_term
            }
        };
        if !same {
            differences.push(format!("burst {burst}: slot {slot}"));
        }
    }
    let counters = &storage.counters;
    let short_term = model.slots.iter().flatten().filter(|n| !n.long_term).count() as u32;
    let long_term = model.slots.iter().flatten().filter(|n| n.long_term).count() as u32;
    let same = counters.in_use == model.count() as u32
        && counters.long_term == long_term
        && counters.short_term_listed == short_term
        && counters.clock == model.clock
        && counters.next_birth_number == model.next_birth
        && counters.matched == model.matched
        && counters.evicted == model.evicted
        && counters.no_room == model.no_room
        && counters.blocked == model.blocked;
    if !same {
        differences.push(format!("burst {burst}: counters"));
    }
}

/// The index, the list and the counts of a copy that was rebuilt must equal those of the original, and the hints must hold
fn compare_rebuild(burst: usize, storage: &AreaStorage, differences: &mut Vec<String>) {
    let mut rebuilt = storage.clone();
    rebuilt.area().rebuild();
    let counters = (&storage.counters, &rebuilt.counters);
    if counters.0.in_use != counters.1.in_use
        || counters.0.long_term != counters.1.long_term
        || counters.0.short_term_listed != counters.1.short_term_listed
    {
        differences.push(format!("burst {burst}: rebuilt counts"));
    }
    let list = |one: &AreaStorage| {
        let mut list = one.short_term[..one.counters.short_term_listed as usize].to_vec();
        list.sort_unstable();
        list
    };
    if list(storage) != list(&rebuilt) {
        differences.push(format!("burst {burst}: rebuilt list"));
    }
    for one in [storage, &rebuilt] {
        let mut table = one.table.clone();
        let index = PatternIndex::<Fiq>::new(&mut table).expect("a power of two");
        let filled = one.table.iter().filter(|&&entry| entry != PatternIndex::<Fiq>::EMPTY).count();
        if filled != one.counters.in_use as usize {
            differences.push(format!("burst {burst}: index entries"));
        }
        for (slot, neuron) in one.neurons.iter().enumerate() {
            if neuron.is_in_use() && index.find(neuron.pattern, |other| one.neurons[other as usize].pattern) != Some(slot as u32) {
                differences.push(format!("burst {burst}: index lookup of slot {slot}"));
            }
        }
    }
    // The hints of the original: nothing free below the lowest free slot, nothing in use from the high-water mark on
    let low = storage.counters.lowest_free_slot as usize;
    let high = storage.counters.slots_high_water as usize;
    if storage.neurons[..low].iter().any(|n| !n.is_in_use()) || storage.neurons[high..].iter().any(|n| n.is_in_use()) {
        differences.push(format!("burst {burst}: slot hints"));
    }
}

/// How often the runs reached the cases that matter, so that "no differences" can't mean "never happened"
#[derive(Default, Debug)]
struct Reached {
    matched: usize,
    created: usize,
    blocked: usize,
    no_room: usize,
    expired: usize,
    /// Removed to make room
    short_term_made_room: usize,
    long_term_made_room: usize,
    requested: usize,
    /// Bursts in which more than one neuron went
    several_gone: usize,
    /// Bursts in which the area held more than its limit
    above_limit: usize,
}

impl Reached {
    fn note(&mut self, outcome: Outcome, gone: &[Gone], is_above_limit: bool) {
        match outcome {
            Outcome::NoPattern => {}
            Outcome::Matched(_) => self.matched += 1,
            Outcome::Created(_) => self.created += 1,
            Outcome::Blocked => self.blocked += 1,
            Outcome::NoRoom => self.no_room += 1,
        }
        for one in gone {
            match (one.reason, one.was_long_term) {
                ("expired", _) => self.expired += 1,
                ("made room", false) => self.short_term_made_room += 1,
                ("made room", true) => self.long_term_made_room += 1,
                _ => self.requested += 1,
            }
        }
        self.several_gone += usize::from(gone.len() > 1);
        self.above_limit += usize::from(is_above_limit);
    }
}

/// Runs one setting and returns the differences. `model_growth_shift` is added to the model's growth: 0 for the real comparison
fn run(config: &Config, seed: u64, model_growth_shift: u32, reached: &mut Reached) -> Vec<String> {
    let ids: Vec<PatternId> = (0..config.universe).map(|number| pattern_of(&[number as u32])).collect();
    let mut rng = TestRng(seed);
    let mut storage = AreaStorage::new(config.slots);
    let mut model = Naive::new(config.slots);
    let mut differences = Vec::new();
    let mut real_settings = settings(config.initial, config.growth, config.threshold, config.most, config.makes_room);
    let mut model_settings = settings(
        config.initial,
        config.growth + model_growth_shift,
        config.threshold,
        config.most,
        config.makes_room,
    );

    for burst in 0..BURSTS {
        if let Some((from, most)) = config.lowered_most {
            if burst == from {
                real_settings = settings(config.initial, config.growth, config.threshold, Some(most), config.makes_room);
                model_settings = settings(
                    config.initial,
                    config.growth + model_growth_shift,
                    config.threshold,
                    Some(most),
                    config.makes_room,
                );
            }
        }
        let phase = burst % PHASE_PERIOD;
        let gate = MemoryGate {
            is_frozen: FROZEN_PHASE.contains(&phase),
            is_formation_blocked: BLOCKED_PHASE.contains(&phase),
        };
        let pattern = if rng.below(100) < NO_PATTERN_PERCENT {
            None
        } else if rng.below(100) < HOT_PERCENT {
            Some(rng.below(HOT_PATTERNS) as usize)
        } else {
            Some(rng.below(config.universe as u64) as usize)
        };

        let mut real_gone: Vec<Removed> = Vec::new();
        let mut model_gone: Vec<Gone> = Vec::new();
        if rng.below(100) < PROMOTE_PERCENT {
            let slot = rng.below(config.slots as u64) as u32;
            if storage.area().promote(slot) != model.promote(slot as usize) {
                differences.push(format!("burst {burst}: promote"));
            }
        }
        if rng.below(100) < REMOVE_PERCENT {
            let slot = rng.below(config.slots as u64) as u32;
            let removed = storage.area().remove(slot, |gone| real_gone.push(gone));
            if removed != model.slots[slot as usize].is_some() {
                differences.push(format!("burst {burst}: remove"));
            }
            if model.slots[slot as usize].is_some() {
                model.remove(slot as usize, "requested", &mut model_gone);
            }
        }
        let outcome = storage
            .area()
            .step(pattern.map(|number| ids[number]), &real_settings, gate, |gone| real_gone.push(gone));
        let expected = model.step(pattern, &model_settings, gate, &mut model_gone);

        let real_outcome = match outcome {
            MemoryStepOutcome::NoPattern => Outcome::NoPattern,
            MemoryStepOutcome::Matched(slot) => Outcome::Matched(slot),
            MemoryStepOutcome::Created(slot) => Outcome::Created(slot),
            MemoryStepOutcome::Blocked => Outcome::Blocked,
            MemoryStepOutcome::NoRoom => Outcome::NoRoom,
        };
        if real_outcome != expected {
            differences.push(format!("burst {burst}: outcome {real_outcome:?} against {expected:?}"));
        }
        let real_gone: Vec<Gone> = real_gone
            .iter()
            .map(|gone| Gone {
                slot: gone.slot,
                birth: gone.birth_number,
                was_long_term: gone.was_long_term,
                reason: reason_name(gone.reason),
            })
            .collect();
        if real_gone != model_gone {
            differences.push(format!("burst {burst}: removed neurons"));
        }
        let is_above_limit = real_settings.most_neurons.is_some_and(|most| storage.counters.in_use > most.get());
        reached.note(expected, &model_gone, is_above_limit);
        compare_state(burst, &storage, &model, &ids, &mut differences);
        if burst.is_multiple_of(REBUILD_EVERY) {
            compare_rebuild(burst, &storage, &mut differences);
        }
        if differences.len() > 20 {
            break;
        }
    }
    differences
}

#[test]
fn random_runs_match_the_naive_model() {
    let configs = configs();
    assert!(configs.len() >= 8);
    let mut reached = Reached::default();
    for (number, config) in configs.iter().enumerate() {
        let differences = run(config, 0xFEA9_1000 + number as u64, 0, &mut reached);
        assert!(
            differences.is_empty(),
            "setting {}: {:?}",
            config.name,
            &differences[..differences.len().min(5)]
        );
    }
    let cases = [
        reached.matched,
        reached.created,
        reached.blocked,
        reached.no_room,
        reached.expired,
        reached.short_term_made_room,
        reached.long_term_made_room,
        reached.requested,
        reached.several_gone,
        reached.above_limit,
    ];
    assert!(cases.iter().all(|&count| count >= 10), "a case was hardly reached: {reached:?}");
    println!("random runs: {} settings x {BURSTS} bursts, 0 differences, {reached:?}", configs.len());
}

#[test]
fn a_changed_growth_in_the_model_is_found() {
    let config = &configs()[0];
    assert!(!run(config, 0xFEA9_1000, 1, &mut Reached::default()).is_empty());
}
