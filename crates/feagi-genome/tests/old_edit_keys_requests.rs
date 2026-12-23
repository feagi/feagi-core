#![cfg(feature = "std")]
//! The keys of the old interface that `PUT cortical_area` takes: other spellings, the constant and the self regulating leak, and the
//! hold of a sensor's last frame

mod common;

use common::real_brain::{base_64, genome, unit_message, RealBrain};
use serde_json::{json, Value};

fn brain() -> (RealBrain, String) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), base_64(&layout.areas[1].0).as_str().to_string())
}

#[test]
fn old_spellings_change_what_their_keys_do() {
    let (mut brain, area) = brain();
    let spellings: [(&str, Value, &str, Value); 16] = [
        ("name", json!("Renamed"), "cortical_name", json!("Renamed")),
        ("position", json!({"x": 1, "y": 2, "z": 3}), "coordinates_3d", json!([1, 2, 3])),
        ("coordinates", json!([4, 5, 6]), "coordinates_3d", json!([4, 5, 6])),
        ("coordinate_2d", json!({"x": 7, "y": 8}), "coordinates_2d", json!([7, 8])),
        ("firing_threshold", json!(3.0), "neuron_fire_threshold", json!(3.0)),
        ("firing_threshold_limit", json!(9.0), "neuron_firing_threshold_limit", json!(9.0)),
        (
            "firing_threshold_increment",
            json!(0.5),
            "neuron_fire_threshold_increment",
            json!([0.5, 0.5, 0.5]),
        ),
        (
            "firing_threshold_increment_y",
            json!(1.0),
            "neuron_fire_threshold_increment",
            json!([0.5, 1.0, 0.5]),
        ),
        ("refrac", json!(2), "neuron_refractory_period", json!(2)),
        ("leak", json!(0.25), "neuron_leak_coefficient", json!(0.25)),
        ("snooze_length", json!(4), "neuron_snooze_period", json!(4)),
        ("consecutive_fire_cnt_max", json!(6), "neuron_consecutive_fire_count", json!(6)),
        ("excitability", json!(0.5), "neuron_excitability", json!(0.5)),
        ("postsynaptic_current", json!(2.0), "neuron_post_synaptic_potential", json!(2.0)),
        ("postsynaptic_current_max", json!(4.0), "neuron_post_synaptic_potential_max", json!(4.0)),
        ("mp_charge_accumulation", json!(true), "neuron_mp_charge_accumulation", json!(true)),
    ];
    for (key, value, read_as, expected) in spellings {
        brain
            .edit(&area, json!({key: value, "requester_agent_id": "somebody"}))
            .unwrap_or_else(|error| panic!("{key}: {error}"));
        assert_eq!(brain.area_properties(&area)[read_as], expected, "{key}");
    }
    brain.stop();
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
