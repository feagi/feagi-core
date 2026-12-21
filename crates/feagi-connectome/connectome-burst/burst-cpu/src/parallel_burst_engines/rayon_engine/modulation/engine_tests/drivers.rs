//! What a modulator watches: areas of any size and kind, an area that takes the slot of another, and nothing at all

use super::super::super::combined_tests;
use super::super::super::plastic_synapses_tests::{add_area as add_input_area, fire, new_engine, run_burst};
use super::*;
use burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaRemove;

fn reward(timing: ModulatorTiming) -> ModulatorSettings {
    settings(ModulatorKind::Reward, 100.0, ModulatorStrength::Fixed, timing)
}

const LONG: ModulatorTiming = ModulatorTiming { duration_bursts: 10, pause_bursts: 2 };

fn without_driver(settings: ModulatorSettings, previous: Option<u16>) -> Placement {
    ModulatorPlacement { settings, driver: None, previous: previous.map(ModulatorIndex::new) }
}

/// Every size around a word of 32 neurons, and one that is looked through in several tasks. Neurons fire one by one, the last one in a word
/// that is only partly filled too, and nothing of the areas next to the driver counts
#[test]
fn a_driver_of_any_size_starts_the_effect_with_any_of_its_neurons() {
    for neurons in [1, 31, 32, 33, 64, 100_000, 300_000] {
        let mut rig = Rig::new(1);
        let before = rig.add_legacy(Legacy { neurons: 5, ..Legacy::default() }, None);
        let driver = rig.add_legacy(Legacy { neurons, ..Legacy::default() }, None);
        let after = rig.add_legacy(Legacy { neurons: 5, ..Legacy::default() }, None);
        rig.replace(plan(vec![placement(reward(ModulatorTiming::EVERY_FIRE), driver, None)], vec![], vec![])).unwrap();
        let mut places = vec![0, neurons / 2, neurons - 1];
        // The two ends of the first task, and one in each of the others
        places.extend([31, 32, 32_768, 131_071, 131_072, 262_143, 262_144].into_iter().filter(|place| *place < neurons));
        for place in places {
            rig.make_fire(driver, place);
            rig.run_burst();
            assert_eq!(rig.signal(0), 1.0, "neuron {place} of {neurons}");
            assert_eq!(rig.first_fired(driver), Some(place));
            (0..5).for_each(|neuron| rig.make_fire(before, neuron));
            (0..5).for_each(|neuron| rig.make_fire(after, neuron));
            rig.run_burst();
            assert_eq!(rig.signal(0), 0.0, "silent, {neurons} neurons");
        }
        // The first of several
        rig.make_fire(driver, neurons - 1);
        rig.make_fire(driver, neurons / 2);
        rig.run_burst();
        assert_eq!(rig.first_fired(driver), Some(neurons / 2));
    }
}

impl Rig {
    fn first_fired(&self, area: Area) -> Option<usize> {
        let data = &self.engine.rayon_data;
        let table = data.table_cortical.cortical_lookups.get(area).unwrap();
        data.firing.first_fired(table.first_group, table.number_neurons())
    }

    fn remove(&mut self, area: Area) -> Result<(), ConnectomeReshapeError<Fiq>> {
        match self.edit(ConnectomeReshapeStepCorticalAreaRemove { area }.into()) {
            Ok(_) => Ok(()),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            Err(other) => panic!("not a reshape error: {other:?}"),
        }
    }
}

/// The neurons of a memory area are made while the brain runs. As a driver it is like any other
#[test]
fn a_memory_area_can_be_the_driver() {
    let mut engine = new_engine();
    let source = add_input_area(&mut engine, 3, 1.0);
    let memory = combined_tests::add_memory(&mut engine, source);
    let of_memory = combined_tests::modulator(memory, ModulatorKind::Reward, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let rewarded = combined_tests::connect(&mut engine, (source, 3), (source, 3));
    combined_tests::modulate(&mut engine, vec![(of_memory, rewarded)], None);
    let mut effects = 0;
    for burst in 0..30 {
        if burst % 4 == 1 {
            fire(&mut engine, &source, burst % 3);
        }
        run_burst(&mut engine);
        let is_firing = !combined_tests::fired(&engine, memory).is_empty();
        assert_eq!(engine.rayon_data.modulation.signals()[0].signal == 1.0, is_firing, "burst {burst}");
        effects += usize::from(is_firing);
    }
    assert!(effects > 3, "{effects}");
}

/// The engine refuses to remove an area that is watched. Once nothing watches it, it goes, and the next area takes its slot. The modulator
/// that lost it stays silent, whatever the new area does
#[test]
fn a_new_area_in_the_slot_of_a_driver_that_is_gone_starts_nothing() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(Legacy { threshold: 1.0e9, ..Legacy::default() }, None);
    let gated = rig.connect(source, target, 1.0);
    let driver = rig.add_legacy(Legacy { neurons: 3, ..Legacy::default() }, None);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, LONG);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(gated, 1)])).unwrap();
    rig.make_fire(driver, 1);
    rig.run_burst();
    rig.run_burst();
    assert_eq!((rig.signal(0), rig.charge(target)), (1.0, 0.5), "in the middle of the effect");
    let before = rig.fingerprint();
    assert!(matches!(rig.remove(driver), Err(ConnectomeReshapeError::RemoveAreaDrivesModulator(_))));
    assert_eq!(rig.fingerprint(), before);

    // Without its driver the effect ends at once, and the gate is closed from the next burst on
    rig.replace(plan(vec![without_driver(gate, Some(0))], vec![vec![0]], vec![(gated, 1)])).unwrap();
    assert_eq!(rig.signal(0), 0.0);
    rig.remove(driver).unwrap();
    let newcomer = rig.add_legacy(Legacy { neurons: 3, ..Legacy::default() }, None);
    assert_eq!(newcomer, driver, "it took the slot");
    for _ in 0..15 {
        rig.make_fire(newcomer, 0);
        rig.run_burst();
        assert_eq!((rig.signal(0), rig.charge(target)), (0.0, 0.0));
    }

    // Given a driver, it works again, and starts with no effect running
    rig.replace(plan(vec![placement(gate, newcomer, Some(0))], vec![vec![0]], vec![(gated, 1)])).unwrap();
    rig.run_burst();
    assert_eq!(rig.signal(0), 0.0);
    rig.make_fire(newcomer, 2);
    rig.run_burst();
    assert_eq!(rig.signal(0), 1.0);
}

/// An effect is about what the driver did, so it doesn't go over to another one. With the same driver it goes on, also if the settings changed
#[test]
fn an_effect_ends_when_the_driver_changes_and_goes_on_when_it_does_not() {
    let start = || {
        let mut rig = Rig::new(1);
        let (driver, other) = (rig.add_legacy(Legacy::default(), None), rig.add_legacy(Legacy::default(), None));
        rig.replace(plan(vec![placement(reward(LONG), driver, None)], vec![], vec![])).unwrap();
        rig.make_fire(driver, 0);
        rig.run_burst();
        assert_eq!(rig.signal(0), 1.0);
        (rig, driver, other)
    };
    let half = settings(ModulatorKind::Reward, 50.0, ModulatorStrength::Fixed, LONG);
    let (mut rig, driver, _) = start();
    rig.replace(plan(vec![placement(half, driver, Some(0))], vec![], vec![])).unwrap();
    assert_eq!(rig.signal(0), 1.0, "what the next burst reads was worked out before the edit");
    let signals: Vec<f32> = (0..11).map(|_| { rig.run_burst(); rig.signal(0) }).collect();
    assert_eq!(signals, [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0], "the 9 bursts that were left");

    let (mut rig, _, other) = start();
    rig.replace(plan(vec![placement(reward(LONG), other, Some(0))], vec![], vec![])).unwrap();
    assert_eq!(rig.signal(0), 0.0);
    rig.run_burst();
    assert_eq!(rig.signal(0), 0.0);

    // One that is new starts silent, even if it watches the same area
    let (mut rig, driver, _) = start();
    rig.replace(plan(vec![placement(reward(LONG), driver, None)], vec![], vec![])).unwrap();
    assert_eq!(rig.signal(0), 0.0);
}
