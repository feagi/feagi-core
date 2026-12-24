#![cfg(feature = "std")]
//! Looking at the memories of a memory area through the genome manager, with a real burst engine behind it that goes on bursting

mod common;

use common::real_brain::{base_64, genome, Layout, RealBrain, WAIT_LIMIT};
use serde_json::{json, Value};
use std::time::Instant;

fn brain() -> (RealBrain, Layout) {
    let mut state = 7u64;
    let (genome, layout) = genome(4, 3, move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    });
    (RealBrain::start(genome), layout)
}

fn create(brain: &mut RealBrain, layout: &Layout, dimensions: [u32; 3], sub_group: Option<&str>) -> String {
    let made = brain.create(&layout.region, dimensions, sub_group).unwrap();
    made["cortical_id"].as_str().unwrap().to_string()
}

fn input_rule() -> Value {
    json!({"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1})
}

fn learned_rule() -> Value {
    json!({
        "morphology_id": "associative_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true,
        "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1
    })
}

fn wait_until(brain: &mut RealBrain, what: &str, mut is_so: impl FnMut(&mut RealBrain) -> bool) {
    let start = Instant::now();
    while !is_so(brain) {
        assert!(start.elapsed() < WAIT_LIMIT, "{what} did not happen");
    }
}

fn list(brain: &mut RealBrain, id: &str) -> Vec<Value> {
    brain.memory_detail(id, None, None).unwrap()["memories"].as_array().unwrap().clone()
}

fn name(brain: &mut RealBrain, id: &str) -> Value {
    brain.area_properties(id)["cortical_name"].clone()
}

#[test]
fn a_memory_is_listed_and_shown_with_what_it_learned_from_and_its_connections() {
    let (mut brain, layout) = brain();
    // The area Power feeds, so it fires in every burst
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let memory = create(&mut brain, &layout, [1, 1, 1], Some("MEMORY"));
    let other = create(&mut brain, &layout, [1, 1, 1], Some("MEMORY"));
    for id in [&memory, &other] {
        // Long enough for none to be forgotten in this test
        brain
            .edit(id, json!({"neuron_init_lifespan": 1_000_000, "neuron_longterm_mem_threshold": 2_000_000}))
            .unwrap();
        brain.edit_mapping_properties(&source, id, json!([input_rule()])).unwrap();
    }
    brain.edit_mapping_properties(&memory, &other, json!([learned_rule()])).unwrap();
    wait_until(&mut brain, "a learned connection", |brain| {
        let Some(first) = list(brain, &memory).first().cloned() else {
            return false;
        };
        let shown = brain.memory_neuron(&memory, first["number"].as_u64().unwrap(), None);
        let shown = shown.unwrap();
        shown["outgoing"][0]["links"][0]["weight"].as_f64() > Some(0.0) && shown["memory"]["times_recalled"].as_u64() > Some(3)
    });
    brain.steps_sent();

    let listed = list(&mut brain, &memory)[0].clone();
    let number = listed["number"].as_u64().unwrap();
    assert!(number >= 1);
    let mut keys: Vec<_> = listed.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "bursts_left",
            "bursts_since_formed",
            "bursts_since_last_recall",
            "is_long_term",
            "number",
            "times_recalled"
        ]
    );
    assert_eq!(listed["bursts_left"].is_null(), listed["is_long_term"] == true);

    let shown = brain.memory_neuron(&memory, number, None).unwrap();
    assert_eq!(
        (&shown["cortical_id"], &shown["cortical_name"]),
        (&json!(memory), &name(&mut brain, &memory))
    );
    assert_eq!(
        (&shown["memory"]["number"], &shown["page"], &shown["page_size"]),
        (&json!(number), &json!(0), &json!(32))
    );
    assert!(shown["memory"]["bursts_since_formed"].as_u64() >= listed["bursts_since_formed"].as_u64());

    // The source has a twin, so which neurons fired is kept
    let seen = &shown["learned_from"][0];
    assert_eq!(
        (&seen["cortical_id"], &seen["cortical_name"]),
        (&json!(source), &name(&mut brain, &source))
    );
    assert_eq!(seen["neurons_kept"], true);
    let size = brain.area_properties(&source)["cortical_dimensions"].clone();
    let neurons = seen["neurons"].as_array().unwrap();
    assert!(!neurons.is_empty() && seen["neuron_count"].as_u64().unwrap() >= neurons.len() as u64);
    for neuron in neurons {
        assert_eq!(neuron["bursts_before_last"], 0);
        assert!(
            (0..3).all(|axis| neuron["voxel"][axis].as_u64().unwrap() < size[axis].as_u64().unwrap()),
            "{neuron}"
        );
    }
    let far = brain.memory_neuron(&memory, number, Some(u32::MAX)).unwrap();
    assert_eq!(far["learned_from"][0]["neurons"], json!([]));
    assert_eq!(far["learned_from"][0]["neuron_count"], seen["neuron_count"]);

    // The connection is there from both ends
    let to = &shown["outgoing"][0];
    assert_eq!((&to["cortical_id"], &to["cortical_name"]), (&json!(other), &name(&mut brain, &other)));
    let link = &to["links"][0];
    assert!(link["voxel"].is_null() && link["weight"].as_f64().unwrap() > 0.0, "{link}");
    let back = brain.memory_neuron(&other, link["number"].as_u64().unwrap(), None).unwrap();
    assert_eq!((&back["outgoing"], &back["incoming"][0]["cortical_id"]), (&json!([]), &json!(memory)));
    let links = back["incoming"][0]["links"].as_array().unwrap();
    assert!(links.iter().any(|link| link["number"] == number), "{back}");
    assert!(shown["incoming"].as_array().unwrap().is_empty());

    assert_eq!(brain.steps_sent(), 0);
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_number_without_its_memory_is_a_clear_error_and_the_reads_never_stop_the_bursts() {
    let (mut brain, layout) = brain();
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let nothing = base_64(&common::real_brain::id::<
        feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect,
    >(99, 1));
    let memory = create(&mut brain, &layout, [1, 1, 1], Some("MEMORY"));
    assert_eq!(brain.memory_neuron(&memory, 1, None).unwrap_err(), "MemoryNeverFormed");
    brain.edit_mapping_properties(&source, &memory, json!([input_rule()])).unwrap();
    wait_until(&mut brain, "a memory", |brain| !list(brain, &memory).is_empty());
    brain.memory_neuron(&memory, 1, None).unwrap();

    // Another temporal depth has the area forget all. New memories then get new numbers
    brain.edit(&memory, json!({"temporal_depth": 2, "forget_memories": true})).unwrap();
    wait_until(&mut brain, "a new memory", |brain| !list(brain, &memory).is_empty());
    assert_eq!(brain.memory_neuron(&memory, 1, None).unwrap_err(), "MemoryForgotten");
    let newest = list(&mut brain, &memory)[0]["number"].as_u64().unwrap();
    assert!(newest > 1);

    for number in [0, 4_000_000_000, 1 << 32, u64::MAX] {
        assert_eq!(brain.memory_neuron(&memory, number, None).unwrap_err(), "MemoryNeverFormed", "{number}");
    }
    assert_eq!(brain.memory_neuron(&source, 1, None).unwrap_err(), "NotAMemoryArea");
    assert_eq!(brain.memory_neuron(nothing.as_str(), 1, None).unwrap_err(), "CorticalAreaNotFound");
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}
