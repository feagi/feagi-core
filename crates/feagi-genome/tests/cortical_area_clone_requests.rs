#![cfg(feature = "std")]
//! Cloning a cortical area with a real burst engine behind the genome. The engine holds the neurons and synapses the genome says

mod common;

use common::real_brain::{base_64, genome, Layout, RealBrain, WAIT_LIMIT};
use feagi_basis::parallelism::block_on_thread;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::CreateCloneFeagiRequestMessage;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use serde_json::{json, Value};
use std::time::Instant;

const POSITION: [i32; 3] = [7, 8, 9];
const POSITION_2D: [i32; 2] = [3, 4];

fn brain() -> (RealBrain, Layout) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), layout)
}

/// The call, answered as JSON: what the reply holds, or the name of the error
fn clone(brain: &mut RealBrain, source: &str, region: Option<String>, with_mappings: bool) -> Value {
    let request = CorticalAreaRequests::CreateClone(CreateCloneFeagiRequestMessage { change_agent_id: None,
        source_area_id: source.parse().unwrap(),
        new_name: "Clone".to_string(),
        coordinates_3d: POSITION,
        coordinates_2d: POSITION_2D,
        parent_region_id: region,
        clone_cortical_mapping: with_mappings,
    });
    serde_json::to_value(block_on_thread(brain.requesters.cortical_area.make_request(request)).unwrap()).unwrap()
}

fn cloned(brain: &mut RealBrain, source: &str, with_mappings: bool) -> String {
    let reply = clone(brain, source, None, with_mappings);
    assert_eq!(reply["message"], "Cortical area cloned", "{reply}");
    reply["new_area_id"].as_str().unwrap().to_string()
}

/// The rules of a mapping, sorted, as they have no order of their own
fn rules_of(brain: &mut RealBrain, from: &str, to: &str) -> Vec<Value> {
    let mut rules = brain.mapping_rules(from, to);
    rules.sort_by_key(|rule| rule.to_string());
    rules
}

#[test]
fn a_clone_has_the_settings_and_the_mappings_of_its_source() {
    let (mut brain, layout) = brain();
    let area = |brain: &mut RealBrain, size: [u32; 3]| {
        brain.create(&layout.region, size, None).unwrap()["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let [source, before, after] = [area(&mut brain, [4, 2, 1]), area(&mut brain, [3, 1, 1]), area(&mut brain, [2, 1, 1])];
    brain
        .edit(
            &source,
            json!({"neuron_fire_threshold": 4.0, "neuron_refractory_period": 3, "neuron_post_synaptic_potential": 2.0}),
        )
        .unwrap();
    let rule = |multiplier: i32| json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": multiplier, "plasticity_flag": false, "synaptic_delay_bursts": 3});
    let learning = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": true, "plasticity_constant": 5, "ltp_multiplier": 2, "ltd_multiplier": 1, "plasticity_window": 3});
    brain.edit_mapping_properties(&before, &source, json!([rule(-2)])).unwrap();
    brain.edit_mapping_properties(&source, &after, json!([rule(1), learning])).unwrap();
    brain.edit_mapping_properties(&source, &source, json!([rule(3)])).unwrap();
    brain.check_counts();
    let (neurons, synapses) = brain.engine_counts();

    // Alone: no mappings
    let alone = cloned(&mut brain, &source, false);
    brain.check_counts();
    assert_eq!(brain.engine_counts(), (neurons + 8, synapses));

    // With the mappings, the one onto itself too
    let clone_id = cloned(&mut brain, &source, true);
    brain.check_counts();
    assert_eq!(brain.engine_counts(), (neurons + 16, synapses + 3 * 8 + 2 * 8 * 2 + 8 * 8));
    assert_eq!(rules_of(&mut brain, &before, &clone_id), rules_of(&mut brain, &before, &source));
    assert_eq!(rules_of(&mut brain, &clone_id, &after), rules_of(&mut brain, &source, &after));
    assert_eq!(rules_of(&mut brain, &clone_id, &clone_id), rules_of(&mut brain, &source, &source));
    let pairs = brain.mapping_pairs();
    assert!(!pairs.contains(&[source.clone(), clone_id.clone()]) && !pairs.contains(&[clone_id.clone(), source.clone()]));

    let (of_source, of_clone) = (brain.area_properties(&source), brain.area_properties(&clone_id));
    for field in [
        "cortical_dimensions",
        "neuron_fire_threshold",
        "neuron_refractory_period",
        "neuron_post_synaptic_potential",
        "parent_region_id",
        "cortical_type",
    ] {
        assert!(!of_source[field].is_null(), "{field}");
        assert_eq!(of_clone[field], of_source[field], "{field}");
    }
    assert_eq!(
        (&of_clone["cortical_name"], &of_clone["coordinates_3d"]),
        // The clone made before took the position asked for, so this one is a width and a fifth further
        (&json!("Clone"), &json!([POSITION[0] + 5, POSITION[1], POSITION[2]]))
    );
    let region_areas = brain.region_areas(&layout.region);
    assert!([&alone, &clone_id].into_iter().all(|id| region_areas.contains(id)));

    // The two are apart from then on
    brain.edit(&clone_id, json!({"neuron_fire_threshold": 9.0})).unwrap();
    assert_eq!(
        brain.area_properties(&source)["neuron_fire_threshold"],
        of_source["neuron_fire_threshold"]
    );
    brain.delete(&source).unwrap();
    brain.check_counts();
    assert_eq!(rules_of(&mut brain, &clone_id, &clone_id).len(), 1);
    brain.stop();
}

#[test]
fn a_clone_that_cannot_be_made_changes_nothing() {
    let (mut brain, layout) = brain();
    let source = brain.create(&layout.region, [2, 2, 1], None).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let gone = brain.create(&layout.region, [1, 1, 1], None).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain.delete(&gone).unwrap();
    let power = layout.power.to_base_64().to_string();
    brain.check_counts();
    let regions = [layout.root, layout.region];
    let before = brain.dump(&regions);
    brain.steps_sent();
    for (source, region, wanted) in [
        (&gone, None, "CorticalAreaNotFound"),
        (&power, None, "NotCustomArea"),
        (&source, Some(layout.root.to_uuid_string()), "RegionMismatch"),
        (&source, Some("no region".to_string()), "RegionMismatch"),
    ] {
        assert_eq!(clone(&mut brain, source, region, true), json!(wanted));
        assert_eq!(brain.dump(&regions), before);
    }
    assert_eq!(brain.steps_sent(), 0);
    assert!(clone(&mut brain, &source, Some(layout.region.to_uuid_string()), true)["new_area_id"].is_string());
    brain.stop();
}

fn input_rule() -> Value {
    json!({"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1})
}

fn memories(brain: &mut RealBrain, id: &str) -> Vec<Value> {
    brain.memory_detail(id, None, None).unwrap()["memories"].as_array().unwrap().clone()
}

fn recalls(brain: &mut RealBrain, id: &str, number: &Value) -> u64 {
    let listed = memories(brain, id);
    let found = listed.iter().find(|memory| &memory["number"] == number);
    found.unwrap_or_else(|| panic!("memory {number} is forgotten: {listed:?}"))["times_recalled"]
        .as_u64()
        .unwrap()
}

fn wait_until(brain: &mut RealBrain, what: &str, mut is_so: impl FnMut(&mut RealBrain) -> bool) {
    let start = Instant::now();
    while !is_so(brain) {
        assert!(start.elapsed() < WAIT_LIMIT, "{what} did not happen");
    }
}

/// What a clone does to a memory area it feeds: one more input, which fires along with the first
#[test]
fn a_memory_area_that_gets_another_input_forgets_nothing() {
    let (mut brain, layout) = brain();
    let fed = base_64(&layout.areas[0].0).as_str().to_string();
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain
        .edit(
            &memory,
            json!({"neuron_init_lifespan": 1_000_000, "neuron_longterm_mem_threshold": 2_000_000}),
        )
        .unwrap();
    brain.edit_mapping_properties(&fed, &memory, json!([input_rule()])).unwrap();
    wait_until(&mut brain, "a recalled memory", |brain| {
        memories(brain, &memory)
            .first()
            .is_some_and(|first| first["times_recalled"].as_u64() > Some(3))
    });
    let held = memories(&mut brain, &memory);
    let numbers: Vec<Value> = held.iter().map(|memory| memory["number"].clone()).collect();

    // Power is outside of the region, so the memory area has to be an input port of it
    brain.mark_input_port(&layout.region, &memory);
    let power = layout.power.to_base_64().to_string();
    brain.edit_mapping_properties(&power, &memory, json!([input_rule()])).unwrap();
    for number in &numbers {
        recalls(&mut brain, &memory, number);
    }
    wait_until(&mut brain, "a memory of both inputs", |brain| {
        memories(brain, &memory).len() > numbers.len()
    });
    let before: Vec<u64> = numbers.iter().map(|number| recalls(&mut brain, &memory, number)).collect();
    let from = brain.burst_count();
    wait_until(&mut brain, "more bursts", |brain| brain.burst_count() > from + 20);
    let after: Vec<u64> = numbers.iter().map(|number| recalls(&mut brain, &memory, number)).collect();
    // Still held, but not recognised while both fire
    assert_eq!(after, before);
    brain.stop();
}

fn learned_rule() -> Value {
    json!({
        "morphology_id": "associative_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true,
        "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1
    })
}

/// The areas the memory area leads to: its twins, and where it learns into
fn leads_to(pairs: &[[String; 2]], memory: &str) -> Vec<String> {
    pairs.iter().filter(|[from, _]| from == memory).map(|[_, to]| to.clone()).collect()
}

#[test]
fn a_memory_area_is_cloned_with_its_settings_inputs_and_learned_mappings() {
    let (mut brain, layout) = brain();
    let fed = base_64(&layout.areas[0].0).as_str().to_string();
    // Power is outside of the region, so the second input is an area of the region, which the copy of it can be connected from
    let second = base_64(&layout.areas[1].0).as_str().to_string();
    let area = |brain: &mut RealBrain, sub_group| {
        brain.create(&layout.region, [1, 1, 1], sub_group).unwrap()["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let memory = area(&mut brain, Some("MEMORY"));
    let other = area(&mut brain, Some("MEMORY"));
    brain
        .edit(
            &memory,
            json!({"neuron_init_lifespan": 1_000_000, "neuron_longterm_mem_threshold": 2_000_000}),
        )
        .unwrap();
    for source in [&fed, &second] {
        brain.edit_mapping_properties(source, &memory, json!([input_rule()])).unwrap();
    }
    brain.edit_mapping_properties(&memory, &other, json!([learned_rule()])).unwrap();
    wait_until(&mut brain, "a memory", |brain| !memories(brain, &memory).is_empty());
    let held = memories(&mut brain, &memory).len();

    let alone = cloned(&mut brain, &memory, false);
    assert!(brain.mapping_pairs().iter().all(|pair| !pair.contains(&alone)));

    let clone_id = cloned(&mut brain, &memory, true);
    let (of_source, of_clone) = (brain.area_properties(&memory), brain.area_properties(&clone_id));
    for field in [
        "neuron_init_lifespan",
        "neuron_longterm_mem_threshold",
        "parent_region_id",
        "cortical_type",
        "temporal_depth",
    ] {
        assert_eq!(of_clone[field], of_source[field], "{field}");
    }
    for source in [&fed, &second] {
        assert_eq!(rules_of(&mut brain, source, &clone_id), rules_of(&mut brain, source, &memory));
    }
    assert_eq!(rules_of(&mut brain, &clone_id, &other), rules_of(&mut brain, &memory, &other));
    let pairs = brain.mapping_pairs();
    let (of_source, of_clone) = (leads_to(&pairs, &memory), leads_to(&pairs, &clone_id));
    assert_eq!(of_clone.len(), of_source.len());
    assert!(
        of_clone.iter().all(|twin| twin == &other || !of_source.contains(twin)),
        "{of_source:?} {of_clone:?}"
    );
    assert!(memories(&mut brain, &memory).len() >= held);

    // A custom area that feeds a memory area: the copy feeds it too, with a twin of its own
    let before = leads_to(&pairs, &memory).len();
    // Not of the one power feeds, as its copy would be connected across the edge of the region
    let copy = cloned(&mut brain, &second, true);
    for of in [&memory, &clone_id] {
        assert_eq!(rules_of(&mut brain, &copy, of), rules_of(&mut brain, &second, of));
    }
    let pairs = brain.mapping_pairs();
    assert_eq!(leads_to(&pairs, &memory).len(), before + 1);
    assert!(memories(&mut brain, &memory).len() >= held);
    brain.stop();
}
