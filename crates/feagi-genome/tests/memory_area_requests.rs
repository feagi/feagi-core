#![cfg(feature = "std")]
//! Memory areas through the genome manager, with a real burst engine behind it: creating them, and reading and changing their settings, with
//! the JSON the Brain Visualizer sends. A refused call changes nothing and leaves the engine bursting

mod common;

use common::real_brain::{RealBrain, base_64, genome};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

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
    let id = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let ordinary = base_64(&layout.areas[0].0).as_str().to_string();
    let before = (brain.area_properties(&id), brain.area_properties(&ordinary));
    let not_supported = |names: &str| json!({"FieldsNotSupported": names});
    for (area, changes, wanted) in [
        (
            &id,
            json!({"mp_learning_enabled": true, "neuron_init_lifespan": 20}),
            not_supported("mp_learning_enabled"),
        ),
        (
            &id,
            json!({"mp_change_mode": "ratio", "mp_ratio_quantization": 0.1}),
            not_supported("mp_change_mode, mp_ratio_quantization"),
        ),
        (
            &id,
            json!({"neuron_leak_coefficient": 0.5, "neuron_fire_threshold": 3.0}),
            not_supported("neuron_leak_coefficient"),
        ),
        (&id, json!({"neuron_init_lifespan": 0}), json!("InvalidInput")),
        (&id, json!({"neuron_longterm_mem_threshold": 0}), json!("InvalidInput")),
        (&id, json!({"temporal_depth": 0}), json!("InvalidInput")),
        (&id, json!({"temporal_depth": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_refractory_period": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_fire_threshold": 1.0e300}), json!("InvalidInput")),
        (&id, json!({"memory_neuron_cap": 50_001}), json!({"NoRoomForMemoryCap": {"most": 50_000}})),
        (
            &ordinary,
            json!({"neuron_init_lifespan": 20, "ltm_eviction": "lru"}),
            not_supported("ltm_eviction, neuron_init_lifespan"),
        ),
    ] {
        assert_eq!(brain.edit(area, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!(
            (brain.area_properties(&id), brain.area_properties(&ordinary)),
            before,
            "{changes} changed something"
        );
        assert!(brain.is_bursting() && !brain.is_paused(), "{changes} stopped the brain");
    }
    brain.stop();
}

/// The rule the Brain Visualizer sends for a connection to a memory area
fn memory_rule() -> Value {
    json!({
        "morphology_id": "episodic_memory",
        "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
        "synaptic_delay_bursts": 1,
    })
}

#[test]
fn a_memory_input_is_added_and_removed_with_its_twin_while_the_brain_runs() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Power feeds it, so it fires
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let (counts, pairs, areas) = (brain.engine_counts(), brain.mapping_pairs(), brain.region_areas(&layout.region));

    let reply = brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    assert_eq!(reply["synapse_count"], 0);
    let twin = brain
        .region_areas(&layout.region)
        .into_iter()
        .find(|id| !areas.contains(id))
        .expect("the source has no twin");
    let source_info = brain.area_properties(&source);
    let twin_info = brain.area_properties(&twin);
    assert_eq!(
        twin_info["cortical_name"],
        format!("{}_twin", source_info["cortical_name"].as_str().unwrap().replace(' ', "_"))
    );
    assert_eq!(twin_info["cortical_dimensions"], source_info["cortical_dimensions"]);
    let voxels = layout.areas[0].1.iter().product::<usize>();
    assert_eq!(brain.engine_counts(), (counts.0 + voxels, counts.1));

    // Programs see it as a mapping with that rule, and so the playback
    for (from, to) in [(&source, &memory), (&memory, &twin)] {
        assert!(brain.mapping_pairs().contains(&[from.clone(), to.clone()]));
        let rules = brain.mapping_rules(from, to);
        assert_eq!(rules.len(), 1);
        assert_has(&rules[0], &memory_rule());
    }
    // What was read can be sent back, and makes no second twin
    let read = json!(brain.mapping_rules(&source, &memory));
    brain.edit_mapping_properties(&source, &memory, read).unwrap();
    assert_eq!(brain.region_areas(&layout.region).len(), areas.len() + 1);

    // The area holds memories soon. From then on the temporal depth stays, as they would no longer mean anything
    let end = Instant::now() + Duration::from_secs(20);
    let mut depths = [3, 1].into_iter().cycle();
    // A memory may be made after either edit, so either can be the one that is refused
    let refused = loop {
        if let Err(error) = brain.edit(&memory, json!({"temporal_depth": depths.next()})) {
            break error;
        }
        assert!(Instant::now() < end, "no memory was made");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(refused, "TemporalDepthForgetsMemories");
    let before = brain.area_properties(&memory);
    brain.edit(&memory, json!({"temporal_depth": 7, "neuron_init_lifespan": 33})).unwrap_err();
    assert_eq!(brain.area_properties(&memory), before);
    brain.edit(&memory, json!({"neuron_init_lifespan": 33})).unwrap();

    // The twin can't go on its own, and the playback neither
    assert!(brain.delete(&twin).is_err());
    assert_eq!(brain.delete_mapping(&memory, &twin).unwrap_err(), "MappingConflict");

    // An empty list of rules takes the input away, and the twin with it
    brain.edit_mapping_properties(&source, &memory, json!([])).unwrap();
    assert_eq!(brain.region_areas(&layout.region), areas);
    assert_eq!((brain.engine_counts(), brain.mapping_pairs()), (counts, pairs));
    brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    brain.delete_mapping(&source, &memory).unwrap();
    assert_eq!(brain.region_areas(&layout.region), areas);
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_memory_input_that_asks_for_more_is_refused_and_changes_nothing() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = |number: usize| base_64(&layout.areas[number].0).as_str().to_string();
    let changed = |changes: Value| {
        let mut rule = memory_rule();
        rule.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        json!([rule])
    };
    let before = (brain.region_areas(&layout.region), brain.engine_counts(), brain.mapping_pairs());
    for (to, rules, wanted) in [
        (
            memory.clone(),
            changed(json!({"postSynapticCurrent_multiplier": 2.0})),
            "MemoryInputTakesNoSettings",
        ),
        (memory.clone(), changed(json!({"synaptic_delay_bursts": 2})), "MemoryInputTakesNoSettings"),
        (memory.clone(), changed(json!({"plasticity_flag": true})), "MemoryInputTakesNoSettings"),
        (memory.clone(), json!([memory_rule(), memory_rule()]), "MemoryInputTakesNoSettings"),
        (memory.clone(), changed(json!({"morphology_id": "All to All"})), "InvalidMapping"),
        (id(3), json!([memory_rule()]), "InvalidMapping"),
    ] {
        let error = brain.edit_mapping_properties(&id(0), &to, rules.clone()).unwrap_err();
        assert_eq!(error, wanted, "{rules}");
        assert_eq!(
            (brain.region_areas(&layout.region), brain.engine_counts(), brain.mapping_pairs()),
            before,
            "{rules} changed something"
        );
        assert!(brain.is_bursting() && !brain.is_paused(), "{rules} stopped the brain");
    }
    brain.stop();
}
