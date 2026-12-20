//! The leak rules against the golden traces of the old core, and the sizes of what is stored
#![cfg(feature = "std")]

use connectome_basis::leak_regulation::{
    leak_charge, step_leak_homeostat, LeakHomeostat, LeakHomeostatClock, LeakHomeostatNeuron,
    LeakHomeostatSettings, LeakRegulation, LeakRegulationError, LeakRule, LeakSetPoint,
    LeakTarget, SilentNeurons,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

#[derive(Deserialize)]
struct Trace {
    name: String,
    #[serde(default)]
    settings: Option<Settings>,
    #[serde(default)]
    base_leak: f32,
    #[serde(default)]
    drive: f32,
    #[serde(default)]
    leak_min: f32,
    #[serde(default)]
    leak_max: f32,
    #[serde(default)]
    leak_levels: u32,
    #[serde(default)]
    counter_timeout_bursts: u32,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Settings {
    target_mode: String,
    base_leak: f32,
    drive: f32,
    target_firing_per_burst: f32,
    rate_ema_tau_bursts: f32,
    gain: f32,
    leak_min: f32,
    leak_max: f32,
    update_every_n_bursts: u32,
    arm_bursts: u32,
    arm_tau_bursts: f32,
}

#[derive(Deserialize)]
struct Row {
    burst: u64,
    fired: bool,
    membrane_potential: f32,
    rate_ema: f32,
    leak: f32,
    #[serde(default)]
    armed: bool,
}

fn defaults() -> LeakHomeostatSettings {
    LeakHomeostatSettings {
        rule: LeakRule::Proportional,
        target: LeakTarget::Coefficient,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.1,
        rate_ema_tau_bursts: 50.0,
        gain: 0.2,
        min: 0.02,
        max: 0.5,
        update_every_n_bursts: 1,
        arm_bursts: 500,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.001,
        leak_levels: 2,
        counter_timeout_bursts: 1,
    }
}

/// The homeostat as the old core had it while it was recorded. The old core takes `exp` from the platform, and the Mac it ran
/// on gives another last digit for a time constant of 20 than `libm`. So these numbers are from there
fn recorded_homeostat(settings: &LeakHomeostatSettings, base_leak: f32) -> LeakHomeostat {
    assert_eq!(settings.rate_ema_tau_bursts, 20.0);
    let rate_share = f32::from_bits(0x3D47_C3B0);
    let (arm_share, arm_bias) = match (settings.arm_tau_bursts, settings.arm_bursts) {
        (Some(25.0), 100) => (f32::from_bits(0x3D20_9B40), f32::from_bits(0x3F7B4FAB)),
        (Some(125.0), 500) => (f32::from_bits(0x3C02_8C80), f32::from_bits(0x3F7B4FA9)),
        other => panic!("nothing recorded for {other:?}"),
    };
    LeakHomeostat::from_computed(settings, base_leak, rate_share, arm_share, arm_bias).unwrap()
}

/// One neuron driven by a constant input, as the old tests do: leak, add the input, fire at 1
fn run(
    settings: &LeakHomeostatSettings,
    base_leak: f32,
    drive: f32,
    bursts: usize,
) -> Vec<(bool, f32, f32, f32, bool)> {
    let area = recorded_homeostat(settings, base_leak);
    let mut neuron = LeakHomeostatNeuron::new(&area);
    let mut clock = LeakHomeostatClock::default();
    let mut potential = 0.0f32;
    let mut rows = Vec::new();
    for _ in 0..bursts {
        let sum = leak_charge(potential, neuron.leak(), 0.0, 1) + drive;
        let fired = sum >= 1.0;
        potential = if fired { 0.0 } else { sum };
        let burst = area.begin_burst(&mut clock);
        step_leak_homeostat(&area, &burst, &mut neuron, fired);
        let armed = settings.set_point == LeakSetPoint::PerNeuron && !neuron.is_regulated();
        rows.push((fired, potential + 0.0, neuron.average(), neuron.leak(), armed));
    }
    rows
}

fn load(name: &str) -> Golden {
    let path = format!("{}/tests/data/{name}-golden-traces.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn proportional_leak_matches_the_golden_traces_bit_for_bit() {
    let golden = load("self-tuning-leak");
    assert_eq!(golden.traces.len(), 4);
    let mut compared = 0;
    for trace in &golden.traces {
        let s = trace.settings.as_ref().unwrap();
        let mut settings = defaults();
        settings.target_firing_per_burst = s.target_firing_per_burst;
        settings.rate_ema_tau_bursts = s.rate_ema_tau_bursts;
        settings.gain = s.gain;
        settings.min = s.leak_min;
        settings.max = s.leak_max;
        settings.update_every_n_bursts = s.update_every_n_bursts;
        settings.arm_bursts = s.arm_bursts;
        settings.arm_tau_bursts = Some(s.arm_tau_bursts);
        settings.set_point = match s.target_mode.as_str() {
            "area" => LeakSetPoint::Area,
            "per_neuron" => LeakSetPoint::PerNeuron,
            other => panic!("{other}"),
        };
        let rows = run(&settings, s.base_leak, s.drive, trace.rows.len());
        for (want, got) in trace.rows.iter().zip(rows) {
            let at = format!("trace {} burst {}", trace.name, want.burst);
            assert_eq!(got.0, want.fired, "fired, {at}");
            assert_eq!(got.1.to_bits(), want.membrane_potential.to_bits(), "membrane, {at}");
            assert_eq!(got.2.to_bits(), want.rate_ema.to_bits(), "rate, {at}");
            assert_eq!(got.3.to_bits(), want.leak.to_bits(), "leak, {at}");
            assert_eq!(got.4, want.armed, "armed, {at}");
            compared += 5;
        }
    }
    assert_eq!(compared, 4 * 300 * 5);
}

#[test]
fn counter_leak_matches_the_golden_trace_bit_for_bit() {
    let golden = load("self-tuning-leak-counter");
    assert_eq!(golden.traces.len(), 1);
    let trace = &golden.traces[0];
    let mut settings = defaults();
    settings.rule = LeakRule::Counter;
    settings.min = trace.leak_min;
    settings.max = trace.leak_max;
    settings.leak_levels = trace.leak_levels;
    settings.counter_timeout_bursts = trace.counter_timeout_bursts;
    settings.rate_ema_tau_bursts = 20.0;
    // Not used, as the area doesn't arm
    settings.arm_tau_bursts = Some(125.0);
    let rows = run(&settings, trace.base_leak, trace.drive, trace.rows.len());
    let mut compared = 0;
    for (want, got) in trace.rows.iter().zip(rows) {
        let at = format!("burst {}", want.burst);
        assert_eq!(got.0, want.fired, "fired, {at}");
        assert_eq!(got.1.to_bits(), want.membrane_potential.to_bits(), "membrane, {at}");
        assert_eq!(got.2.to_bits(), want.rate_ema.to_bits(), "rate, {at}");
        assert_eq!(got.3.to_bits(), want.leak.to_bits(), "leak, {at}");
        compared += 4;
    }
    assert_eq!(compared, 200 * 4);
}

/// The exact digits for every platform. If this fails on one, or with a newer `libm`, a brain leaks differently there!
#[test]
fn the_shares_are_the_same_on_every_platform() {
    // After one fire from 0, the average is the share itself
    for (tau, share) in [(1.0f32, 0x3F21_D2A7u32), (5.0, 0x3E39_9EA4), (20.0, 0x3D47_C3A0), (50.0, 0x3CA2_3660), (125.0, 0x3C02_8C80)] {
        let mut settings = defaults();
        settings.rate_ema_tau_bursts = tau;
        let area = LeakHomeostat::new(&settings, 0.1).unwrap();
        let mut neuron = LeakHomeostatNeuron::new(&area);
        let burst = area.begin_burst(&mut LeakHomeostatClock::default());
        step_leak_homeostat(&area, &burst, &mut neuron, true);
        assert_eq!(neuron.average().to_bits(), share, "time constant {tau}: {:#X}", neuron.average().to_bits());
    }
    // The power only counts for an area that measures the rate of each neuron first
    let mut settings = defaults();
    settings.set_point = LeakSetPoint::PerNeuron;
    settings.rate_ema_tau_bursts = 20.0;
    settings.arm_bursts = 37;
    settings.gain = 0.01;
    let area = LeakHomeostat::new(&settings, 0.1).unwrap();
    let mut neuron = LeakHomeostatNeuron::new(&area);
    let mut clock = LeakHomeostatClock::default();
    for n in 0..60 {
        let burst = area.begin_burst(&mut clock);
        step_leak_homeostat(&area, &burst, &mut neuron, n % 3 == 0);
    }
    assert_eq!(neuron.leak().to_bits(), 0x3DAC_FACB, "leak: {:#X}", neuron.leak().to_bits());
}

/// The same area and firing on 1, 2 and 8 threads: every bit of every neuron is the same
#[test]
fn threads_do_not_change_a_single_bit() {
    const NEURONS: usize = 10_000;
    const BURSTS: usize = 150;
    let mut settings = defaults();
    settings.set_point = LeakSetPoint::PerNeuron;
    settings.arm_bursts = 40;
    settings.update_every_n_bursts = 3;
    let area = LeakHomeostat::new(&settings, 0.1).unwrap();
    // A cheap fixed pseudo-random firing record that differs per neuron and burst
    let fires = |neuron: usize, burst: usize| -> bool {
        let mut x = (neuron as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (burst as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        x ^= x >> 29;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 32;
        (x % 100) < 5 + (neuron % 40) as u64
    };
    let run_threads = |threads: usize| -> Vec<[u32; 2]> {
        let mut state = vec![LeakHomeostatNeuron::new(&area); NEURONS];
        let mut clock = LeakHomeostatClock::default();
        for burst in 0..BURSTS {
            let now = area.begin_burst(&mut clock);
            let chunk = NEURONS.div_ceil(threads);
            std::thread::scope(|scope| {
                for (part, slice) in state.chunks_mut(chunk).enumerate() {
                    scope.spawn(move || {
                        for (i, neuron) in slice.iter_mut().enumerate() {
                            let id = part * chunk + i;
                            step_leak_homeostat(&area, &now, neuron, fires(id, burst));
                        }
                    });
                }
            });
        }
        state.iter().map(|n| [n.leak().to_bits(), n.average().to_bits()]).collect()
    };
    let one = run_threads(1);
    assert_eq!(one, run_threads(2));
    assert_eq!(one, run_threads(8));
    // And the leaks did move, so the comparison says something
    let moved = one.iter().filter(|b| f32::from_bits(b[0]) != 0.1).count();
    assert!(moved > NEURONS / 2, "only {moved} neurons moved their leak");
}

#[test]
fn settings_are_checked() {
    let mut s = defaults();
    assert!(LeakHomeostat::new(&s, 0.1).is_ok());
    s.rate_ema_tau_bursts = 0.0;
    assert_eq!(LeakHomeostat::new(&s, 0.1), Err(LeakRegulationError::RateTauNotPositive));
    s = defaults();
    s.min = 0.6;
    assert_eq!(LeakHomeostat::new(&s, 0.1), Err(LeakRegulationError::BoundsNotValid));
    s = defaults();
    s.rule = LeakRule::Counter;
    s.leak_levels = 1;
    assert_eq!(LeakHomeostat::new(&s, 0.1), Err(LeakRegulationError::LevelsBelowTwo));
    s.leak_levels = 4;
    s.counter_timeout_bursts = 0;
    assert_eq!(LeakHomeostat::new(&s, 0.1), Err(LeakRegulationError::TimeoutZero));
    s = defaults();
    s.target = LeakTarget::Current;
    s.min = 0.0;
    s.max = 3.0;
    assert!(LeakHomeostat::new(&s, 0.1).is_ok());
    assert_eq!(LeakRegulation::new(f32::NAN, 0.0, None), Err(LeakRegulationError::BaseNotValid));
    assert_eq!(LeakRegulation::new(0.1, -1.0, None), Err(LeakRegulationError::BaseNotValid));
}

#[test]
fn neurons_of_an_area_set_point_are_regulated_from_the_start() {
    let area = LeakHomeostat::new(&defaults(), 0.1).unwrap();
    assert!(LeakHomeostatNeuron::new(&area).is_regulated());
    let mut per_neuron = defaults();
    per_neuron.set_point = LeakSetPoint::PerNeuron;
    let area = LeakHomeostat::new(&per_neuron, 0.1).unwrap();
    // A per neuron set point is measured first
    assert!(!LeakHomeostatNeuron::new(&area).is_regulated());
}

#[test]
fn leak_charge_is_exact_for_the_simple_cases() {
    assert_eq!(leak_charge(1.0, 0.0, 0.0, 5), 1.0);
    assert_eq!(leak_charge(1.0, 0.5, 0.0, 1), 0.5);
    assert_eq!(leak_charge(1.0, 0.5, 0.0, 0), 1.0);
    // A constant leak never takes a charge below 0, and does not touch a negative charge
    assert_eq!(leak_charge(1.0, 0.0, 0.4, 5), 0.0);
    assert_eq!(leak_charge(-1.0, 0.0, 0.4, 1), -1.0);
    assert_eq!(leak_charge(1.0, 0.0, 0.25, 2), 0.5);
}

#[test]
fn sizes_of_what_is_stored() {
    use core::mem::size_of;
    println!("LeakHomeostatNeuron {}", size_of::<LeakHomeostatNeuron>());
    println!("LeakHomeostat {}", size_of::<LeakHomeostat>());
    println!("LeakRegulation {}", size_of::<LeakRegulation>());
    println!("LeakHomeostatClock {}", size_of::<LeakHomeostatClock>());
    assert_eq!(size_of::<LeakHomeostatNeuron>(), 24);
    // Over its target of 64: the numbers that `exp` and rounding would otherwise have to work out
    // per burst are kept, and so are the checked bounds
    assert_eq!(size_of::<LeakRegulation>(), 68);
}
