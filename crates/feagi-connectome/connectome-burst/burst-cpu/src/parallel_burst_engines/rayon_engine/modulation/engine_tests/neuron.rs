//! Neuron threshold and excitability through real bursts. A modulator without duration acts in burst `b + 1` on driver fires of burst `b`.
//! The input is constant, so from burst 1 firing depends only on the factors.

use super::*;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use burst_basis::connectome_editing::ConnectomeEditCorticalAreaProperties;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;

/// What the target did in each burst, and whether the driver fired in it
struct Record {
    target: Vec<Vec<bool>>,
    driver: Vec<bool>,
}

/// A legacy target of `neurons` neurons that gets `input` in every burst, with a modulator of `kind` on it that follows a
/// driver firing in `driver_bursts`
fn modulated_target(
    kind: ModulatorKind,
    magnitude_percent: f32,
    input: f32,
    neurons: usize,
    increment_x: f32,
    driver_bursts: &[usize],
) -> (Rig, Area, Area) {
    let mut rig = Rig::new(1);
    let source = rig.add_power(input);
    let target = rig.add_legacy(
        Legacy {
            neurons,
            increment_x,
            ..Legacy::default()
        },
        None,
    );
    rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(driver_bursts, 1.0);
    let modulator = settings(kind, magnitude_percent, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let mut step = plan(vec![placement(modulator, driver, None)], vec![vec![0]], vec![]);
    step.areas = vec![(target, ModulatorListIndex::new(1))];
    rig.replace(step).unwrap();
    (rig, target, driver)
}

fn record(rig: &mut Rig, target: Area, driver: Area, bursts: usize) -> Record {
    let mut record = Record {
        target: Vec::new(),
        driver: Vec::new(),
    };
    for _ in 0..bursts {
        rig.run_burst();
        record.target.push(rig.fires(target));
        record.driver.push(rig.fires(driver)[0]);
    }
    record
}

impl Record {
    /// The fires of the target in every burst from the second on, by whether the driver fired in the burst before
    fn split_by_driver(&self) -> (Vec<&Vec<bool>>, Vec<&Vec<bool>>) {
        let (mut with, mut without) = (Vec::new(), Vec::new());
        for burst in 1..self.target.len() {
            if self.driver[burst - 1] {
                with.push(&self.target[burst]);
            } else {
                without.push(&self.target[burst]);
            }
        }
        (with, without)
    }
}

const DRIVER_BURSTS: [usize; 3] = [3, 4, 8];

/// Neurons with a threshold of 1 and 2 (it rises along x) get 1.2. Half the threshold, taken from the threshold with its
/// offset, lets both fire. Twice the threshold lets neither
#[test]
fn threshold_is_scaled_from_the_threshold_with_its_offset() {
    for (magnitude, expected_in_window) in [(-50.0, vec![true, true]), (100.0, vec![false, false])] {
        let (mut rig, target, driver) = modulated_target(ModulatorKind::FiringThreshold, magnitude, 1.2, 2, 1.0, &DRIVER_BURSTS);
        let record = record(&mut rig, target, driver, 12);
        let (with, without) = record.split_by_driver();
        assert_eq!(with.len(), 3, "the driver fired three times and each had a burst after it");
        assert!(
            with.iter().all(|fires| **fires == expected_in_window),
            "with a factor ({magnitude}%): {with:?}"
        );
        assert!(
            without.iter().all(|fires| **fires == vec![true, false]),
            "without it, only the first neuron fires: {without:?}"
        );
    }
}

/// Excitability down to 0 and back: nothing fires while the factor is 0, everything that is above its threshold fires
/// outside it
#[test]
fn excitability_goes_to_zero_and_back() {
    let (mut rig, target, driver) = modulated_target(ModulatorKind::FiringProbability, -100.0, 1.5, 2, 0.0, &DRIVER_BURSTS);
    let record = record(&mut rig, target, driver, 12);
    let (with, without) = record.split_by_driver();
    assert_eq!(with.len(), 3);
    assert!(with.iter().all(|fires| **fires == vec![false, false]), "{with:?}");
    assert!(without.iter().all(|fires| **fires == vec![true, true]), "{without:?}");
}

/// An area that lists only a leak modulator keeps its threshold and excitability as the old core does: a threshold below 0
/// is not raised to 0 by the limit of the factor
#[test]
fn an_area_with_only_a_leak_modulator_keeps_its_negative_threshold() {
    let run = |with_modulator: bool| {
        let mut rig = Rig::new(1);
        let source = rig.add_power(-0.5);
        let target = rig.add_legacy(
            Legacy {
                threshold: -1.0,
                ..Legacy::default()
            },
            None,
        );
        rig.connect(source, target, 1.0);
        let driver = rig.add_driver_that_fires_in(&DRIVER_BURSTS, 1.0);
        if with_modulator {
            let modulator = settings(ModulatorKind::Leak, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
            let mut step = plan(vec![placement(modulator, driver, None)], vec![vec![0]], vec![]);
            step.areas = vec![(target, ModulatorListIndex::new(1))];
            rig.replace(step).unwrap();
        }
        record(&mut rig, target, driver, 12).target
    };
    let (plain, with_leak_modulator) = (run(false), run(true));
    assert!(
        plain.iter().skip(1).all(|fires| *fires == vec![true]),
        "the plain area fires on its negative threshold: {plain:?}"
    );
    assert_eq!(plain, with_leak_modulator);
}

/// An edit of the properties of the area makes its scratch anew. The next burst still uses the factors, on the new value
#[test]
fn an_edit_of_the_properties_keeps_the_area_modulated() {
    // Factor 3 on a threshold of 1 needs more than the input of 2, and so does 4.5 after the edit to 1.5. Without the
    // factor the edit would let the area fire in the window: 1.5 is below 2
    let (mut rig, target, driver) = modulated_target(ModulatorKind::FiringThreshold, 200.0, 2.0, 1, 0.0, &DRIVER_BURSTS);
    let mut first = record(&mut rig, target, driver, 5);
    let element = rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(
        rig.engine
            .rayon_data
            .table_cortical
            .cortical_lookups
            .get(target)
            .unwrap()
            .model_cortical_quant_start,
    );
    let element = element.unwrap();
    let mut properties = NeuronModelEditableCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
        universal_properties: universal(1.0),
        cortical_properties: element.properties.clone(),
        cortical_variance: element.variance.clone(),
    };
    properties.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(1.5);
    rig.edit(
        ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: target,
            new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)),
        }
        .into(),
    )
    .unwrap();
    let second = record(&mut rig, target, driver, 8);
    first.target.extend(second.target);
    first.driver.extend(second.driver);
    let (with, without) = first.split_by_driver();
    assert_eq!(with.len(), 3);
    assert!(with.iter().all(|fires| **fires == vec![false]), "{with:?}");
    assert!(without.iter().all(|fires| **fires == vec![true]), "{without:?}");
}

/// The list taken away again: the area goes back to its own properties in the next burst, and nothing is worked out for it any more
#[test]
fn an_area_that_lost_its_list_uses_its_own_threshold() {
    let (mut rig, target, driver) = modulated_target(ModulatorKind::FiringThreshold, 100.0, 1.5, 1, 0.0, &[3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    // Threshold factor, threshold floor and chance
    let terms = |rig: &Rig| {
        let table = rig.engine.rayon_data.table_cortical.cortical_lookups.get(target).unwrap();
        let element = rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start);
        let scratch = &element.unwrap().scratch;
        (scratch.threshold_factor, scratch.threshold_floor.deref(), scratch.excitability)
    };
    for _ in 0..6 {
        rig.run_burst();
    }
    assert_eq!(terms(&rig), (2.0, 0.0, 1.0), "modulated while the driver fires");
    assert_eq!(
        rig.engine.rayon_data.phase_1_cortical_dynamics.cortical_indexes_dynamics.store(),
        &[target]
    );
    assert!(!rig.fires(target)[0], "the factor 2 keeps 1.5 under the threshold");
    // The same modulator, but no area lists it any more
    let modulator = settings(
        ModulatorKind::FiringThreshold,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::EVERY_FIRE,
    );
    rig.replace(plan(vec![placement(modulator, driver, Some(0))], vec![vec![0]], vec![]))
        .unwrap();
    assert_eq!(terms(&rig), (1.0, f32::NEG_INFINITY, 1.0));
    assert!(rig.engine.rayon_data.phase_1_cortical_dynamics.cortical_indexes_dynamics.is_empty());
    rig.run_burst();
    assert!(rig.fires(target)[0], "back to its own threshold of 1");
}

/// Modulators taken away while in effect: a negative threshold is below 0 again, and the chance is the area's own. An edit of that
/// chance then counts
#[test]
fn removed_modulators_give_back_the_floor_and_the_chance() {
    for (kind, percent, threshold, input) in [
        (ModulatorKind::FiringThreshold, 50.0, -1.0, -0.5),
        (ModulatorKind::FiringProbability, -100.0, 1.0, 1.5),
    ] {
        let mut rig = Rig::new(1);
        let source = rig.add_power(input);
        let target = rig.add_legacy(
            Legacy {
                threshold,
                ..Legacy::default()
            },
            None,
        );
        rig.connect(source, target, 1.0);
        let driver = rig.add_driver_fed_by_power();
        let modulator = settings(kind, percent, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
        let mut step = plan(vec![placement(modulator, driver, None)], vec![vec![0]], vec![]);
        step.areas = vec![(target, ModulatorListIndex::new(1))];
        rig.replace(step).unwrap();
        (0..4).for_each(|_| rig.run_burst());
        assert!(!rig.fires(target)[0], "{kind:?} in effect");
        rig.replace(plan(vec![placement(modulator, driver, Some(0))], vec![vec![0]], vec![]))
            .unwrap();
        rig.run_burst();
        assert!(rig.fires(target)[0], "{kind:?} taken away");

        let start = rig.engine.rayon_data.table_cortical.cortical_lookups.get(target).unwrap().model_cortical_quant_start;
        let element = rig.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.get(start).unwrap();
        let mut properties = NeuronModelEditableCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
            universal_properties: universal(1.0),
            cortical_properties: element.properties.clone(),
            cortical_variance: element.variance.clone(),
        };
        properties.cortical_properties.excitability = CorticalAreaNeuronPotential::new(0.0);
        rig.edit(
            ConnectomeEditCorticalAreaProperties {
                engine_cortical_index: target,
                new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)),
            }
            .into(),
        )
        .unwrap();
        rig.run_burst();
        assert!(!rig.fires(target)[0], "with an excitability of 0");
    }
}

/// A target with these properties that gets `input` in every burst and lists one modulator, whose driver fires in every burst from the second
/// on or never. Gives how often it fired over the bursts in which that shows
fn fires_of(
    properties: impl Fn(&mut NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>),
    input: f32,
    kind: ModulatorKind,
    percent: f32,
    is_active: bool,
    bursts: usize,
) -> usize {
    let mut rig = Rig::new(3);
    let source = rig.add_power(input);
    let target = rig.add_legacy(Legacy::default(), None);
    rig.connect(source, target, 1.0);
    let driver = if is_active {
        rig.add_driver_fed_by_power()
    } else {
        rig.add_legacy(Legacy::default(), None)
    };
    let table = rig
        .engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(target)
        .unwrap()
        .model_cortical_quant_start;
    properties(
        &mut rig
            .engine
            .rayon_data
            .cortical_model_data
            .feagi_legacy_32_bit
            .get_mut(table)
            .unwrap()
            .properties,
    );
    let modulator = settings(kind, percent, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let mut step = plan(vec![placement(modulator, driver, None)], vec![vec![0]], vec![]);
    step.areas = vec![(target, ModulatorListIndex::new(1))];
    rig.replace(step).unwrap();
    (0..3).for_each(|_| rig.run_burst());
    (0..bursts)
        .filter(|_| {
            rig.run_burst();
            rig.fires(target)[0]
        })
        .count()
}

/// The limit of a modulated threshold is 0, and it holds whenever a modulator of the threshold is listed, also while the factor is 1. The upper
/// limit above which a neuron can't fire isn't changed
#[test]
fn a_modulated_threshold_never_goes_below_zero_and_the_upper_limit_stays() {
    let threshold = |threshold: f32, limit: f32| {
        move |properties: &mut NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>| {
            properties.firing_threshold = CorticalAreaNeuronPotential::new(threshold);
            properties.firing_threshold_limit = CorticalAreaNeuronPotential::new(limit);
        }
    };
    use ModulatorKind::{FiringProbability, FiringThreshold};
    // -0.5 is above a threshold of -1, but not above 0
    assert_eq!(
        fires_of(threshold(-1.0, 0.0), -0.5, FiringProbability, 0.0, false, 10),
        10,
        "no modulator of the threshold"
    );
    assert_eq!(
        fires_of(threshold(-1.0, 0.0), -0.5, FiringThreshold, 50.0, false, 10),
        0,
        "listed, with a factor of 1"
    );
    assert_eq!(fires_of(threshold(-1.0, 0.0), -0.5, FiringThreshold, 50.0, true, 10), 0);
    // 3 is above the limit of 2, whatever the threshold is. 2 is not
    for (input, percent, fires) in [(3.0, -50.0, 0), (3.0, 100.0, 0), (2.0, -50.0, 10), (2.0, 90.0, 10), (2.0, 110.0, 0)] {
        assert_eq!(
            fires_of(threshold(1.0, 2.0), input, FiringThreshold, percent, true, 10),
            fires,
            "input {input}, {percent}%"
        );
    }
}

/// The share of fires follows the changed chance. From 0.999 on it always fires, as in the previous engine
#[test]
fn a_modulated_chance_is_the_share_of_fires() {
    let chance = |chance: f32| {
        move |properties: &mut NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>| {
            properties.excitability = CorticalAreaNeuronPotential::new(chance);
        }
    };
    const BURSTS: usize = 20_000;
    for (own, percent, expected) in [(0.5, 50.0, 0.75f64), (0.8, -75.0, 0.2), (0.3, 0.0, 0.3)] {
        let share = fires_of(chance(own), 1.0, ModulatorKind::FiringProbability, percent, true, BURSTS) as f64 / BURSTS as f64;
        let deviation = (expected * (1.0 - expected) / BURSTS as f64).sqrt();
        assert!(
            (share - expected).abs() < 3.0 * deviation,
            "{own} with {percent}%: {share}, expected {expected} within {deviation}"
        );
    }
    assert_eq!(
        fires_of(chance(0.6), 1.0, ModulatorKind::FiringProbability, 100.0, true, BURSTS),
        BURSTS,
        "above 1 is 1"
    );
    assert_eq!(
        fires_of(chance(0.3998), 1.0, ModulatorKind::FiringProbability, 150.0, true, BURSTS),
        BURSTS,
        "0.9995"
    );
    assert_eq!(fires_of(chance(0.9), 1.0, ModulatorKind::FiringProbability, -100.0, true, BURSTS), 0);
}
