#![cfg(feature = "std")]
//! The keys of `PUT cortical_area` that came from the old interface: the constant and the self regulating leak, and the hold of a
//! sensor's last frame

mod common;

use common::real_brain::{base_64, genome, unit_message, RealBrain};
use serde_json::{json, Value};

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
    assert_eq!(steps(&mut brain, json!({"rate_modulated_leak": {"enabled": true, "gain": 0.3}})), 1);
    assert_eq!(steps(&mut brain, json!({"rate_modulated_leak": {"gain": 0.3}})), 0);
    assert_eq!(steps(&mut brain, json!({"rate_modulated_leak": null, "neuron_constant_leak": 0.0})), 1);
    for (body, refusal) in [
        (json!({"neuron_constant_leak": -0.5}), json!("InvalidInput")),
        (
            json!({"rate_modulated_leak": {"enabled": true, "update_rule": "other"}}),
            json!("InvalidInput"),
        ),
        (
            json!({"rate_modulated_leak": {"enabled": true, "arm_epoch": 2}}),
            json!({"FieldsNotSupported": "rate_modulated_leak.arm_epoch"}),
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
