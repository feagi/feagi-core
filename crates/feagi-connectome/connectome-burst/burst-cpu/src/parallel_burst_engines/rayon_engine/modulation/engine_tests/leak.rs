//! A constant, modulated and self-tuning leak, through real bursts
//!
//! Such an area leaks in phase 6, so that the level step and the homeostat of the same burst count for it. The tests run the
//! pure code of `leak_regulation` next to the engine and compare every burst bit for bit

use super::*;
use burst_basis::connectome_editing::ConnectomeEditCorticalAreaProperties;
use burst_basis::connectome_reshaping::ConnectomeReshapeStepLeakRegulationSet;
use connectome_basis::leak_regulation::{
    leak_charge, step_leak_homeostat, LeakHomeostat, LeakHomeostatNeuron, LeakHomeostatSettings, LeakRegulationIndex,
    LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use connectome_basis::modulation::NeuronModulationIndex;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;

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

fn set_leak(rig: &mut Rig, area: Area, constant_leak: f32, homeostat: Option<LeakHomeostatSettings>) -> Result<(), ConnectomeReshapeError<Fiq>> {
    let step = ConnectomeReshapeStepLeakRegulationSet {
        area,
        settings: Some(LeakRegulationSettings { constant_leak, homeostat }),
    };
    match rig.edit(step.into()) {
        Ok(_) => Ok(()),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        Err(other) => panic!("not a reshape error: {other:?}"),
    }
}

fn take_leak_away(rig: &mut Rig, area: Area) {
    let step = ConnectomeReshapeStepLeakRegulationSet { area, settings: None };
    rig.edit(step.into()).unwrap();
}

fn regulation_of(rig: &Rig, area: Area) -> LeakRegulationIndex<u16> {
    rig.engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap().leak_regulation
}

fn state(rig: &Rig, area: Area, neuron: usize) -> Option<(f32, f32)> {
    rig.engine.rayon_data.leak_regulation.neuron_state(area.quant_to_usize(), neuron)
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

/// Runs the settings of one trace through the engine: the neuron is driven as in the old tests (leak, add the input, fire at 1). It
/// has to fire as recorded, and to hold every bit of the pure code. That code is compared with the bits of the recording in the tests
/// of `feagi-connectome`, with the numbers of the platform it was recorded on
fn run_trace(settings: &LeakHomeostatSettings, base: f32, drive: f32, trace: &Trace) {
    let (mut rig, target) = driven_neuron(drive, base, 1.0);
    // Burst 0 puts the input of the first row into the neuron, with no leak settings yet, as the first row does
    rig.run_burst();
    set_leak(&mut rig, target, 0.0, Some(*settings)).unwrap();
    let reference = reference_with_two_factors(settings, base, 0.0, drive, |_| (1.0, 1.0), trace.rows.len());
    for (recorded, (fires, charge, average, leak)) in trace.rows.iter().zip(reference) {
        rig.run_burst();
        let at = format!("trace {} burst {}", trace.name, recorded.burst);
        assert_eq!(rig.fires(target)[0], recorded.fired, "fired, {at}");
        assert_eq!(fires, recorded.fired, "fired in the pure code, {at}");
        assert_eq!(rig.charge(target).to_bits(), charge.to_bits(), "charge, {at}");
        assert_eq!(state(&rig, target, 0).map(|(average, leak)| (average.to_bits(), leak.to_bits())), Some((average.to_bits(), leak.to_bits())), "{at}");
    }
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
        settings.update_every_n_bursts = s.update_every_n_bursts;
        settings.arm_bursts = s.arm_bursts;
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
    settings.leak_levels = trace.leak_levels;
    settings.counter_timeout_bursts = trace.counter_timeout_bursts;
    settings.rate_ema_tau_bursts = 20.0;
    run_trace(&settings, trace.base_leak, trace.drive, trace);
}

//endregion

//region Constant leak, and a modulator on a homeostat

/// A constant leak alone: every burst the neuron loses it once, never going below 0, and nothing is lost twice
#[test]
fn a_constant_leak_alone_takes_its_charge_once_per_burst() {
    let (mut rig, target) = driven_neuron(0.5, 0.0, 1.0e9);
    assert_eq!(regulation_of(&rig, target), LeakRegulationIndex::NONE);
    set_leak(&mut rig, target, 0.1, None).unwrap();
    assert_ne!(regulation_of(&rig, target), LeakRegulationIndex::NONE);
    assert_eq!(state(&rig, target, 0), None, "a constant leak has no homeostat");
    let mut expected = 0.0f32;
    for burst in 0..20 {
        rig.run_burst();
        expected = leak_charge(expected, 0.0, 0.1, 1) + 0.5;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "burst {burst}");
    }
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

/// A modulator of the leak on top of a homeostat and a constant leak: the modulator multiplies the share the homeostat gives
/// and the constant leak, in the burst its driver fires in (the level step runs before the consolidation, so the leak that
/// the fires of a burst cause already acts on that burst's step, as in the old core)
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
    let leak = ModulatorSettings::new(ModulatorKind::Leak, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
    let constant = ModulatorSettings::new(ModulatorKind::ConstantLeak, 200.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
    let mut step = plan(
        vec![placement(leak, driver, None), placement(constant, driver, None)],
        vec![subscription(1, 0), subscription(1, 1)],
        vec![],
    );
    step.neuron_areas = vec![(target, NeuronModulationIndex::new(1))];
    rig.replace(step).unwrap();

    let mut driver_fired = [false; 61];
    let mut rows = Vec::new();
    for burst in 1..=60 {
        rig.run_burst();
        driver_fired[burst] = rig.fires(driver)[0];
        let (average, leak) = state(&rig, target, 0).unwrap();
        rows.push((rig.fires(target)[0], rig.charge(target), average, leak));
    }
    assert!(driver_fired.iter().filter(|fired| **fired).count() == driver_bursts.len());
    // The factors of burst `b` are those of the driver's fire in `b` itself
    let expected = reference_with_two_factors(&settings, 0.1, 0.02, 0.35, |burst| if driver_fired[burst] { (2.0, 3.0) } else { (1.0, 1.0) }, 60);
    assert!(expected.iter().any(|row| row.0), "the neuron fires at times");
    for (burst, (got, want)) in rows.iter().zip(&expected).enumerate() {
        assert_eq!(got.0, want.0, "fired, burst {}", burst + 1);
        assert_eq!(got.1.to_bits(), want.1.to_bits(), "charge, burst {}", burst + 1);
        assert_eq!(got.2.to_bits(), want.2.to_bits(), "average, burst {}", burst + 1);
        assert_eq!(got.3.to_bits(), want.3.to_bits(), "leak, burst {}", burst + 1);
    }
}

/// The pure code next to the engine: what the neuron holds after each burst from the second on, with the factors of the share
/// and of the constant leak that each burst has
fn reference_with_two_factors(
    settings: &LeakHomeostatSettings,
    base: f32,
    constant: f32,
    drive: f32,
    factors_at: impl Fn(usize) -> (f32, f32),
    bursts: usize,
) -> Vec<(bool, f32, f32, f32)> {
    let area = LeakHomeostat::new(settings, base).unwrap();
    let mut neuron = LeakHomeostatNeuron::new(&area);
    let mut charge = drive;
    let mut rows = Vec::new();
    for burst in 1..=bursts {
        let fired = charge >= 1.0;
        if fired {
            charge = 0.0;
        }
        step_leak_homeostat(&area, &area.burst(burst as u64), &mut neuron, fired);
        let (share_factor, constant_factor) = factors_at(burst);
        let share = (neuron.leak() * share_factor).clamp(0.0, 1.0);
        let constant = (constant * constant_factor).max(0.0);
        charge = leak_charge(charge, share, constant, 1) + drive;
        rows.push((fired, charge, neuron.average(), neuron.leak()));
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
    let leak = ModulatorSettings::new(ModulatorKind::Leak, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
    // Only a list: an area with a modulator of the leak is regulated without any settings
    let mut step = plan(vec![placement(leak, driver, None)], vec![subscription(1, 0)], vec![]);
    step.neuron_areas = vec![(target, NeuronModulationIndex::new(1))];
    rig.replace(step).unwrap();
    assert_ne!(regulation_of(&rig, target), LeakRegulationIndex::NONE, "a modulator of the leak is enough");
    set_leak(&mut rig, target, 0.0, Some(settings)).unwrap();
    assert!(state(&rig, target, 0).is_some());
    for _ in 0..10 {
        rig.run_burst();
    }
    // The list goes: the settings stay
    let mut gone = plan(vec![placement(leak, driver, Some(0))], vec![subscription(1, 0)], vec![]);
    gone.neuron_areas = vec![];
    rig.replace(gone).unwrap();
    assert_ne!(regulation_of(&rig, target), LeakRegulationIndex::NONE, "its settings keep it regulated");
    let (average, _) = state(&rig, target, 0).unwrap();
    assert!(average >= 0.0);
    for _ in 0..5 {
        rig.run_burst();
    }
    // The settings go: no leak settings are left
    take_leak_away(&mut rig, target);
    assert_eq!(regulation_of(&rig, target), LeakRegulationIndex::NONE);
    assert_eq!(state(&rig, target, 0), None);
    let mut expected = rig.charge(target);
    for burst in 0..10 {
        rig.run_burst();
        // In phase 2 an accumulating neuron keeps its charge times what its leak leaves, then the input is added
        expected = expected * (1.0 - 0.1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "burst {burst} after the settings went");
    }
}

/// A regulated leak is exactly once per burst: not in both phases and not in neither, also when the area is regulated
/// from the start
#[test]
fn a_regulated_area_leaks_once_and_an_ordinary_one_leaks_in_phase_2() {
    // An ordinary one: V * (1 - leak) + input
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    let mut expected = 0.0f32;
    for burst in 0..10 {
        rig.run_burst();
        expected = expected * (1.0 - 0.1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "ordinary, burst {burst}");
    }
    // A regulated one with a constant leak of 0, set before any burst, leaks the same amount: the share, once
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    set_leak(&mut rig, target, 0.0, None).unwrap();
    let mut expected = 0.0f32;
    for burst in 0..10 {
        rig.run_burst();
        expected = leak_charge(expected, 0.1, 0.0, 1) + 0.3;
        assert_eq!(rig.charge(target).to_bits(), expected.to_bits(), "regulated, burst {burst}");
    }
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
    let (mut rig, target) = driven_neuron(0.45, 0.1, 1.0);
    set_leak(&mut rig, target, 0.0, Some(settings)).unwrap();
    for _ in 0..60 {
        rig.run_burst();
    }
    let (average, leak) = state(&rig, target, 0).unwrap();
    assert_ne!(leak.to_bits(), 0.1f32.to_bits(), "the homeostat moved the leak");
    assert!(average > 0.0, "and the neuron fired at times");

    let table = rig.engine.rayon_data.table_cortical.cortical_lookups.get(target).unwrap();
    let element = rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap();
    let mut properties = NeuronModelEditableCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
        universal_properties: universal(1.0),
        cortical_properties: element.properties.clone(),
        cortical_variance: element.variance.clone(),
    };
    // The same coefficient does nothing to the homeostat
    let edit = |properties: &NeuronModelEditableCorticalProperties<NMFeagiLegacyQuantStandard32Bit>| ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: target,
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
    };
    rig.edit(edit(&properties).into()).unwrap();
    assert_eq!(state(&rig, target, 0), Some((average, leak)));
    properties.cortical_properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.3);
    rig.edit(edit(&properties).into()).unwrap();
    let (average_after, leak_after) = state(&rig, target, 0).unwrap();
    assert_eq!(leak_after.to_bits(), 0.3f32.to_bits(), "the leak starts again from the new coefficient");
    assert_eq!(average_after.to_bits(), average.to_bits(), "the running average stays");
}

#[test]
fn leak_settings_that_are_refused_change_nothing() {
    let (mut rig, target) = driven_neuron(0.3, 0.1, 1.0e9);
    assert!(matches!(set_leak(&mut rig, target, -1.0, None), Err(ConnectomeReshapeError::LeakRegulationRefused(_))));
    let mut broken = defaults();
    broken.gain = -1.0;
    assert!(matches!(set_leak(&mut rig, target, 0.0, Some(broken)), Err(ConnectomeReshapeError::LeakRegulationRefused(_))));
    // An area of another neuron model, and one that does not exist
    let source = Area::quant_from_usize_unchecked(0);
    assert!(matches!(set_leak(&mut rig, source, 0.0, None), Err(ConnectomeReshapeError::LeakRegulationNeuronModelHasNone(_))));
    let missing = Area::quant_from_usize_unchecked(50);
    assert!(matches!(set_leak(&mut rig, missing, 0.0, None), Err(ConnectomeReshapeError::InvalidCorticalAreaIndex(_))));
    assert_eq!(regulation_of(&rig, target), LeakRegulationIndex::NONE);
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
            homeostat.arm_bursts = 20;
            homeostat.rate_ema_tau_bursts = 8.0;
            set_leak(&mut rig, target, 0.01, Some(homeostat)).unwrap();
            let leak = ModulatorSettings::new(ModulatorKind::Leak, 50.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
            let mut step = plan(vec![placement(leak, driver, None)], vec![subscription(1, 0)], vec![]);
            step.neuron_areas = vec![(target, NeuronModulationIndex::new(1))];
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
