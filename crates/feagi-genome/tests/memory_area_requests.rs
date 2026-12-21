#![cfg(feature = "std")]
//! Memory areas through the genome manager, with a real burst engine behind it: creating them, and reading and changing their settings, with
//! the JSON the Brain Visualizer sends. A refused call changes nothing and leaves the engine bursting

mod common;

use common::real_brain::{base_64, genome, RealBrain};
use serde_json::{json, Value};

/// The same numbers every run
fn numbers(mut state: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    }
}

/// What the window for a new memory area sends once the area is there, with its first settings
fn settings_of_the_create_window() -> Value {
    json!({
        "neuron_init_lifespan": 9,
        "neuron_lifespan_growth_rate": 1,
        "neuron_longterm_mem_threshold": 100,
        "temporal_depth": 1,
        "memory_neuron_cap": 0,
        "ltm_eviction": "lru",
        "mp_learning_enabled": false,
        "mp_change_mode": "none",
    })
}

fn assert_has(properties: &Value, wanted: &Value) {
    for (key, value) in wanted.as_object().unwrap() {
        let now = &properties[key];
        let is_same = now == value || (now.is_number() && now.as_f64() == value.as_f64());
        assert!(is_same, "{key} is {now}, not {value}");
    }
}

#[test]
fn a_memory_area_is_created_while_the_brain_runs_and_gets_the_settings_of_the_window() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let counts = brain.engine_counts();
    let created = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap();
    let id = created["cortical_id"].as_str().unwrap().to_string();
    // It is drawn as one voxel, and has room for this many memories
    assert_eq!(brain.engine_counts(), (counts.0 + 50_000, counts.1));
    let info = brain.area_properties(&id);
    assert_eq!(info["cortical_type"], "memory");
    assert_eq!(info["cortical_dimensions"], json!([1, 1, 1]));
    assert_has(&info, &settings_of_the_create_window());

    // The window sends every setting, also those that ask for nothing
    brain.edit(&id, settings_of_the_create_window()).unwrap();
    assert_eq!(brain.area_properties(&id), info);

    // Every setting there is. The area holds no memories yet, so also the temporal depth
    let changes = json!({
        "neuron_init_lifespan": 20,
        "neuron_lifespan_growth_rate": 3,
        "neuron_longterm_mem_threshold": 70,
        "temporal_depth": 4,
        "memory_neuron_cap": 500,
        "ltm_eviction": "none",
        "neuron_fire_threshold": 2.5,
        "neuron_firing_threshold_limit": 8.0,
        "neuron_refractory_period": 3,
        "neuron_consecutive_fire_count": 4,
        "neuron_snooze_period": 5,
        "neuron_post_synaptic_potential": 6.5,
        "neuron_psp_uniform_distribution": true,
        "neuron_mp_driven_psp": true,
    });
    brain.edit(&id, changes.clone()).unwrap();
    let edited = brain.area_properties(&id);
    assert_has(&edited, &changes);

    // What was read can be sent back, and one setting leaves the others alone
    let mut all = edited.clone();
    for key in ["coordinates_3d", "coordinates_2d"] {
        all.as_object_mut().unwrap().remove(key);
    }
    brain.edit(&id, all).unwrap();
    assert_eq!(brain.area_properties(&id), edited);
    brain.edit(&id, json!({"memory_neuron_cap": 0.0})).unwrap();
    assert_eq!(brain.area_properties(&id)["memory_neuron_cap"], 0);
    assert_eq!(brain.area_properties(&id)["neuron_init_lifespan"], 20);
    assert!(brain.is_bursting() && !brain.is_paused());

    // It goes like any other area
    brain.delete(&id).unwrap();
    assert_eq!(brain.engine_counts(), counts);
    brain.stop();
}

#[test]
fn a_refused_setting_changes_nothing_and_is_named() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let id = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"].as_str().unwrap().to_string();
    let ordinary = base_64(&layout.areas[0].0).as_str().to_string();
    let before = (brain.area_properties(&id), brain.area_properties(&ordinary));
    let not_supported = |names: &str| json!({"FieldsNotSupported": names});
    for (area, changes, wanted) in [
        (&id, json!({"mp_learning_enabled": true, "neuron_init_lifespan": 20}), not_supported("mp_learning_enabled")),
        (&id, json!({"mp_change_mode": "ratio", "mp_ratio_quantization": 0.1}), not_supported("mp_change_mode, mp_ratio_quantization")),
        (&id, json!({"neuron_leak_coefficient": 0.5, "neuron_fire_threshold": 3.0}), not_supported("neuron_leak_coefficient")),
        (&id, json!({"neuron_init_lifespan": 0}), json!("InvalidInput")),
        (&id, json!({"neuron_longterm_mem_threshold": 0}), json!("InvalidInput")),
        (&id, json!({"temporal_depth": 0}), json!("InvalidInput")),
        (&id, json!({"temporal_depth": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_refractory_period": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_fire_threshold": 1.0e300}), json!("InvalidInput")),
        (&id, json!({"memory_neuron_cap": 50_001}), json!({"NoRoomForMemoryCap": {"most": 50_000}})),
        (&ordinary, json!({"neuron_init_lifespan": 20, "ltm_eviction": "lru"}), not_supported("ltm_eviction, neuron_init_lifespan")),
    ] {
        assert_eq!(brain.edit(area, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!((brain.area_properties(&id), brain.area_properties(&ordinary)), before, "{changes} changed something");
        assert!(brain.is_bursting() && !brain.is_paused(), "{changes} stopped the brain");
    }
    brain.stop();
}
