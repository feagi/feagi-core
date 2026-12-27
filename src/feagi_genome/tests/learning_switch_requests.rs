#![cfg(feature = "std")]
//! Stopping and starting learning, giving weights back their start, and the counts of a memory area, through the genome manager with a real
//! burst engine behind it. What the engine does is read from the weights and traces it reports around every burst

use super::common;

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

/// The area Power feeds, so it fires in every burst
fn fed(layout: &Layout) -> String {
    base_64(&layout.areas[0].0).as_str().to_string()
}

/// Adds an area for a mapping that learns, so that the only synapses that learn are those from the area that Power feeds to it
fn add_learning(brain: &mut RealBrain, layout: &Layout) -> (String, String) {
    let from = fed(layout);
    let to = brain.create(&layout.region, [2, 2, 1], None).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain.edit_mapping_properties(&from, &to, json!([rule(3)])).unwrap();
    (from, to)
}

fn rule(window: u16) -> Value {
    json!({
        "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true, "plasticity_constant": 5.0,
        "ltp_multiplier": 2.0, "ltd_multiplier": 1.0, "plasticity_window": window, "synaptic_delay_bursts": 1
    })
}

fn memory_rule() -> Value {
    json!({"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1})
}

/// If no weight or trace moved in the next 60 bursts
fn is_still(brain: &mut RealBrain) -> bool {
    brain.weights_since_last_asked();
    let bursts = brain.weights_of_next_bursts(60);
    assert!(bursts[0].synapses > 0);
    bursts
        .iter()
        .all(|burst| burst.before == bursts[0].before && burst.after == bursts[0].before)
}

fn wait_until(brain: &mut RealBrain, what: &str, mut is_so: impl FnMut(&mut RealBrain) -> bool) {
    let start = Instant::now();
    while !is_so(brain) {
        assert!(start.elapsed() < WAIT_LIMIT, "{what} did not happen");
    }
}

#[test]
fn a_connection_that_was_stopped_stays_so_when_an_end_is_resized_or_its_rules_are_made_anew() {
    let (mut brain, layout) = brain();
    let (from, to) = add_learning(&mut brain, &layout);
    wait_until(&mut brain, "learning", |brain| !is_still(brain));
    assert_eq!(brain.is_mapping_frozen(&from, &to), false);

    assert_eq!(
        brain.freeze_mapping(&from, &to, true).unwrap(),
        json!({"src_cortical_area": from, "dst_cortical_area": to, "frozen": true})
    );
    assert_eq!(brain.is_mapping_frozen(&from, &to), true);
    assert_eq!(brain.frozen_learning(), json!({"memory_areas": [], "mappings": [[from, to]]}));
    assert!(is_still(&mut brain));

    // The synapses are made anew
    brain.edit(&to, json!({"cortical_dimensions": [3, 1, 1]})).unwrap();
    assert_eq!(brain.is_mapping_frozen(&from, &to), true);
    assert!(is_still(&mut brain), "resizing started the learning in the connectome");
    // Settings where the synapses stand
    assert_eq!(
        brain.edit_mapping_properties(&from, &to, json!([rule(5)])).unwrap()["apply_mode"],
        "in_place"
    );
    assert!(is_still(&mut brain), "new settings started the learning");
    // A second rule is a rebuild, and it is stopped too
    assert_eq!(
        brain.edit_mapping_properties(&from, &to, json!([rule(5), rule(4)])).unwrap()["apply_mode"],
        "rebuilt"
    );
    assert_eq!(brain.is_mapping_frozen(&from, &to), true);
    assert!(is_still(&mut brain), "a rebuild started the learning");

    brain.freeze_mapping(&from, &to, false).unwrap();
    assert_eq!(brain.is_mapping_frozen(&from, &to), false);
    wait_until(&mut brain, "learning", |brain| !is_still(brain));
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_reset_gives_a_connection_the_weights_of_a_new_one() {
    let (mut brain, layout) = brain();
    let (from, to) = add_learning(&mut brain, &layout);
    let synapses = layout.areas[0].1.iter().product::<usize>() * 4;
    // Stopped from its first burst on, a new one shows what it starts with
    brain.freeze_mapping(&from, &to, true).unwrap();
    let reply = brain.reset_mapping_weights(&from, &to).unwrap();
    assert_eq!(
        reply,
        json!({"src_cortical_area": from, "dst_cortical_area": to, "synapses_reset": synapses, "weight": 1.0})
    );
    brain.weights_since_last_asked();
    let fresh = brain.weights_of_next_bursts(2)[1];

    for by_area in [false, true] {
        brain.freeze_mapping(&from, &to, false).unwrap();
        wait_until(&mut brain, "learning", |brain| !is_still(brain));
        brain.freeze_mapping(&from, &to, true).unwrap();
        brain.weights_since_last_asked();
        assert_ne!(brain.weights_of_next_bursts(2)[1], fresh);
        if by_area {
            let reply = brain.reset_incoming_weights(&[&from, &to]).unwrap();
            assert_eq!(
                reply["results"][1],
                json!({"cortical_id": to, "mappings_reset": 1, "synapses_reset": synapses})
            );
            assert_eq!(
                reply["results"][0],
                json!({"cortical_id": from, "mappings_reset": 0, "synapses_reset": 0})
            );
        } else {
            brain.reset_mapping_weights(&from, &to).unwrap();
        }
        brain.weights_since_last_asked();
        assert_eq!(brain.weights_of_next_bursts(2)[1], fresh);
    }
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_memory_area_tells_what_it_holds_and_makes_no_memories_while_it_is_stopped() {
    let (mut brain, layout) = brain();
    let source = fed(&layout);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain.freeze_area(&memory, true).unwrap();
    assert_eq!(brain.frozen_learning(), json!({"memory_areas": [memory], "mappings": []}));
    brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    // A connection that feeds a memory area never learns by itself, and has no weights
    assert_eq!(brain.is_mapping_frozen(&source, &memory), false);
    assert_eq!(brain.freeze_mapping(&source, &memory, true).unwrap_err(), "MappingDoesNotLearn");
    assert_eq!(brain.reset_mapping_weights(&source, &memory).unwrap_err(), "MemoryInputHasNoWeights");

    let start = brain.burst_count();
    wait_until(&mut brain, "60 bursts", |brain| brain.burst_count() >= start + 60);
    let detail = brain.memory_detail(&memory, None, None).unwrap();
    assert_eq!(
        (&detail["total_memory_neuron_ids"], &detail["page"], &detail["page_size"]),
        (&json!(0), &json!(0), &json!(20))
    );
    brain.freeze_area(&memory, false).unwrap();
    assert_eq!(brain.frozen_learning(), json!({"memory_areas": [], "mappings": []}));
    wait_until(&mut brain, "a memory", |brain| {
        brain.memory_detail(&memory, None, None).unwrap()["total_memory_neuron_ids"] != 0
    });

    // Stopped again, so that the counts stay
    brain.freeze_area(&memory, true).unwrap();
    let detail = brain.memory_detail(&memory, Some(2), Some(9000)).unwrap();
    let count = |key: &str| detail[key].as_u64().unwrap();
    assert_eq!(
        count("short_term_neuron_count") + count("long_term_neuron_count"),
        count("total_memory_neuron_ids")
    );
    assert_eq!((count("page"), count("page_size"), count("upstream_cortical_area_count")), (2, 32, 1));
    assert_eq!((&detail["memory_neuron_ids"], &detail["has_more"]), (&json!([]), &json!(false)));
    assert_eq!(
        detail["upstream_cortical_area_indices"],
        json!([brain.area_properties(&source)["cortical_idx"]])
    );
    assert_eq!(detail["cortical_idx"], brain.area_properties(&memory)["cortical_idx"]);
    assert_eq!(
        detail["memory_parameters"],
        json!({"temporal_depth": 1, "longterm_mem_threshold": 100, "lifespan_growth_rate": 1.0, "init_lifespan": 9, "mp_learning_enabled": false})
    );
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn what_can_not_be_stopped_or_reset_is_refused_and_nothing_is_sent() {
    let (mut brain, layout) = brain();
    let area = fed(&layout);
    let nothing = base_64(&common::real_brain::id::<
        crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect,
    >(99, 1))
    .as_str()
    .to_string();
    let lonely = brain.create(&layout.region, [1, 1, 1], None).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let [from, to] = brain.mapping_pairs()[0].clone();
    brain.steps_sent();

    assert_eq!(brain.freeze_area(&area, true).unwrap_err(), "NotAMemoryArea");
    assert_eq!(brain.freeze_area(&nothing, true).unwrap_err(), "CorticalAreaNotFound");
    assert_eq!(brain.memory_detail(&area, None, None).unwrap_err(), "NotAMemoryArea");
    assert_eq!(brain.memory_detail(&nothing, None, None).unwrap_err(), "CorticalAreaNotFound");
    assert_eq!(brain.freeze_mapping(&from, &to, true).unwrap_err(), "MappingDoesNotLearn");
    assert_eq!(brain.freeze_mapping(&area, &lonely, true).unwrap_err(), "MappingNotFound");
    assert_eq!(brain.freeze_mapping(&nothing, &area, true).unwrap_err(), "CorticalAreaNotFound");
    assert_eq!(brain.is_mapping_frozen(&area, &lonely), Value::Null);
    assert_eq!(brain.is_mapping_frozen(&area, &nothing), Value::Null);
    assert_eq!(brain.is_mapping_frozen(&from, &to), false);
    assert_eq!(brain.reset_mapping_weights(&area, &lonely).unwrap_err(), "MappingNotFound");
    assert_eq!(brain.reset_incoming_weights(&[]).unwrap_err(), "EmptyAreaList");
    assert_eq!(brain.reset_incoming_weights(&[&area, &nothing]).unwrap_err(), "CorticalAreaNotFound");
    // Weights that never change have nothing to reset
    let reply = brain.reset_mapping_weights(&from, &to).unwrap();
    assert_eq!((&reply["synapses_reset"], &reply["weight"]), (&json!(0), &json!(1.0)));

    assert_eq!(brain.steps_sent(), 0);
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}
