#![cfg(feature = "std")]
//! The keys of `PUT cortical_area` for the constant leak, the leak that adjusts itself, and the hold of a sensor's last frame

use super::common;

use common::real_brain::{RealBrain, base_64, genome, unit_message};
use serde_json::{Value, json};

fn brain() -> (RealBrain, String) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), base_64(&layout.areas[1].0).as_str().to_string())
}

#[test]
fn leaks_are_set_and_cleared() {
    let (mut brain, area) = brain();
    // Its reply comes once the engine has taken everything from loading the genome
    brain.edit(&area, json!({"neuron_fire_threshold": 2.0})).unwrap();
    // The leak goes to the engine with the other properties of the area
    let steps = |brain: &mut RealBrain, body: Value| {
        brain.property_edits_sent();
        brain.edit(&area, body.clone()).unwrap_or_else(|error| panic!("{body}: {error}"));
        brain.property_edits_sent()
    };
    assert_eq!(steps(&mut brain, json!({"neuron_constant_leak": 40.0})), 1);
    assert_eq!(steps(&mut brain, json!({"neuron_constant_leak": 40.0})), 0);
    assert_eq!(steps(&mut brain, json!({"neuron_leak_homeostat": homeostat()})), 1);
    assert_eq!(steps(&mut brain, json!({"neuron_leak_homeostat": {"gain": 0.25}})), 0);
    assert_eq!(steps(&mut brain, json!({"neuron_leak_homeostat": null, "neuron_constant_leak": 0.0})), 1);
    for (body, refusal) in [
        (json!({"neuron_constant_leak": -0.5}), json!("InvalidInput")),
        // The old name is no name of the genome
        (
            json!({"rate_modulated_leak": {"enabled": true}}),
            json!({"FieldsNotSupported": "rate_modulated_leak"}),
        ),
        (
            json!({"sensory_hold_last_frame": true}),
            json!({"FieldsNotSupported": "sensory_hold_last_frame"}),
        ),
        (json!({"spike_train": true}), json!({"FieldsNotSupported": "spike_train"})),
    ] {
        assert_eq!(brain.edit(&area, body.clone()).unwrap_err(), refusal, "{body}");
    }
    brain.stop();
}

/// Every setting, each a number that 32 bits hold exactly
fn homeostat() -> Value {
    json!({
        "rule": "Proportional", "target": "Coefficient", "set_point": "Area", "silent_neurons": "OneSided",
        "target_firing_per_burst": 0.125, "rate_ema_tau_bursts": 50.0, "gain": 0.25, "min": 0.0625, "max": 0.5,
        "update_every_n_bursts": 1, "arm_bursts": 500, "arm_tau_bursts": null, "min_target_firing_per_burst": 0.0078125,
        "leak_levels": 2, "counter_timeout_bursts": 1,
    })
}

#[test]
fn the_leak_that_adjusts_itself_is_read_back_and_only_what_is_given_changes() {
    let (mut brain, area) = brain();
    let read = |brain: &mut RealBrain| brain.area_properties(&area).get("neuron_leak_homeostat").cloned();
    assert_eq!(read(&mut brain), None);

    // Without one, every setting has to be given
    for missing in ["rule", "gain", "min", "leak_levels"] {
        let mut settings = homeostat();
        settings.as_object_mut().unwrap().remove(missing);
        assert_eq!(
            brain.edit(&area, json!({"neuron_leak_homeostat": settings})).unwrap_err(),
            json!("InvalidInput"),
            "{missing}"
        );
    }
    assert_eq!(read(&mut brain), None);

    let mut expected = homeostat();
    brain
        .edit(&area, json!({"neuron_leak_homeostat": expected, "neuron_constant_leak": 1.5}))
        .unwrap();
    assert_eq!(read(&mut brain), Some(expected.clone()));
    assert_eq!(brain.area_properties(&area)["neuron_constant_leak"], 1.5);

    // As programs write whole numbers that they have read
    brain
        .edit(
            &area,
            json!({"neuron_leak_homeostat": {"gain": 0.75, "arm_tau_bursts": 8.0, "arm_bursts": 20.0}}),
        )
        .unwrap();
    (expected["gain"], expected["arm_tau_bursts"], expected["arm_bursts"]) = (json!(0.75), json!(8.0), json!(20));
    assert_eq!(read(&mut brain), Some(expected.clone()));
    brain.edit(&area, json!({"neuron_leak_homeostat": {"arm_tau_bursts": null}})).unwrap();
    expected["arm_tau_bursts"] = json!(null);
    assert_eq!(read(&mut brain), Some(expected.clone()));

    // The bounds of another target are of another unit
    for refused in [
        json!({"target": "Current"}),
        json!({"target": "Current", "max": 3.0}),
        json!({"max": 0.03125}),
        json!({"gain": -1.0}),
    ] {
        assert_eq!(
            brain.edit(&area, json!({"neuron_leak_homeostat": refused})).unwrap_err(),
            json!("InvalidInput"),
            "{refused}"
        );
        assert_eq!(read(&mut brain), Some(expected.clone()), "{refused}");
    }
    brain
        .edit(&area, json!({"neuron_leak_homeostat": {"target": "Current", "min": 1.0, "max": 3.0}}))
        .unwrap();
    (expected["target"], expected["min"], expected["max"]) = (json!("Current"), json!(1.0), json!(3.0));
    assert_eq!(read(&mut brain), Some(expected));

    brain.edit(&area, json!({"neuron_leak_homeostat": null})).unwrap();
    assert_eq!(read(&mut brain), None);
    assert_eq!(brain.area_properties(&area)["neuron_constant_leak"], 1.5);
    brain.stop();
}

#[test]
fn a_sensor_area_holds_its_last_frame_as_asked() {
    let (mut brain, _) = brain();
    let made = brain.create_unit(unit_message("iinf", "IPU", 1, &[(0, 1)])).unwrap();
    let sensor = made["cortical_id"].as_str().unwrap().to_string();
    let now = brain.area_properties(&sensor)["sensory_hold_last_frame"].as_bool().unwrap();
    brain.edit(&sensor, json!({"sensory_hold_last_frame": !now})).unwrap();
    assert_eq!(brain.area_properties(&sensor)["sensory_hold_last_frame"], json!(!now));
    brain.stop();
}

#[test]
fn a_sensor_of_changes_can_not_be_set_to_hold() {
    let (mut brain, _) = brain();
    // Bit 8 of the config asks for changes
    let made = brain.create_unit(unit_message("iinf", "IPU", 1, &[(0, 1 | 1 << 8)])).unwrap();
    let sensor = made["cortical_id"].as_str().unwrap().to_string();
    assert_eq!(brain.area_properties(&sensor)["sensory_hold_last_frame"], json!(false));
    assert_eq!(
        brain.edit(&sensor, json!({"sensory_hold_last_frame": true})).unwrap_err(),
        json!({"FieldsNotSupported": "sensory_hold_last_frame"})
    );
    brain.edit(&sensor, json!({"sensory_hold_last_frame": false})).unwrap();
    assert_eq!(brain.area_properties(&sensor)["sensory_hold_last_frame"], json!(false));
    brain.stop();
}
