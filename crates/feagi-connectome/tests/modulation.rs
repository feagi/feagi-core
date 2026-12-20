//! The modulator levels against the golden traces of the old core, and the sizes of what is stored
#![cfg(feature = "std")]

use connectome_basis::modulation::{
    check_subscriptions, reset_modulators, ModulationLevels, SubscriptionError, step_modulators, DriverCommand, DriverFiring, LevelsMut, MappingModulation,
    MappingModulationIndex, MemoryModulation, MemoryModulationIndex, ModulatedStrength, NeuronModulationIndex,
    ModulatorKind, ModulatorSettings, ModulatorState, ModulatorStrength, ModulatorTiming,
    NeuronModulation, Subscription,
};
use connectome_basis::modulation::ModulatorIndex;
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
    ModulatorSettings::new(
        kind_of(&m.kind),
        m.magnitude_percent,
        strength,
        ModulatorTiming::FollowsDriver,
        None,
    )
    .unwrap()
}

type Index = u32;

/// What one trace of the old core says should happen, and what the new code makes of it
fn run_trace(trace: &Trace) -> Vec<(u32, u32, u32, u32)> {
    let modulators: Vec<ModulatorSettings> =
        trace.settings.modulators.iter().map(settings_of).collect();
    // One list of the mapping table (index 1) holds all of them, in order
    let subscriptions: Vec<Subscription<Index>> = (0..modulators.len())
        .map(|i| Subscription {
            list: 1,
            modulator: ModulatorIndex::new(i as u32),
        })
        .collect();
    let mut states = vec![ModulatorState::IDLE; modulators.len()];
    let mut commands = vec![DriverCommand::Free; modulators.len()];
    let mut mapping = [MappingModulation::NONE; 2];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 1];
    reset_modulators(
        &modulators,
        &mut states,
        &subscriptions,
        LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
        &mut commands,
    );
    let mut out = Vec::new();
    for burst in 0..trace.rows.len() as u64 {
        // The factors in force during this burst were made by the previous step
        let level = mapping[1];
        let transmission = level.transmission();
        out.push((
            transmission.factor().to_bits(),
            level.reward().unwrap_or(0.0).to_bits(),
            level.learning_rate().factor().to_bits(),
            transmission.apply(trace.settings.source_psp).to_bits(),
        ));
        let firing: Vec<DriverFiring> = trace
            .settings
            .modulators
            .iter()
            .map(|m| DriverFiring {
                fired: m.fire_bursts.contains(&burst),
                potential: m.driver_potential,
            })
            .collect();
        step_modulators(
            &modulators,
            &mut states,
            &firing,
            &subscriptions,
            LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
            &mut commands,
        );
    }
    out
}

#[test]
fn modulator_levels_match_the_golden_traces_bit_for_bit() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/modulators-golden-traces.json");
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
    ModulatorSettings::new(
        kind,
        magnitude,
        ModulatorStrength::Fixed,
        ModulatorTiming::FollowsDriver,
        None,
    )
    .unwrap()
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
    let follows = ModulatorTiming::FollowsDriver;
    let make = |kind, magnitude, strength, timing| ModulatorSettings::new(kind, magnitude, strength, timing, None);
    assert_eq!(make(ModulatorKind::Gate, -100.1, fixed, follows), Err(E::MagnitudeBelowMinus100));
    assert!(make(ModulatorKind::Gate, -100.0, fixed, follows).is_ok());
    assert_eq!(make(ModulatorKind::Gate, f32::NAN, fixed, follows), Err(E::MagnitudeNotFinite));
    assert_eq!(make(ModulatorKind::MemoryFreeze, 0.0, fixed, follows), Err(E::FreezeMagnitudeNotPositive));
    assert_eq!(make(ModulatorKind::MemoryCapture, 101.0, fixed, follows), Err(E::MagnitudeOutOfRange));
    assert_eq!(make(ModulatorKind::MemoryForget, 0.5, fixed, follows), Err(E::MagnitudeOutOfRange));
    let with_window = |kind, window| ModulatorSettings::new(kind, 50.0, fixed, follows, window);
    assert_eq!(with_window(ModulatorKind::MemoryForget, Some(0)), Err(E::WindowZero));
    assert_eq!(with_window(ModulatorKind::MemoryCapture, Some(5)), Err(E::WindowOnOtherKind));
    assert!(with_window(ModulatorKind::MemoryForget, Some(5)).is_ok());
    assert_eq!(
        make(ModulatorKind::Gate, 50.0, fixed, ModulatorTiming::Own { duration_bursts: 0, rest_bursts: 0 }),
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
    assert_eq!(m.signal(false, 5.0), 0.0);
    assert_eq!(m.signal(true, 5.0).to_bits(), (30.0f32 / 100.0).to_bits());
    let graded = ModulatorSettings::new(
        ModulatorKind::Reward,
        30.0,
        ModulatorStrength::Graded { full_scale: 10.0 },
        ModulatorTiming::FollowsDriver,
        None,
    )
    .unwrap();
    assert_eq!(graded.signal(true, 5.0).to_bits(), ((30.0f32 / 100.0) * (5.0f32 / 10.0)).to_bits());
    assert_eq!(graded.signal(true, 40.0).to_bits(), (30.0f32 / 100.0).to_bits());
}

/// Runs a single modulator with its own timing against a neuron that obeys the commands
fn own_pattern(duration: u16, rest: u16, inputs: &[bool]) -> Vec<bool> {
    let settings = ModulatorSettings::new(
        ModulatorKind::Gate,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::Own { duration_bursts: duration, rest_bursts: rest },
        None,
    )
    .unwrap();
    let modulators = [settings];
    let mut states = [ModulatorState::IDLE];
    let mut commands = [DriverCommand::Free];
    let mut mapping = [MappingModulation::NONE; 2];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 1];
    let subscriptions = [Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(0) }];
    let mut fired_pattern = Vec::new();
    let mut command = DriverCommand::Free;
    for &input in inputs {
        let fired = match command {
            DriverCommand::Free => input,
            DriverCommand::Fire => true,
            DriverCommand::Rest => false,
        };
        fired_pattern.push(fired);
        step_modulators(
            &modulators,
            &mut states,
            &[DriverFiring { fired, potential: 1.0 }],
            &subscriptions,
            LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
            &mut commands,
        );
        command = commands[0];
    }
    fired_pattern
}

#[test]
fn a_driver_with_its_own_timing_fires_for_its_duration_then_rests_at_least_one_burst() {
    let always = [true; 12];
    let show = |p: Vec<bool>| p.iter().map(|f| if *f { '1' } else { '_' }).collect::<String>();
    // The golden trace "refractory_0_limit_3_snooze_0" is 111_111_
    assert_eq!(show(own_pattern(3, 0, &always)), "111_111_111_");
    assert_eq!(show(own_pattern(3, 1, &always)), "111_111_111_");
    assert_eq!(show(own_pattern(3, 2, &always)), "111__111__11");
    assert_eq!(show(own_pattern(1, 0, &always)), "1_1_1_1_1_1_");
    // A trigger during the rest is dropped, one right after it starts the effect
    let mut sparse = [false; 8];
    sparse[0] = true;
    sparse[2] = true;
    sparse[3] = true;
    assert_eq!(show(own_pattern(2, 1, &sparse)), "11_11___");
}

#[test]
fn an_own_timing_holds_the_strength_of_its_first_burst() {
    let settings = ModulatorSettings::new(
        ModulatorKind::Reward,
        100.0,
        ModulatorStrength::Graded { full_scale: 1.0 },
        ModulatorTiming::Own { duration_bursts: 3, rest_bursts: 1 },
        None,
    )
    .unwrap();
    let mut states = [ModulatorState::IDLE];
    let mut commands = [DriverCommand::Free];
    let mut mapping = [MappingModulation::NONE; 2];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 1];
    let subscriptions = [Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(0) }];
    let potentials = [0.25f32, 1.0, 0.5];
    let mut seen = Vec::new();
    for potential in potentials {
        step_modulators(
            &[settings],
            &mut states,
            &[DriverFiring { fired: true, potential }],
            &subscriptions,
            LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
            &mut commands,
        );
        seen.push(mapping[1].reward().unwrap());
    }
    assert_eq!(seen, [0.25, 0.25, 0.25]);
    assert_eq!(commands[0], DriverCommand::Rest);
}

#[test]
fn a_driver_that_was_told_to_fire_and_did_not_ends_the_effect() {
    let settings = ModulatorSettings::new(
        ModulatorKind::Reward,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::Own { duration_bursts: 3, rest_bursts: 1 },
        None,
    )
    .unwrap();
    let mut states = [ModulatorState::IDLE];
    let mut commands = [DriverCommand::Free];
    let mut mapping = [MappingModulation::NONE; 2];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 1];
    let subscriptions = [Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(0) }];
    let mut step = |fired| {
        step_modulators(
            &[settings],
            &mut states,
            &[DriverFiring { fired, potential: 1.0 }],
            &subscriptions,
            LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
            &mut commands,
        );
        (mapping[1].reward().unwrap(), commands[0])
    };
    assert_eq!(step(true), (1.0, DriverCommand::Fire));
    assert_eq!(step(false), (0.0, DriverCommand::Free));
}

#[test]
fn memory_levels_follow_the_old_combining() {
    let forget_a = ModulatorSettings::new(ModulatorKind::MemoryForget, 50.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, Some(7)).unwrap();
    let forget_b = ModulatorSettings::new(ModulatorKind::MemoryForget, 20.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
    let capture_a = plain(ModulatorKind::MemoryCapture, 40.0);
    let capture_b = plain(ModulatorKind::MemoryCapture, 90.0);
    let modulators = [forget_a, forget_b, capture_a, capture_b, plain(ModulatorKind::MemoryFormation, -100.0), plain(ModulatorKind::MemoryFreeze, 10.0)];
    let subscriptions: Vec<Subscription<u32>> = (0..6).map(|i| Subscription { list: 1, modulator: ModulatorIndex::new(i) }).collect();
    let mut states = [ModulatorState::IDLE; 6];
    let mut commands = [DriverCommand::Free; 6];
    let mut mapping = [MappingModulation::NONE; 1];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 2];
    reset_modulators(&modulators, &mut states, &subscriptions, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    let m = memory[1];
    assert!(m.lists_forget() && m.forget().is_none() && m.capture().is_none() && !m.is_frozen());
    assert_eq!(m.formation(), ModulatedStrength::Open);
    // Only the second forget and the larger capture fire
    let firing = [
        DriverFiring::SILENT,
        DriverFiring { fired: true, potential: 1.0 },
        DriverFiring::SILENT,
        DriverFiring { fired: true, potential: 1.0 },
        DriverFiring { fired: true, potential: 1.0 },
        DriverFiring { fired: true, potential: 1.0 },
    ];
    step_modulators(&modulators, &mut states, &firing, &subscriptions, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    let m = memory[1];
    let forget = m.forget().unwrap();
    assert_eq!(forget.signal.to_bits(), (20.0f32 / 100.0).to_bits());
    assert_eq!(forget.recency_window_bursts, None);
    assert!(forget.uses_initial_lifespan);
    assert_eq!(m.capture(), Some(90.0));
    assert!(m.is_frozen());
    assert!(m.formation().is_closed());
    // The first forget alone: its window counts
    let firing = [DriverFiring { fired: true, potential: 1.0 }, DriverFiring::SILENT, DriverFiring::SILENT, DriverFiring::SILENT, DriverFiring::SILENT, DriverFiring::SILENT];
    step_modulators(&modulators, &mut states, &firing, &subscriptions, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    let forget = memory[1].forget().unwrap();
    assert_eq!(forget.recency_window_bursts, Some(7));
    assert!(!forget.uses_initial_lifespan);
    // Capture strength is the largest listed, also while nothing fires... but only while recording
    assert_eq!(memory[1].capture(), None);
    assert_eq!(MemoryModulation::NONE.capture(), None);
}

#[test]
fn learning_signal_is_reward_times_learning_rate_when_the_mapping_waits_for_reward() {
    let modulators = [plain(ModulatorKind::Reward, 100.0), plain(ModulatorKind::LearningRate, 50.0)];
    let subs = [
        Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(0) },
        Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(1) },
        Subscription::<u32> { list: 2, modulator: ModulatorIndex::new(1) },
    ];
    let mut states = [ModulatorState::IDLE; 2];
    let mut commands = [DriverCommand::Free; 2];
    let mut mapping = [MappingModulation::NONE; 3];
    let mut neuron = [NeuronModulation::NONE; 1];
    let mut memory = [MemoryModulation::NONE; 1];
    let firing = [DriverFiring { fired: true, potential: 1.0 }; 2];
    step_modulators(&modulators, &mut states, &firing, &subs, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    assert_eq!(mapping[1].learning_signal(false), 1.5);
    assert_eq!(mapping[2].learning_signal(false), 1.5);
    // List 2 lists no reward: waiting for reward by mode means no reward arrived
    assert_eq!(mapping[2].learning_signal(true), 0.0);
    assert_eq!(MappingModulation::NONE.learning_signal(false), 1.0);
    assert_eq!(MappingModulation::NONE.reward(), None);
    let levels = ModulationLevels::new(&mapping, &neuron, &memory);
    assert_eq!(levels.mapping(MappingModulationIndex::<u32>::NONE), MappingModulation::NONE);
    assert_eq!(levels.mapping(MappingModulationIndex::<u32>::new(1)), mapping[1]);
    assert_eq!(levels.memory(MemoryModulationIndex::<u32>::NONE), MemoryModulation::NONE);
    assert_eq!(levels.neuron(NeuronModulationIndex::<u32>::NONE), NeuronModulation::NONE);
}

#[test]
#[should_panic]
fn reading_a_list_that_does_not_exist_stops() {
    let (mapping, neuron, memory) = ([MappingModulation::NONE; 2], [NeuronModulation::NONE; 1], [MemoryModulation::NONE; 1]);
    ModulationLevels::new(&mapping, &neuron, &memory).memory(MemoryModulationIndex::<u32>::new(9));
}

#[test]
fn a_plan_is_checked_when_it_is_set() {
    let modulators = [plain(ModulatorKind::Gate, 100.0), plain(ModulatorKind::Leak, 10.0)];
    let sub = |list: u32, modulator: u32| Subscription::<u32> { list, modulator: ModulatorIndex::new(modulator) };
    // Tables of 2 mapping lists, 3 neuron lists and 1 memory list (entry 0 is NONE)
    let check = |subs: &[Subscription<u32>]| check_subscriptions(&modulators, subs, 2, 3, 1);
    assert_eq!(check(&[sub(1, 0), sub(2, 1)]), Ok(()));
    assert_eq!(check(&[sub(1, 0), sub(0, 0)]), Err(SubscriptionError::ListZero { index: 1 }));
    // The gate is a mapping modulator: list 2 does not exist in a table of 2
    assert_eq!(check(&[sub(2, 0)]), Err(SubscriptionError::ListOutOfRange { index: 0 }));
    assert_eq!(check(&[sub(1, 2)]), Err(SubscriptionError::ModulatorOutOfRange { index: 0 }));
}

#[test]
#[should_panic]
fn a_subscription_on_list_zero_stops_the_step() {
    let modulators = [plain(ModulatorKind::Gate, 100.0)];
    let mut states = [ModulatorState::IDLE];
    let mut commands = [DriverCommand::Free];
    let (mut mapping, mut neuron, mut memory) = ([MappingModulation::NONE; 2], [NeuronModulation::NONE; 1], [MemoryModulation::NONE; 1]);
    let subs = [Subscription::<u32> { list: 0, modulator: ModulatorIndex::new(0) }];
    step_modulators(&modulators, &mut states, &[DriverFiring::SILENT], &subs, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
}

#[test]
#[should_panic]
fn slices_of_different_lengths_stop_the_step() {
    let modulators = [plain(ModulatorKind::Gate, 100.0)];
    let mut states = [ModulatorState::IDLE; 2];
    let mut commands = [DriverCommand::Free];
    let (mut mapping, mut neuron, mut memory) = ([MappingModulation::NONE; 2], [NeuronModulation::NONE; 1], [MemoryModulation::NONE; 1]);
    step_modulators::<u32>(&modulators, &mut states, &[DriverFiring::SILENT], &[], LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
}

#[test]
fn an_edit_of_the_magnitude_in_the_middle_of_an_effect_acts_at_once() {
    let make = |magnitude: f32| {
        ModulatorSettings::new(
            ModulatorKind::Reward,
            magnitude,
            ModulatorStrength::Graded { full_scale: 1.0 },
            ModulatorTiming::Own { duration_bursts: 4, rest_bursts: 1 },
            None,
        )
        .unwrap()
    };
    let mut states = [ModulatorState::IDLE];
    let mut commands = [DriverCommand::Free];
    let (mut mapping, mut neuron, mut memory) = ([MappingModulation::NONE; 2], [NeuronModulation::NONE; 1], [MemoryModulation::NONE; 1]);
    let subs = [Subscription::<u32> { list: 1, modulator: ModulatorIndex::new(0) }];
    let mut reward_after = |magnitude: f32, potential: f32| {
        step_modulators(
            &[make(magnitude)],
            &mut states,
            &[DriverFiring { fired: true, potential }],
            &subs,
            LevelsMut::new(&mut mapping, &mut neuron, &mut memory),
            &mut commands,
        );
        mapping[1].reward().unwrap()
    };
    // The first burst sets the potential. Later bursts hold it, whatever the driver reports now
    assert_eq!(reward_after(100.0, 0.5).to_bits(), ((100.0f32 / 100.0) * 0.5).to_bits());
    assert_eq!(reward_after(100.0, 0.9).to_bits(), ((100.0f32 / 100.0) * 0.5).to_bits());
    // The magnitude is edited in the middle of the effect: the next burst uses it
    assert_eq!(reward_after(40.0, 0.9).to_bits(), ((40.0f32 / 100.0) * 0.5).to_bits());
}

#[test]
fn neuron_factors_apply_with_the_limits_of_the_value() {
    let modulators = [
        plain(ModulatorKind::FiringThreshold, 100.0),
        plain(ModulatorKind::Leak, 400.0),
        plain(ModulatorKind::ConstantLeak, -100.0),
        plain(ModulatorKind::FiringProbability, 300.0),
    ];
    let subs: Vec<Subscription<u32>> = (0..4).map(|i| Subscription { list: 1, modulator: ModulatorIndex::new(i) }).collect();
    let mut states = [ModulatorState::IDLE; 4];
    let mut commands = [DriverCommand::Free; 4];
    let (mut mapping, mut neuron, mut memory) = ([MappingModulation::NONE; 1], [NeuronModulation::NONE; 2], [MemoryModulation::NONE; 1]);
    step_modulators(&modulators, &mut states, &[DriverFiring { fired: true, potential: 1.0 }; 4], &subs, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    let n = neuron[1];
    assert_eq!(n.modulate_threshold(0.75), 1.5);
    assert_eq!(n.modulate_leak(0.5), 1.0);
    assert_eq!(n.modulate_constant_leak(2.0), 0.0);
    assert_eq!(n.modulate_excitability(0.5), 1.0);
    // Also with a factor of 1
    assert_eq!(NeuronModulation::NONE.modulate_leak(0.25), 0.25);
    assert_eq!(NeuronModulation::NONE.modulate_threshold(-1.0), 0.0);
}

#[test]
fn sizes_of_what_is_stored() {
    use core::mem::size_of;
    // Targets of section 6 of the design, at 32-bit index size
    println!("ModulatorSettings {}", size_of::<ModulatorSettings>());
    println!("ModulatorState {}", size_of::<ModulatorState>());
    println!("Subscription<u32> {}", size_of::<Subscription<u32>>());
    println!("MappingModulation {}", size_of::<MappingModulation>());
    println!("NeuronModulation {}", size_of::<NeuronModulation>());
    println!("MemoryModulation {}", size_of::<MemoryModulation>());
    assert_eq!(size_of::<ModulatorSettings>() + size_of::<ModulatorState>(), 40); // target 48
    assert_eq!(size_of::<Subscription<u32>>(), 8);
    assert_eq!(size_of::<Subscription<u8>>(), 2);
    assert_eq!(size_of::<MappingModulation>(), 20); // target 16, over by the two flags
    assert_eq!(size_of::<NeuronModulation>(), 16);
    // Over its target of 20: the sums of freeze, capture and forget, the capture strength, the
    // window and four flags are kept apart until the step has walked all subscriptions
    assert_eq!(size_of::<MemoryModulation>(), 28);
}

/// Fires every modulator once, all on list 1, and hands back the levels of that list
fn levels_of_modulators_on_one_list(modulators: &[ModulatorSettings]) -> (MappingModulation, MemoryModulation) {
    let subscriptions: Vec<Subscription<u32>> = (0..modulators.len() as u32).map(|i| Subscription { list: 1, modulator: ModulatorIndex::new(i) }).collect();
    let mut states = vec![ModulatorState::IDLE; modulators.len()];
    let mut commands = vec![DriverCommand::Free; modulators.len()];
    let firing = vec![DriverFiring { fired: true, potential: 1.0 }; modulators.len()];
    let mut mapping = [MappingModulation::NONE; 2];
    let mut neuron = [NeuronModulation::NONE; 2];
    let mut memory = [MemoryModulation::NONE; 2];
    step_modulators(modulators, &mut states, &firing, &subscriptions, LevelsMut::new(&mut mapping, &mut neuron, &mut memory), &mut commands);
    (mapping[1], memory[1])
}

#[test]
fn two_gains_on_one_list_multiply() {
    // 1.5 * 2.0 = 3.0; added they would be 2.5
    let (mapping, _) = levels_of_modulators_on_one_list(&[plain(ModulatorKind::TransmissionGain, 50.0), plain(ModulatorKind::TransmissionGain, 100.0)]);
    assert_eq!(mapping.transmission().apply(1.0).to_bits(), 3.0f32.to_bits());
}

#[test]
fn two_gates_on_one_list_give_the_larger_signal() {
    // The larger of 0.3 and 0.8, in either order. Their product would be 0.24 and their sum 1.1
    for modulators in [
        [plain(ModulatorKind::Gate, 30.0), plain(ModulatorKind::Gate, 80.0)],
        [plain(ModulatorKind::Gate, 80.0), plain(ModulatorKind::Gate, 30.0)],
    ] {
        let (mapping, _) = levels_of_modulators_on_one_list(&modulators);
        assert_eq!(mapping.transmission().apply(1.0).to_bits(), (80.0f32 / 100.0).to_bits());
    }
}

#[test]
fn two_formation_modulators_multiply() {
    // (1 - 0.5) * (1 - 0.5) = 0.25; added they would close it (0), and the larger alone would give 0.5
    let (_, memory) = levels_of_modulators_on_one_list(&[plain(ModulatorKind::MemoryFormation, -50.0), plain(ModulatorKind::MemoryFormation, -50.0)]);
    assert_eq!(memory.formation().apply(1.0).to_bits(), 0.25f32.to_bits());
}

#[test]
fn two_active_forget_modulators_with_windows_give_the_longer_window() {
    let forget = |window: u32| {
        ModulatorSettings::new(ModulatorKind::MemoryForget, 50.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, Some(window)).unwrap()
    };
    for modulators in [[forget(3), forget(9)], [forget(9), forget(3)]] {
        let (_, memory) = levels_of_modulators_on_one_list(&modulators);
        let forget = memory.forget().unwrap();
        assert_eq!(forget.recency_window_bursts, Some(9));
        assert!(!forget.uses_initial_lifespan);
    }
}
