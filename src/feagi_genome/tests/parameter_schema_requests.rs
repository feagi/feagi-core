#![cfg(feature = "std")]
//! What the Studio Trainer and the MCP server read to change the settings of an area, through the genome manager with a real burst engine
//! behind it: the list names exactly the keys and values an edit accepts

use super::common;

use common::real_brain::{base_64, genome, unit_message, RealBrain};
use serde_json::{json, Value};

/// A brain, an area of processing and the power area
fn brain() -> (RealBrain, String, String) {
    let (brain, area, power, _) = brain_with_memory_area();
    (brain, area, power)
}

/// As `brain`, and an empty memory area
fn brain_with_memory_area() -> (RealBrain, String, String, String) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    let text = |id| base_64(id).as_str().to_string();
    let (area, power) = (text(&layout.areas[1].0), text(&layout.power));
    let mut brain = RealBrain::start(genome);
    let made = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap();
    (brain, area, power, made["cortical_id"].as_str().unwrap().to_string())
}

fn motor(brain: &mut RealBrain) -> String {
    let made = brain.create_unit(unit_message("omot", "OPU", 2, &[(0, 5)])).unwrap();
    made["cortical_id"].as_str().unwrap().to_string()
}

/// Only memory areas have these
const MEMORY_KEYS: [&str; 6] = [
    "neuron_init_lifespan",
    "neuron_lifespan_growth_rate",
    "neuron_longterm_mem_threshold",
    "temporal_depth",
    "memory_neuron_cap",
    "ltm_eviction",
];

fn parameters(brain: &mut RealBrain, id: Option<&str>) -> Vec<Value> {
    brain.parameter_schema(id).unwrap()["parameters"].as_array().unwrap().clone()
}

fn keys(parameters: &[Value]) -> Vec<&str> {
    parameters.iter().map(|parameter| parameter["key"].as_str().unwrap()).collect()
}

#[test]
fn the_schema_has_the_shape_the_trainer_reads() {
    let (mut brain, area, _) = brain();
    let every_area = brain.parameter_schema(None).unwrap();
    assert_eq!((&every_area["cortical_id"], &every_area["area_group"]), (&Value::Null, &Value::Null));
    assert_eq!(
        every_area["categories"],
        json!([
            "Summary",
            "Neural Coding",
            "Memory Tunables",
            "Neuron Firing Parameters",
            "Post Synaptic Potential Parameters"
        ])
    );
    let find = |schema: &Value, key: &str| {
        schema["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|parameter| parameter["key"] == key)
            .unwrap()
            .clone()
    };
    let mut leak = json!({
        "key": "neuron_leak_coefficient", "aliases": [], "label": "Leak", "description": "Part of the membrane potential lost each burst. Not a percentage.",
        "type": "number", "unit": "fraction", "min": 0.0, "max": 1.0, "category": "Neuron Firing Parameters",
        "applies_to": ["IPU", "OPU", "CORE", "CUSTOM", "MODULATOR"], "live_updatable": true, "update_class": "parameter"
    });
    assert_eq!(find(&every_area, "neuron_leak_coefficient"), leak);
    let dimensions = find(&every_area, "cortical_dimensions");
    assert_eq!(
        dimensions["fields"],
        json!([{"key": "item", "label": "Voxels", "type": "integer", "min": 1.0}])
    );
    assert_eq!(
        (&dimensions["live_updatable"], &dimensions["update_class"]),
        (&json!(false), &json!("structural"))
    );

    brain.edit(&area, json!({"neuron_leak_coefficient": 0.25})).unwrap();
    let one_area = brain.parameter_schema(Some(&area)).unwrap();
    assert_eq!((&one_area["cortical_id"], &one_area["area_group"]), (&json!(area), &json!("CUSTOM")));
    leak["current_value"] = json!(0.25);
    assert_eq!(find(&one_area, "neuron_leak_coefficient"), leak);
    brain.stop();
}

/// Each area gets its own, and an edit accepts every one of them with the value the area has, by any of its names
#[test]
fn an_area_gets_what_an_edit_of_it_accepts() {
    let (mut brain, area, power, memory) = brain_with_memory_area();
    let motor = motor(&mut brain);
    let everywhere = parameters(&mut brain, None);
    let place = ["cortical_name", "visible", "cortical_sub_group", "coordinates_3d", "coordinates_2d"];
    let of_units = ["cortical_dimensions_per_device", "dev_count"];

    let of_motor = parameters(&mut brain, Some(&motor));
    let expected: Vec<&str> = keys(&everywhere).into_iter().filter(|key| !MEMORY_KEYS.contains(key)).collect();
    assert_eq!(keys(&of_motor), expected);
    let of_area = parameters(&mut brain, Some(&area));
    let expected: Vec<&str> = keys(&everywhere)
        .into_iter()
        .filter(|key| !of_units.contains(key) && !MEMORY_KEYS.contains(key))
        .collect();
    assert_eq!(keys(&of_area), expected);
    let of_power = parameters(&mut brain, Some(&power));
    assert_eq!(keys(&of_power), [&place[..], &["neurons_per_voxel"]].concat());
    let of_memory = parameters(&mut brain, Some(&memory));
    assert!(MEMORY_KEYS.iter().all(|key| keys(&of_memory).contains(key)));

    for (id, parameters) in [(&motor, of_motor), (&area, of_area), (&power, of_power), (&memory, of_memory)] {
        let before = brain.area_properties(id);
        for parameter in &parameters {
            let key = parameter["key"].as_str().unwrap();
            // Reading an area gives those in another place, and only if it has some
            let held = match key {
                "modulators" => &json!([]),
                "cortical_sub_group" => &json!(""),
                _ => &before[key],
            };
            assert_eq!(&parameter["current_value"], held, "{key}");
            assert!(!parameter["current_value"].is_null(), "{key} is not known");
            for name in parameter["aliases"]
                .as_array()
                .unwrap()
                .iter()
                .map(|alias| alias.as_str().unwrap())
                .chain([key])
            {
                brain
                    .edit(id, json!({name: parameter["current_value"]}))
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
        }
        assert_eq!(brain.area_properties(id), before);
        // Everything that is left out is refused
        for other in everywhere
            .iter()
            .filter(|other| !keys(&parameters).contains(&other["key"].as_str().unwrap()))
        {
            let key = other["key"].as_str().unwrap();
            let value = match other["type"].as_str().unwrap() {
                "boolean" => json!(true),
                "array" if key == "neuron_fire_threshold_increment" => json!([0.5, 0.5, 0.5]),
                "array" if key == "modulators" => json!(["Nobody"]),
                "array" => json!([3, 2, 1]),
                "enum" => other["enum_values"][1].clone(),
                _ => json!(1),
            };
            assert!(brain.edit(id, json!({key: value})).is_err(), "{key} was accepted");
        }
    }
    brain.delete(&memory).unwrap();
    brain.check_counts();
    brain.stop();
}

/// Every key an edit knows is described. A key it doesn't know lands with the ones it refuses
#[test]
fn every_key_of_an_edit_is_described() {
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
        CorticalAreaChanges, CorticalDimensions, CorticalPosition3d, LongTermEviction, WrittenNumber,
    };
    let (mut brain, _, _) = brain();
    // Every field is written out, so that a new one has to be added here
    let text = Some(String::new());
    let size = Some(CorticalDimensions::Array([1; 3]));
    let changes = CorticalAreaChanges {
        cortical_name: text.clone(),
        coordinates_3d: Some(CorticalPosition3d::Array([0; 3])),
        cortical_dimensions: size.clone(),
        forget_memories: Some(true),
        cortical_dimensions_per_device: size,
        dev_count: Some(1),
        neurons_per_voxel: Some(1),
        coordinates_2d: Some([None; 2]),
        neuron_fire_threshold: Some(0.0),
        neuron_fire_threshold_increment: Some([0.0; 3]),
        firing_threshold_increment_x: Some(0.0),
        firing_threshold_increment_y: Some(0.0),
        firing_threshold_increment_z: Some(0.0),
        neuron_firing_threshold_limit: Some(0.0),
        neuron_refractory_period: Some(0),
        neuron_leak_coefficient: Some(0.0),
        neuron_leak_variability: Some(0.0),
        neuron_consecutive_fire_count: Some(0),
        neuron_snooze_period: Some(0),
        neuron_mp_charge_accumulation: Some(false),
        neuron_excitability: Some(0.0),
        neuron_post_synaptic_potential: Some(0.0),
        neuron_post_synaptic_potential_max: Some(0.0),
        neuron_degeneracy_coefficient: Some(0.0),
        neuron_psp_uniform_distribution: Some(false),
        neuron_mp_driven_psp: Some(false),
        neuron_init_lifespan: Some(1),
        neuron_lifespan_growth_rate: Some(0),
        neuron_longterm_mem_threshold: Some(1),
        temporal_depth: Some(1),
        memory_neuron_cap: Some(0),
        ltm_eviction: Some(LongTermEviction::Never),
        neuron_constant_leak: Some(0.0),
        neuron_leak_homeostat: Some(None),
        sensory_hold_last_frame: Some(false),
        group_id: Some(WrittenNumber(0)),
        modulators: Some(Vec::new()),
        visible: Some(true),
        cortical_sub_group: text,
    };
    let changes = serde_json::to_value(changes).unwrap();
    let mut known: Vec<&str> = changes.as_object().unwrap().keys().map(String::as_str).collect();
    // Keys an edit takes that `area_parameters` does not list
    let unlisted = [
        "firing_threshold_increment_x", "firing_threshold_increment_y", "firing_threshold_increment_z", "forget_memories", "group_id",
        "neuron_constant_leak", "neuron_leak_homeostat", "sensory_hold_last_frame",
    ];
    known.retain(|key| !unlisted.contains(key));
    known.sort();
    let described = parameters(&mut brain, None);
    let mut described = keys(&described);
    described.sort();
    assert_eq!(described, known);
    brain.stop();
}

/// Each limit is accepted and read back, and the next value past it is refused by name with nothing changed
#[test]
fn an_edit_accepts_the_limits_and_refuses_what_is_past_them() {
    let (mut brain, area, _) = brain();
    let motor = motor(&mut brain);
    let mut checked = 0;
    for (id, only_channels) in [(&area, false), (&motor, true)] {
        for parameter in parameters(&mut brain, Some(id)) {
            let key = parameter["key"].as_str().unwrap();
            // The most channels are too many neurons to make here
            if (key == "dev_count") != only_channels {
                continue;
            }
            let is_whole = parameter["type"] == "integer";
            let number = |value: f64| if is_whole { json!(value as i64) } else { json!(value) };
            let past = if is_whole { 1.0 } else { 0.001 };
            for (limit, step) in [(&parameter["min"], -past), (&parameter["max"], past)] {
                let Some(limit) = limit.as_f64() else { continue };
                if !(only_channels && step > 0.0) {
                    brain
                        .edit(id, json!({key: number(limit)}))
                        .unwrap_or_else(|error| panic!("{key} = {limit}: {error}"));
                    assert_eq!(brain.area_properties(id)[key].as_f64(), Some(limit), "{key}");
                }
                // What is below 0 or above 32 bits can't be written as a whole number of this kind, so the call itself is refused
                if is_whole && !(0.0..=f64::from(u32::MAX)).contains(&(limit + step)) {
                    continue;
                }
                // Not the limit any more, as in 32 bits the value past it can be the same, which would change nothing
                brain.edit(id, json!({key: 1})).unwrap();
                let before = brain.area_properties(id);
                let refused = brain
                    .edit(id, json!({"cortical_name": "Renamed", key: number(limit + step)}))
                    .unwrap_err();
                if parameter["update_class"] == "parameter" {
                    assert_eq!(refused, json!({"OutOfRange": key}));
                }
                assert_eq!(brain.area_properties(id), before);
                checked += 1;
            }
            // Back, as a long period and a high fire limit together need too much memory
            brain.edit(id, json!({key: parameter["current_value"]})).unwrap();
        }
    }
    assert_eq!(
        checked,
        6 + 2 + 1 + 2 + 2,
        "fractions, periods, the fire limit, neurons per voxel and channels"
    );
    let several = json!({"neuron_leak_coefficient": 50.0, "neuron_excitability": -1.0, "neuron_snooze_period": 3});
    assert_eq!(
        brain.edit(&area, several).unwrap_err(),
        json!({"OutOfRange": "neuron_leak_coefficient, neuron_excitability"})
    );
    brain.stop();
}

/// The limits of a memory area are its own: it holds its periods in 16 bits, and has room for a number of memories
#[test]
fn a_memory_area_accepts_its_limits_and_refuses_what_is_past_them() {
    let (mut brain, _, _, memory) = brain_with_memory_area();
    let mut checked = 0;
    for parameter in parameters(&mut brain, Some(&memory)) {
        let key = parameter["key"].as_str().unwrap();
        let choices = parameter["enum_values"].as_array().cloned().unwrap_or_default();
        for choice in &choices {
            brain.edit(&memory, json!({key: choice})).unwrap();
            assert_eq!(&brain.area_properties(&memory)[key], choice);
        }
        if parameter["type"] != "integer" || key == "neurons_per_voxel" {
            continue;
        }
        for (limit, step) in [(&parameter["min"], -1), (&parameter["max"], 1)] {
            let limit = limit.as_f64().unwrap() as i64;
            brain
                .edit(&memory, json!({key: limit}))
                .unwrap_or_else(|error| panic!("{key} = {limit}: {error}"));
            assert_eq!(brain.area_properties(&memory)[key].as_f64(), Some(limit as f64), "{key}");
            // What doesn't fit 32 bits is refused with the call
            if u32::try_from(limit + step).is_ok() {
                let before = brain.area_properties(&memory);
                brain.edit(&memory, json!({"cortical_name": "Renamed", key: limit + step})).unwrap_err();
                assert_eq!(brain.area_properties(&memory), before);
                checked += 1;
            }
        }
        brain.edit(&memory, json!({key: parameter["current_value"]})).unwrap();
    }
    assert_eq!(checked, 3 + 5 + 2 + 1, "periods, lifespans, the temporal depth and the cap");
    brain.stop();
}

#[test]
fn an_unknown_area_is_refused() {
    let (mut brain, area, _) = brain();
    brain.delete(&area).unwrap();
    assert_eq!(brain.parameter_schema(Some(&area)).unwrap_err(), json!("CorticalAreaNotFound"));
    brain.stop();
}

/// As the old core: every area is drawn and has no sub group until told otherwise, and the sub group is left out of its properties while empty
#[test]
fn the_visibility_and_sub_group_of_an_area_are_stored_and_read_back() {
    let (mut brain, area, power) = brain();
    let before = brain.area_properties(&area);
    assert_eq!((&before["visible"], before.get("cortical_sub_group")), (&json!(true), None));
    assert_eq!(brain.geometry()[area.as_str()]["cortical_sub_group"], "");

    brain.edit(&area, json!({"visible": false, "cortical_sub_group": "eyes"})).unwrap();
    let properties = brain.area_properties(&area);
    assert_eq!(
        (&properties["visible"], &properties["cortical_sub_group"]),
        (&json!(false), &json!("eyes"))
    );
    let geometry = brain.geometry()[area.as_str()].clone();
    assert_eq!(
        (&geometry["visible"], &geometry["visualization"], &geometry["cortical_sub_group"]),
        (&json!(false), &json!(false), &json!("eyes"))
    );

    brain
        .edit_multi(json!({"cortical_id_list": [area, power], "visible": true, "cortical_sub_group": ""}))
        .unwrap();
    let properties = brain.area_properties(&area);
    assert_eq!((&properties["visible"], properties.get("cortical_sub_group")), (&json!(true), None));
    brain.stop();
}
