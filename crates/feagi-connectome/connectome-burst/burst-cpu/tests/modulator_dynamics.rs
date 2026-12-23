//! What modulators do, without an engine: the golden traces of the previous engine, how the signals of a list add up, and how long
//! effects last

use burst_cpu::modulator_dynamics::{
    modulator_signal, step_modulator, LeakModulation, MappingModulation, MemoryModulation, ModulatedStrength, ModulationLevels, ModulatorSignal,
};
use connectome_basis::modulation::{
    FiringFactors, ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorState, ModulatorStrength, ModulatorTiming,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

#[derive(Deserialize)]
struct Trace {
    name: String,
    settings: TraceSettings,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct TraceSettings {
    source_psp: f32,
    modulators: Vec<TraceModulator>,
}

#[derive(Deserialize)]
struct TraceModulator {
    kind: String,
    magnitude_percent: f32,
    graded: bool,
    full_scale_potential: f32,
    driver_potential: f32,
    fire_bursts: Vec<u64>,
}

#[derive(Deserialize)]
struct Row {
    burst: u64,
    transmission_factor: f32,
    reward: f32,
    learning_factor: f32,
    contribution: f32,
}

fn kind_of(name: &str) -> ModulatorKind {
    match name {
        "synaptic.gate" => ModulatorKind::Gate,
        "synaptic.transmission_gain" => ModulatorKind::TransmissionGain,
        "synaptic.reward" => ModulatorKind::Reward,
        "synaptic.learning_rate" => ModulatorKind::LearningRate,
        other => panic!("unsupported modulator kind {other}"),
    }
}

fn settings_of(m: &TraceModulator) -> ModulatorSettings {
    let strength = if m.graded {
        ModulatorStrength::Graded {
            full_scale: m.full_scale_potential,
        }
    } else {
        ModulatorStrength::Fixed
    };
    ModulatorSettings::new(kind_of(&m.kind), m.magnitude_percent, strength, ModulatorTiming::EVERY_FIRE).unwrap()
}

type List = ModulatorListIndex<u32>;

/// The levels of list 1, which holds all of these, in their order
fn on_one_list<T>(signals: &[ModulatorSignal], read: impl Fn(ModulationLevels<'_>, List) -> T) -> T {
    let entries: Vec<ModulatorIndex<u32>> = (0..signals.len() as u32).map(ModulatorIndex::new).collect();
    read(ModulationLevels::new(signals, &[0, 0, entries.len() as u32], &entries), List::new(1))
}

/// Modulators whose drivers all fire
fn active(modulators: &[(ModulatorKind, f32)]) -> Vec<ModulatorSignal> {
    let signal = |&(kind, percent): &(ModulatorKind, f32)| ModulatorSignal {
        kind,
        signal: modulator_signal(&plain(kind, percent), true, 1.0),
    };
    modulators.iter().map(signal).collect()
}

/// What one trace of the old core says should happen, and what the new code makes of it
fn run_trace(trace: &Trace) -> Vec<(u32, u32, u32, u32)> {
    let modulators: Vec<ModulatorSettings> = trace.settings.modulators.iter().map(settings_of).collect();
    let mut states = vec![ModulatorState::IDLE; modulators.len()];
    let mut signals: Vec<ModulatorSignal> = modulators.iter().map(|m| ModulatorSignal { kind: m.kind(), signal: 0.0 }).collect();
    let mut out = Vec::new();
    for burst in 0..trace.rows.len() as u64 {
        // The signals in force during this burst were made in the one before
        let level = on_one_list(&signals, |levels, list| levels.mapping(list));
        let transmission = level.transmission();
        out.push((
            transmission.factor().to_bits(),
            level.reward().unwrap_or(0.0).to_bits(),
            level.learning_rate().factor().to_bits(),
            transmission.apply(trace.settings.source_psp).to_bits(),
        ));
        for (((settings, state), signal), m) in modulators.iter().zip(&mut states).zip(&mut signals).zip(&trace.settings.modulators) {
            let fired = m.fire_bursts.contains(&burst).then_some(m.driver_potential);
            let is_in_effect = step_modulator(state, settings.timing(), fired);
            signal.signal = modulator_signal(settings, is_in_effect, state.held_potential);
        }
    }
    out
}

#[test]
fn modulator_levels_match_the_golden_traces_bit_for_bit() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/modulators-golden-traces.json");
    let golden: Golden = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(golden.traces.len(), 4);
    let mut compared = 0;
    for trace in &golden.traces {
        let got = run_trace(trace);
        assert_eq!(got.len(), trace.rows.len(), "{}", trace.name);
        for (row, got) in trace.rows.iter().zip(got) {
            let want = (
                row.transmission_factor.to_bits(),
                row.reward.to_bits(),
                row.learning_factor.to_bits(),
                row.contribution.to_bits(),
            );
            assert_eq!(got, want, "trace {} burst {}", trace.name, row.burst);
            compared += 4;
        }
    }
    assert_eq!(compared, 4 * 16 * 4);
}

fn plain(kind: ModulatorKind, magnitude: f32) -> ModulatorSettings {
    ModulatorSettings::new(kind, magnitude, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap()
}

#[test]
fn strength_from_factor() {
    assert_eq!(ModulatedStrength::from_factor(1.0), ModulatedStrength::Open);
    assert_eq!(ModulatedStrength::from_factor(0.0), ModulatedStrength::Closed);
    assert_eq!(ModulatedStrength::from_factor(-0.5), ModulatedStrength::Closed);
    assert_eq!(ModulatedStrength::from_factor(f32::NAN), ModulatedStrength::Closed);
    assert_eq!(ModulatedStrength::from_factor(1.5), ModulatedStrength::Scaled(1.5));
    assert_eq!(ModulatedStrength::Scaled(1.5).apply(2.0), 3.0);
    assert_eq!(ModulatedStrength::Closed.apply(2.0), 0.0);
    assert!(ModulatedStrength::Closed.is_closed());
}

#[test]
fn settings_are_checked() {
    use connectome_basis::modulation::ModulatorSettingsError as E;
    let fixed = ModulatorStrength::Fixed;
    let follows = ModulatorTiming::EVERY_FIRE;
    let make = |kind, magnitude, strength, timing| ModulatorSettings::new(kind, magnitude, strength, timing);
    assert_eq!(make(ModulatorKind::Gate, -100.1, fixed, follows), Err(E::MagnitudeBelowMinus100));
    assert!(make(ModulatorKind::Gate, -100.0, fixed, follows).is_ok());
    assert_eq!(make(ModulatorKind::Gate, f32::NAN, fixed, follows), Err(E::MagnitudeNotFinite));
    assert_eq!(make(ModulatorKind::MemoryFreeze, 0.0, fixed, follows), Err(E::FreezeMagnitudeNotPositive));
    assert_eq!(
        make(
            ModulatorKind::Gate,
            50.0,
            fixed,
            ModulatorTiming {
                duration_bursts: 0,
                pause_bursts: 0
            }
        ),
        Err(E::DurationZero)
    );
    assert_eq!(
        make(ModulatorKind::Gate, 50.0, ModulatorStrength::Graded { full_scale: 0.0 }, follows),
        Err(E::FullScaleNotPositive)
    );
}

#[test]
fn signal_is_magnitude_times_strength() {
    let m = plain(ModulatorKind::Reward, 30.0);
    assert_eq!(modulator_signal(&m, false, 5.0), 0.0);
    assert_eq!(modulator_signal(&m, true, 5.0).to_bits(), (30.0f32 / 100.0).to_bits());
    let graded = ModulatorSettings::new(
        ModulatorKind::Reward,
        30.0,
        ModulatorStrength::Graded { full_scale: 10.0 },
        ModulatorTiming::EVERY_FIRE,
    )
    .unwrap();
    assert_eq!(
        modulator_signal(&graded, true, 5.0).to_bits(),
        ((30.0f32 / 100.0) * (5.0f32 / 10.0)).to_bits()
    );
    assert_eq!(modulator_signal(&graded, true, 40.0).to_bits(), (30.0f32 / 100.0).to_bits());
}

//region How long effects last

/// Which bursts are in effect, written as 1, for a driver that fires where `fires` has an x
fn effect(duration_bursts: u16, pause_bursts: u16, fires: &str) -> String {
    let timing = ModulatorTiming {
        duration_bursts,
        pause_bursts,
    };
    let mut state = ModulatorState::IDLE;
    let mut burst = |fired: char| {
        if step_modulator(&mut state, timing, (fired == 'x').then_some(1.0)) {
            '1'
        } else {
            '_'
        }
    };
    fires.chars().map(&mut burst).collect()
}

#[test]
fn an_effect_lasts_for_its_duration_and_then_pauses() {
    let always = "xxxxxxxxxxxx";
    // The golden trace "refractory_0_limit_3_snooze_0" of the previous engine, whose drivers pause for at least one burst, is 111_111_
    assert_eq!(effect(3, 1, always), "111_111_111_");
    assert_eq!(effect(3, 2, always), "111__111__11");
    assert_eq!(effect(1, 1, always), "1_1_1_1_1_1_");
    assert_eq!(effect(3, 0, always), "111111111111");
    // Every fire counts
    assert_eq!(effect(1, 0, always), "111111111111");
    assert_eq!(effect(1, 0, "x_xx__xxx_x_"), "1_11__111_1_");
    // One fire is enough for all of it, and one that comes during the effect or the pause starts nothing
    assert_eq!(effect(4, 2, "x___________"), "1111________");
    assert_eq!(effect(4, 2, "x_xx_x______"), "1111________");
    assert_eq!(effect(4, 2, "x_____x_____"), "1111__1111__");
    assert_eq!(effect(2, 1, "x_xx________"), "11_11_______");
}

/// The driver a modulator of the previous engine made for itself, written down from its source (`neural_dynamics.rs` and the spike trains of
/// `npu.rs`): one neuron with a fire limit, a snooze period and `spike_train`, threshold 1, and no leak
#[derive(Default)]
struct PreviousDriver {
    limit: u32,
    snooze: u32,
    countdown: u32,
    fires_in_a_row: u32,
    is_train_running: bool,
    is_fire_scheduled: bool,
}

impl PreviousDriver {
    fn burst(&mut self, has_input: bool) -> bool {
        let is_scheduled = std::mem::take(&mut self.is_fire_scheduled);
        // The neuron step
        let mut is_firing = false;
        if has_input && self.countdown == 0 {
            if self.fires_in_a_row >= self.limit {
                self.fires_in_a_row = 0;
            } else {
                is_firing = true;
                self.fires_in_a_row += 1;
                self.countdown = if self.fires_in_a_row >= self.limit { self.snooze } else { 0 };
            }
        }
        is_firing |= is_scheduled;
        // The end of the burst, for a neuron that stayed silent
        if !is_firing {
            if self.countdown == 0 {
                self.fires_in_a_row = 0;
            } else {
                self.countdown -= 1;
                if self.countdown == 0 && self.fires_in_a_row >= self.limit {
                    self.fires_in_a_row = 0;
                }
            }
        }
        // Its spike train
        if !is_firing {
            self.is_train_running = false;
        } else if self.is_train_running {
            self.fires_in_a_row += 1;
            if self.fires_in_a_row >= self.limit {
                self.is_train_running = false;
                self.countdown = self.snooze;
            } else {
                (self.countdown, self.is_fire_scheduled) = (1, true);
            }
        } else if self.fires_in_a_row < self.limit {
            self.is_train_running = true;
            (self.countdown, self.is_fire_scheduled) = (1, true);
        }
        is_firing
    }
}

/// 2,000 drivers with durations from 1 to 50 and rests from 0 to 5, whose inputs come at random, over 300 bursts
#[test]
fn effects_last_as_long_as_the_drivers_of_the_previous_engine_fired() {
    let mut random = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |below: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % below
    };
    let mut bursts_in_effect = 0;
    for driver in 0..2_000 {
        let (limit, rest, chance) = (1 + next(50) as u16, next(6) as u16, 1 + next(100));
        let mut previous = PreviousDriver {
            limit: limit.into(),
            snooze: rest.into(),
            ..Default::default()
        };
        let timing = ModulatorTiming {
            duration_bursts: limit,
            pause_bursts: rest.max(1),
        };
        let mut state = ModulatorState::IDLE;
        for burst in 0..300 {
            let fired = next(100) < chance;
            let is_in_effect = step_modulator(&mut state, timing, fired.then_some(1.0));
            assert_eq!(
                is_in_effect,
                previous.burst(fired),
                "driver {driver}, duration {limit}, rest {rest}, burst {burst}"
            );
            bursts_in_effect += usize::from(is_in_effect);
        }
    }
    assert!(bursts_in_effect > 100_000, "{bursts_in_effect}");
}

/// A graded effect keeps the strength it started with, and an edit of the magnitude acts at once
#[test]
fn an_effect_holds_the_strength_of_its_first_burst() {
    let make = |magnitude: f32| {
        let timing = ModulatorTiming {
            duration_bursts: 4,
            pause_bursts: 1,
        };
        ModulatorSettings::new(ModulatorKind::Reward, magnitude, ModulatorStrength::Graded { full_scale: 1.0 }, timing).unwrap()
    };
    let mut state = ModulatorState::IDLE;
    let mut reward_after = |magnitude: f32, potential: f32| {
        let settings = make(magnitude);
        let is_in_effect = step_modulator(&mut state, settings.timing(), Some(potential));
        modulator_signal(&settings, is_in_effect, state.held_potential).to_bits()
    };
    assert_eq!(reward_after(100.0, 0.5), 0.5f32.to_bits());
    assert_eq!(reward_after(100.0, 0.9), 0.5f32.to_bits());
    assert_eq!(reward_after(40.0, 0.9), ((40.0f32 / 100.0) * 0.5).to_bits());
    assert_eq!(reward_after(100.0, 0.9), 0.5f32.to_bits());
    assert_eq!(reward_after(100.0, 0.9), 0.0f32.to_bits(), "the pause");
    assert_eq!(reward_after(100.0, 0.25), 0.25f32.to_bits(), "the next effect starts with its own");
}

//endregion

//region What a list makes of its signals

#[test]
fn learning_signal_is_reward_times_learning_rate_when_the_mapping_waits_for_reward() {
    let read = |signals: &[ModulatorSignal]| on_one_list(signals, |levels, list| levels.mapping(list));
    let both = read(&active(&[(ModulatorKind::Reward, 100.0), (ModulatorKind::LearningRate, 50.0)]));
    assert_eq!(both.learning_signal(false), 1.5);
    let rate_only = read(&active(&[(ModulatorKind::LearningRate, 50.0)]));
    assert_eq!(rate_only.learning_signal(false), 1.5);
    // Lists no reward: waiting for reward by mode means no reward arrived
    assert_eq!(rate_only.learning_signal(true), 0.0);
    assert_eq!(MappingModulation::NONE.learning_signal(false), 1.0);
    assert_eq!(MappingModulation::NONE.reward(), None);
}

#[test]
fn list_zero_and_kinds_for_other_targets_change_nothing() {
    let signals = active(&[
        (ModulatorKind::Gate, 50.0),
        (ModulatorKind::Leak, 50.0),
        (ModulatorKind::MemoryFreeze, 50.0),
    ]);
    let of_none = on_one_list(&signals, |levels, _| {
        (levels.mapping(List::NONE), levels.leak(List::NONE), levels.memory(List::NONE))
    });
    assert_eq!(of_none, (MappingModulation::NONE, LeakModulation::NONE, MemoryModulation::NONE));
    let only_gate = on_one_list(&signals[..1], |levels, list| (levels.leak(list), levels.memory(list)));
    assert_eq!(only_gate, (LeakModulation::NONE, MemoryModulation::NONE));
    // Only a gate closes a connection. One that lists just a reward stays open, whether the reward comes or not
    for signal in [0.0, 1.0] {
        let rewarded = on_one_list(
            &[ModulatorSignal {
                kind: ModulatorKind::Reward,
                signal,
            }],
            |levels, list| levels.mapping(list),
        );
        assert_eq!(rewarded.transmission(), ModulatedStrength::Open);
    }
    let silent_gate = on_one_list(
        &[ModulatorSignal {
            kind: ModulatorKind::Gate,
            signal: 0.0,
        }],
        |levels, list| levels.mapping(list),
    );
    assert!(silent_gate.transmission().is_closed());
}

#[test]
#[should_panic]
fn reading_a_list_that_does_not_exist_stops() {
    on_one_list(&[], |levels, _| levels.memory(List::new(9)));
}

#[test]
fn factors_of_an_area_are_only_there_for_the_kinds_it_lists() {
    let signals = active(&[
        (ModulatorKind::FiringThreshold, 100.0),
        (ModulatorKind::Leak, 400.0),
        (ModulatorKind::ConstantLeak, -100.0),
        (ModulatorKind::FiringThreshold, 50.0),
    ]);
    let (leak, firing) = on_one_list(&signals, |levels, list| (levels.leak(list), levels.firing(list)));
    assert_eq!(
        (leak.modulate_leak(0.1), leak.modulate_leak(0.5), leak.modulate_constant_leak(2.0)),
        (0.5, 1.0, 0.0)
    );
    assert_eq!(
        firing,
        FiringFactors {
            threshold: Some(3.0),
            chance: None
        }
    );
    // Listed and silent is a factor of 1, not none
    let silent = [ModulatorSignal {
        kind: ModulatorKind::FiringProbability,
        signal: 0.0,
    }];
    assert_eq!(
        on_one_list(&silent, |levels, list| levels.firing(list)),
        FiringFactors {
            threshold: None,
            chance: Some(1.0)
        }
    );
    assert_eq!(LeakModulation::NONE.modulate_leak(0.25), 0.25);
}

#[test]
fn two_gains_on_one_list_multiply() {
    // 1.5 * 2.0 = 3.0; added they would be 2.5
    let gains = active(&[(ModulatorKind::TransmissionGain, 50.0), (ModulatorKind::TransmissionGain, 100.0)]);
    let mapping = on_one_list(&gains, |levels, list| levels.mapping(list));
    assert_eq!(mapping.transmission().apply(1.0).to_bits(), 3.0f32.to_bits());
}

#[test]
fn two_gates_on_one_list_give_the_larger_signal() {
    // The larger of 0.3 and 0.8, in either order. Their product would be 0.24 and their sum 1.1
    for percents in [[30.0, 80.0], [80.0, 30.0]] {
        let gates = active(&percents.map(|percent| (ModulatorKind::Gate, percent)));
        let mapping = on_one_list(&gates, |levels, list| levels.mapping(list));
        assert_eq!(mapping.transmission().apply(1.0).to_bits(), (80.0f32 / 100.0).to_bits());
    }
}

#[test]
fn memory_formations_multiply_and_freezes_add_up() {
    let read = |modulators: &[(ModulatorKind, f32)]| on_one_list(&active(modulators), |levels, list| levels.memory(list));
    // (1 - 0.5) * (1 - 0.5) = 0.25; added they would close it (0), and the larger alone would give 0.5
    let halved_twice = read(&[(ModulatorKind::MemoryFormation, -50.0), (ModulatorKind::MemoryFormation, -50.0)]);
    assert_eq!(halved_twice.formation().apply(1.0).to_bits(), 0.25f32.to_bits());
    assert!(!halved_twice.is_frozen());
    let closed = read(&[(ModulatorKind::MemoryFormation, -100.0), (ModulatorKind::MemoryFreeze, 10.0)]);
    assert!(closed.formation().is_closed() && closed.is_frozen());
}

/// 1.5 * 2.0 = 3.0; added they would be 2.5
#[test]
fn two_of_every_other_kind_that_is_a_factor_multiply_too() {
    let two = |kind: ModulatorKind| active(&[(kind, 50.0), (kind, 100.0)]);
    let learning = on_one_list(&two(ModulatorKind::LearningRate), |levels, list| levels.mapping(list));
    let leak = on_one_list(&two(ModulatorKind::Leak), |levels, list| levels.leak(list));
    let constant_leak = on_one_list(&two(ModulatorKind::ConstantLeak), |levels, list| levels.leak(list));
    let threshold = on_one_list(&two(ModulatorKind::FiringThreshold), |levels, list| levels.firing(list));
    let chance = on_one_list(&two(ModulatorKind::FiringProbability), |levels, list| levels.firing(list));
    assert_eq!(learning.learning_rate().factor(), 3.0);
    assert_eq!((leak.modulate_leak(0.125), constant_leak.modulate_constant_leak(0.125)), (0.375, 0.375));
    assert_eq!((threshold.threshold, chance.chance), (Some(3.0), Some(3.0)));
}

/// One of them in effect is enough, wherever it is on the list
#[test]
fn any_freeze_of_a_list_freezes() {
    let signal = |signal: f32| ModulatorSignal {
        kind: ModulatorKind::MemoryFreeze,
        signal,
    };
    for signals in [[signal(1.0), signal(0.0)], [signal(0.0), signal(1.0)]] {
        assert!(on_one_list(&signals, |levels, list| levels.memory(list)).is_frozen());
    }
}

/// The order of a list decides the last digit of a product, so it must be kept
#[test]
fn a_list_is_read_in_its_order() {
    let percents = [10.0f32, 20.0, 30.0];
    let product = |percents: [f32; 3]| {
        let gains = active(&percents.map(|percent| (ModulatorKind::TransmissionGain, percent)));
        on_one_list(&gains, |levels, list| levels.mapping(list)).transmission().factor()
    };
    let expected = |percents: [f32; 3]| percents.iter().fold(1.0f32, |product, percent| product * (1.0 + percent / 100.0));
    let backwards = [percents[2], percents[1], percents[0]];
    assert_ne!(
        expected(percents).to_bits(),
        expected(backwards).to_bits(),
        "an example in which the order shows"
    );
    assert_eq!(product(percents).to_bits(), expected(percents).to_bits());
    assert_eq!(product(backwards).to_bits(), expected(backwards).to_bits());
}

//endregion
