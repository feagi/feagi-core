//! Constant, modulated and self-tuning leak through real bursts, compared bit for bit with the `leak_regulation` code.

use super::*;
use burst_basis::connectome_editing::ConnectomeEditCorticalAreaProperties;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::parallel_burst_engines::rayon_engine::leak_regulation_tests::{leak_edit, neuron_state};
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::{
    homeostat_burst, leak_charge, leak_homeostat, new_leak_state, step_leak_homeostat,
};
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;

fn defaults() -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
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
        update_every_n_bursts: 1.0,
        arm_bursts: 500.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.001,
        leak_levels: 2.0,
        counter_timeout_bursts: 1.0,
    }
}

fn set_leak(rig: &mut Rig, area: Area, constant_leak: f32, homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>) -> Result<(), ConnectomeEditError<Fiq>> {
    let edit = leak_edit(&rig.engine.rayon_data, area, constant_leak, homeostat);
    rig.edit(edit.into()).map(|_| ())
}

fn take_leak_away(rig: &mut Rig, area: Area) {
    set_leak(rig, area, 0.0, None).unwrap();
}

/// If the area leaks more than a fixed share, as of the burst before
fn is_regulated(rig: &Rig, area: Area) -> bool {
    let table = rig.engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap();
    rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap().scratch.leak.is_some()
}

fn state(rig: &Rig, area: Area, neuron: usize) -> Option<(f32, f32)> {
    neuron_state(&rig.engine.rayon_data, area, neuron)
}

fn bits(state: (f32, f32)) -> (u32, u32) {
    (state.0.to_bits(), state.1.to_bits())
}

/// One accumulating neuron that gets `drive` in every burst and fires at 1, with the leak share `base`. The input of burst 0
/// is added before anything is set, so the first leak the engine applies in phase 6 is the one of burst 1
fn driven_neuron(drive: f32, base: f32, threshold: f32) -> (Rig, Area) {
    let mut rig = Rig::new(1);
    let source = rig.add_power(drive);
    let target = rig.add_legacy(
        Legacy {
            threshold,
            leak: base,
            accumulating: true,
            ..Legacy::default()
        },
        None,
    );
    rig.connect(source, target, 1.0);
    (rig, target)
}

//region Recordings of the old core

#[derive(serde::Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

#[derive(serde::Deserialize)]
struct Trace {
    name: String,
    #[serde(default)]
    settings: Option<TraceSettings>,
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

#[derive(serde::Deserialize)]
struct TraceSettings {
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

#[derive(serde::Deserialize)]
struct Row {
    burst: u64,
    fired: bool,
}

fn load(name: &str) -> Golden {
    let path = format!("{}/../../tests/data/{name}-golden-traces.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Runs one trace's settings through the engine; it must fire as recorded and match the pure code bit for bit.
fn run_trace(settings: &LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>, base: f32, drive: f32, trace: &Trace) {
    let (mut rig, target) = driven_neuron(drive, base, 1.0);
    // Burst 0 puts the input of the first row into the neuron, with no leak settings yet, as the first row does
    rig.run_burst();
    set_leak(&mut rig, target, 0.0, Some(*settings)).unwrap();
    let reference = reference_with_two_factors(settings, base, 0.0, drive, |_| (1.0, 1.0), trace.rows.len());
    // The engine's state takes a burst in before the next one, so it is that of the burst before
    let mut held = (0.0, leak_homeostat(settings, base).unwrap().base);
    for (recorded, (fires, charge, average, leak)) in trace.rows.iter().zip(reference) {
        rig.run_burst();
        let at = format!("trace {} burst {}", trace.name, recorded.burst);
        assert_eq!(rig.fires(target)[0], recorded.fired, "fired, {at}");
        assert_eq!(fires, recorded.fired, "fired in the pure code, {at}");
        assert_eq!(rig.charge(target).to_bits(), charge.to_bits(), "charge, {at}");
        assert_eq!(state(&rig, target, 0).map(bits), Some(bits(held)), "state of the burst before, {at}");
        held = (average, leak);
    }
    rig.run_burst();
    assert_eq!(state(&rig, target, 0).map(bits), Some(bits(held)), "state of the last burst, trace {}", trace.name);
}

#[test]
fn the_recorded_leaks_come_out_through_real_bursts() {
    let golden = load("self-tuning-leak");
    assert_eq!(golden.traces.len(), 4);
    for trace in &golden.traces {
        let s = trace.settings.as_ref().unwrap();
        let mut settings = defaults();
        settings.target_firing_per_burst = s.target_firing_per_burst;
        settings.rate_ema_tau_bursts = s.rate_ema_tau_bursts;
        settings.gain = s.gain;
        settings.min = s.leak_min;
        settings.max = s.leak_max;
        settings.update_every_n_bursts = s.update_every_n_bursts as f32;
        settings.arm_bursts = s.arm_bursts as f32;
        settings.arm_tau_bursts = Some(s.arm_tau_bursts);
        settings.set_point = match s.target_mode.as_str() {
            "area" => LeakSetPoint::Area,
            "per_neuron" => LeakSetPoint::PerNeuron,
            other => panic!("{other}"),
        };
        run_trace(&settings, s.base_leak, s.drive, trace);
    }

    let golden = load("self-tuning-leak-counter");
    assert_eq!(golden.traces.len(), 1);
    let trace = &golden.traces[0];
    let mut settings = defaults();
    settings.rule = LeakRule::Counter;
    settings.min = trace.leak_min;
    settings.max = trace.leak_max;
    settings.leak_levels = trace.leak_levels as f32;
    settings.counter_timeout_bursts = trace.counter_timeout_bursts as f32;
    settings.rate_ema_tau_bursts = 20.0;
    run_trace(&settings, trace.base_leak, trace.drive, trace);
}

//endregion

//region Constant leak, and a modulator on a homeostat

/// A constant leak alone: every burst the neuron loses it once, never going below 0, and nothing is lost twice
#[test]
fn a_constant_leak_alone_takes_its_charge_once_per_burst() {
    let (mut rig, target) = driven_neuron(0.5, 0.0, 1.0e9);
    assert!(!is_regulated(&rig, target));
    set_leak(&mut rig, target, 0.1, None).unwrap();
    assert_eq!(state(&rig, target, 0), None, "a constant leak has no homeostat");
    let mut expected = 0.0f32;
    for burst in 0..20 {
        rig.run_burst();
        expected = leak_charge(expected, 0.0, 0.1, 1) + 0.5;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "burst {burst}");
    }
    assert!(is_regulated(&rig, target));
    // A share leak and a constant one together
    let (mut rig, target) = driven_neuron(0.5, 0.2, 1.0e9);
    set_leak(&mut rig, target, 0.05, None).unwrap();
    let mut expected = 0.0f32;
    for burst in 0..20 {
        rig.run_burst();
        expected = leak_charge(expected, 0.2, 0.05, 1) + 0.5;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "burst {burst}");
    }
}

/// A leak modulator multiplies homeostat share and constant leak in the burst after its driver fires (intentionally later than the old core).
#[test]
fn a_leak_modulator_on_a_homeostat_multiplies_the_leak_of_the_burst_after_its_driver() {
    let mut settings = defaults();
    settings.target_firing_per_burst = 0.2;
    settings.rate_ema_tau_bursts = 10.0;
    let driver_bursts = [5usize, 6, 20, 21, 22, 40];
    let (mut rig, target) = driven_neuron(0.35, 0.1, 1.0);
    let driver = rig.add_driver_that_fires_in(&driver_bursts, 1.0);
    rig.run_burst();
    set_leak(&mut rig, target, 0.02, Some(settings)).unwrap();
    // The leak doubles (+100%) and the constant leak triples (+200%) while the driver fires; the constant leak has its own modulator
    let leak = ModulatorSettings::new(ModulatorKind::Leak, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
    let constant = ModulatorSettings::new(ModulatorKind::ConstantLeak, 200.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
    let mut step = plan(
        vec![placement(leak, driver, None), placement(constant, driver, None)],
        vec![vec![0, 1]],
        vec![],
    );
    step.areas = vec![(target, ModulatorListIndex::new(1))];
    rig.replace(step).unwrap();

    let mut driver_fired = [false; 61];
    let mut rows = Vec::new();
    for burst in 1..=60 {
        rig.run_burst();
        driver_fired[burst] = rig.fires(driver)[0];
        // The state read now is that of the burst before
        let (average, leak) = state(&rig, target, 0).unwrap();
        rows.push((rig.fires(target)[0], rig.charge(target), average, leak));
    }
    assert!(driver_fired.iter().filter(|fired| **fired).count() == driver_bursts.len());
    // The factors of burst `b` are those of the driver's fire in `b - 1`
    let expected = reference_with_two_factors(&settings, 0.1, 0.02, 0.35, |burst| if driver_fired[burst - 1] { (2.0, 3.0) } else { (1.0, 1.0) }, 60);
    assert!(expected.iter().any(|row| row.0), "the neuron fires at times");
    for (burst, (got, want)) in rows.iter().zip(&expected).enumerate() {
        assert_eq!(got.0, want.0, "fired, burst {}", burst + 1);
        assert_eq!(got.1.to_bits(), want.1.to_bits(), "charge, burst {}", burst + 1);
        if let Some(before) = burst.checked_sub(1) {
            assert_eq!(got.2.to_bits(), expected[before].2.to_bits(), "average, burst {burst}");
            assert_eq!(got.3.to_bits(), expected[before].3.to_bits(), "leak, burst {burst}");
        }
    }
}

/// The pure code next to the engine: what the neuron holds after each burst from the second on, with the factors of the share
/// and of the constant leak that each burst has
fn reference_with_two_factors(
    settings: &LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>,
    base: f32,
    constant: f32,
    drive: f32,
    factors_at: impl Fn(usize) -> (f32, f32),
    bursts: usize,
) -> Vec<(bool, f32, f32, f32)> {
    let area = leak_homeostat(settings, base).unwrap();
    let mut neuron = new_leak_state::<NMFeagiLegacyQuantStandard32Bit>(&area);
    let mut charge = drive;
    let mut rows = Vec::new();
    for burst in 1..=bursts {
        let fired = charge >= 1.0;
        if fired {
            charge = 0.0;
        }
        let leak = step_leak_homeostat(&area, &homeostat_burst(&area, burst as u64), &mut neuron, fired);
        let (share_factor, constant_factor) = factors_at(burst);
        let share = (leak * share_factor).clamp(0.0, 1.0);
        let constant = (constant * constant_factor).max(0.0);
        charge = leak_charge(charge, share, constant, 1) + drive;
        rows.push((fired, charge, neuron.average.deref(), leak));
    }
    rows
}

/// Taking each away again: the list, then the settings. After the settings are gone the area leaks in phase 2 again, once
#[test]
fn taking_each_leak_away_again_gives_the_area_back_to_phase_2() {
    let mut settings = defaults();
    settings.rate_ema_tau_bursts = 10.0;
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    let driver = rig.add_driver_that_fires_in(&[3], 1.0);
    let leak = ModulatorSettings::new(ModulatorKind::Leak, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
    // Only a list: an area with a modulator of the leak is regulated without any settings
    let mut step = plan(vec![placement(leak, driver, None)], vec![vec![0]], vec![]);
    step.areas = vec![(target, ModulatorListIndex::new(1))];
    rig.replace(step).unwrap();
    rig.run_burst();
    assert!(is_regulated(&rig, target), "a modulator of the leak is enough");
    set_leak(&mut rig, target, 0.0, Some(settings)).unwrap();
    assert!(state(&rig, target, 0).is_some());
    for _ in 0..10 {
        rig.run_burst();
    }
    // The list goes: the settings stay
    let mut gone = plan(vec![placement(leak, driver, Some(0))], vec![vec![0]], vec![]);
    gone.areas = vec![];
    rig.replace(gone).unwrap();
    assert!(is_regulated(&rig, target), "its settings keep it regulated");
    let (average, _) = state(&rig, target, 0).unwrap();
    assert!(average >= 0.0);
    for _ in 0..5 {
        rig.run_burst();
    }
    // The settings go: no leak settings are left
    take_leak_away(&mut rig, target);
    assert!(!is_regulated(&rig, target));
    assert_eq!(state(&rig, target, 0), None);
    let mut expected = rig.charge(target);
    for burst in 0..10 {
        rig.run_burst();
        // In phase 2 an accumulating neuron keeps its charge times what its leak leaves, then the input is added
        expected = expected * (1.0 - 0.1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "burst {burst} after the settings went");
    }
}

/// A leak is exactly once per burst, with a homeostat or without
#[test]
fn a_regulated_area_and_an_ordinary_one_leak_once_per_burst() {
    // An ordinary one: V * (1 - leak) + input
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    let mut expected = 0.0f32;
    for burst in 0..10 {
        rig.run_burst();
        expected = expected * (1.0 - 0.1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "ordinary, burst {burst}");
    }
    // A homeostat that never moves its leak, set before any burst: the share, once
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    let mut settings = defaults();
    settings.gain = 0.0;
    set_leak(&mut rig, target, 0.0, Some(settings)).unwrap();
    let mut expected = 0.0f32;
    for burst in 0..10 {
        rig.run_burst();
        expected = leak_charge(expected, 0.1, 0.0, 1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "regulated, burst {burst}");
    }
    assert!(is_regulated(&rig, target));
}

//endregion

//region Edits

/// An edit of the leak coefficient of a regulated area restarts the leak of its homeostat from the new one and keeps the
/// running averages
#[test]
fn a_new_leak_coefficient_restarts_the_homeostat_and_keeps_the_averages() {
    let mut settings = defaults();
    settings.target_firing_per_burst = 0.5;
    settings.rate_ema_tau_bursts = 10.0;
    // Two alike, of which one gets the edits
    let [mut edited, mut left] = [(); 2].map(|()| {
        let (mut rig, target) = driven_neuron(0.45, 0.1, 1.0);
        set_leak(&mut rig, target, 0.0, Some(settings)).unwrap();
        for _ in 0..60 {
            rig.run_burst();
        }
        (rig, target)
    });
    let (average, leak) = state(&edited.0, edited.1, 0).unwrap();
    assert_ne!(leak.to_bits(), 0.1f32.to_bits(), "the homeostat moved the leak");
    assert!(average > 0.0, "and the neuron fired at times");

    let properties_of = |rig: &Rig, target: Area| {
        let table = rig.engine.rayon_data.table_cortical.cortical_lookups.get(target).unwrap();
        let element = rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap();
        NeuronModelEditableCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
            universal_properties: universal(1.0),
            cortical_properties: element.properties.clone(),
            cortical_variance: element.variance.clone(),
        }
    };
    let edit = |target: Area, properties: &NeuronModelEditableCorticalProperties<NMFeagiLegacyQuantStandard32Bit>| ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: target,
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
    };
    // The same coefficient does nothing to the homeostat
    let mut properties = properties_of(&edited.0, edited.1);
    edited.0.edit(edit(edited.1, &properties).into()).unwrap();
    edited.0.run_burst();
    left.0.run_burst();
    assert_eq!(state(&edited.0, edited.1, 0).map(bits), state(&left.0, left.1, 0).map(bits));
    // A new one restarts the leak with the next burst, after the state has taken in the burst before
    properties.cortical_properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.3);
    edited.0.edit(edit(edited.1, &properties).into()).unwrap();
    edited.0.run_burst();
    left.0.run_burst();
    let (average_after, leak_after) = state(&edited.0, edited.1, 0).unwrap();
    assert_eq!(leak_after.to_bits(), 0.3f32.to_bits(), "the leak starts again from the new coefficient");
    assert_eq!(average_after.to_bits(), state(&left.0, left.1, 0).unwrap().0.to_bits(), "the running average stays");
}

#[test]
fn leak_settings_that_are_refused_change_nothing() {
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    let refused = |result: Result<(), ConnectomeEditError<Fiq>>| matches!(result, Err(ConnectomeEditError::GeneralEngineFailure(_, false)));
    assert!(refused(set_leak(&mut rig, target, -1.0, None)));
    let mut broken = defaults();
    broken.gain = -1.0;
    assert!(refused(set_leak(&mut rig, target, 0.0, Some(broken))));
    assert!(!is_regulated(&rig, target));
    assert_eq!(state(&rig, target, 0), None);
}

//endregion

//region Threads

/// The same regulated areas on 1, 2 and 8 threads: every fire and every bit of every homeostat is the same
#[test]
fn threads_do_not_change_a_single_bit_of_a_regulated_area() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut rig = Rig::new(7);
            let source = rig.add_power(0.45);
            let neurons = 40;
            let target = rig.add_legacy(
                Legacy {
                    neurons,
                    threshold: 0.6,
                    increment_x: 0.03,
                    accumulating: true,
                    leak: 0.1,
                    ..Legacy::default()
                },
                None,
            );
            rig.connect(source, target, 1.0);
            let driver = rig.add_driver_that_fires_in(&[10, 11, 30], 1.0);
            let mut homeostat = defaults();
            homeostat.set_point = LeakSetPoint::PerNeuron;
            homeostat.arm_bursts = 20.0;
            homeostat.rate_ema_tau_bursts = 8.0;
            set_leak(&mut rig, target, 0.01, Some(homeostat)).unwrap();
            let leak = ModulatorSettings::new(ModulatorKind::Leak, 50.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
            let mut step = plan(vec![placement(leak, driver, None)], vec![vec![0]], vec![]);
            step.areas = vec![(target, ModulatorListIndex::new(1))];
            rig.replace(step).unwrap();
            let mut trace = Vec::new();
            for _ in 0..80 {
                rig.run_burst();
                let fires: Vec<bool> = rig.fires(target);
                let states: Vec<(u32, u32)> = (0..neurons).map(|n| state(&rig, target, n).map(|(a, l)| (a.to_bits(), l.to_bits())).unwrap()).collect();
                trace.push((fires, states));
            }
            trace
        })
    };
    let one = run(1);
    let fired: usize = one.iter().map(|(fires, _)| fires.iter().filter(|fired| **fired).count()).sum();
    assert!(fired > 50, "the circuit does something: {fired} fires");
    assert_eq!(one, run(2));
    assert_eq!(one, run(8));
}

//endregion
