#![cfg(feature = "std")]
//! Connections that a memory area makes itself, through the genome manager with a real burst engine behind it: adding, changing and removing
//! them with the JSON the Brain Visualizer sends. A refused call changes nothing and leaves the engine bursting

use super::common;

use common::real_brain::{base_64, genome, Layout, RealBrain, WAIT_LIMIT};
use serde_json::{json, Value};
use std::time::Instant;

struct Scene {
    brain: RealBrain,
    layout: Layout,
    /// Power feeds it, so it fires, and it feeds the memory area
    source: String,
    memory: String,
}

fn scene() -> Scene {
    let mut state = 7u64;
    let (genome, layout) = genome(4, 3, move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    });
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    // A memory that expires takes its links along, so a count of them could be 0
    brain.edit(&memory, json!({"neuron_init_lifespan": 1_000_000, "neuron_longterm_mem_threshold": 2_000_000})).unwrap();
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    brain.edit_mapping_properties(&source, &memory, json!([input_rule()])).unwrap();
    Scene {
        brain,
        layout,
        source,
        memory,
    }
}

fn input_rule() -> Value {
    json!({"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1})
}

/// What the Brain Visualizer sends for a new connection out of a memory area
fn learned_rule() -> Value {
    json!({
        "morphology_id": "associative_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true,
        "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 5, "synaptic_delay_bursts": 1
    })
}

fn changed(changes: Value) -> Value {
    let mut rule = learned_rule();
    rule.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
    rule
}

fn assert_has(rule: &Value, wanted: &Value) {
    for (key, value) in wanted.as_object().unwrap() {
        match (rule[key].as_f64(), value.as_f64()) {
            (Some(is), Some(wanted)) => assert_eq!(is, wanted, "{key} of {rule}"),
            _ => assert_eq!(&rule[key], value, "{key} of {rule}"),
        }
    }
}

/// How many links the connection holds
fn links(brain: &mut RealBrain, from: &str, to: &str) -> u64 {
    brain.reset_mapping_weights(from, to).unwrap()["synapses_reset"].as_u64().unwrap()
}

#[test]
fn a_learned_connection_is_added_changed_and_removed_while_the_brain_runs() {
    let Scene {
        mut brain, source, memory, ..
    } = scene();
    // The source of the memory area fires again and again, so its links are made soon
    let to = source;
    let (counts, pairs) = (brain.engine_counts(), brain.mapping_pairs());
    // Read before the mapping is there, as links can be made from then on
    let wired = brain.area_properties(&to)["incoming_synapse_count"].as_u64().unwrap();
    let reply = brain.edit_mapping_properties(&memory, &to, json!([learned_rule()])).unwrap();
    assert_eq!((&reply["apply_mode"], &reply["synapse_count"]), (&json!("rebuilt"), &json!(0)));
    assert!(brain.mapping_pairs().contains(&[memory.clone(), to.clone()]));
    assert_eq!(brain.mapping_pairs().len(), pairs.len() + 1);
    let rules = brain.mapping_rules(&memory, &to);
    assert_eq!(rules.len(), 1);
    assert_has(&rules[0], &learned_rule());
    assert_has(&rules[0], &json!({"plasticity_mode": "stdp"}));

    let read_before = brain.area_properties(&memory)["properties"].clone();
    // The brain runs, so synapses may have formed by the time it is read
    assert_eq!(read_before["associative_mappings"][&to]["synapse_limit"], 1_000_000);
    assert!(read_before["associative_mappings"][&to]["synapse_count"].is_u64());
    let start = Instant::now();
    while links(&mut brain, &memory, &to) == 0 {
        assert!(start.elapsed() < WAIT_LIMIT, "no link was made");
    }
    // Stopped, so that the number of links stays
    brain.freeze_area(&memory, true).unwrap();
    brain.freeze_mapping(&memory, &to, true).unwrap();
    let held = links(&mut brain, &memory, &to);
    assert!(held > 0);
    let learned = brain.area_properties(&memory)["properties"]["associative_mappings"][&to].clone();
    assert_eq!(learned, json!({"synapse_count": held, "synapse_limit": 1_000_000}));
    let rules = brain.mapping_rules(&memory, &to);
    // Learned synapses count wherever synapses are counted
    assert_eq!(brain.area_properties(&to)["incoming_synapse_count"], json!(wired + u64::from(held)));
    // The source is the key, and the area the memory plays it on is the value
    let twins = brain.area_properties(&memory)["properties"]["memory_twin_areas"].clone();
    let twin = twins[&to].as_str().expect("the source has a twin").to_string();
    assert!(brain.mapping_pairs().contains(&[memory.clone(), twin]));

    // What was read can be sent back
    let read = json!(rules);
    assert_eq!(brain.edit_mapping_properties(&memory, &to, read).unwrap()["apply_mode"], "in_place");
    // A number that is left out stays, as for every other connection
    let mut new = changed(json!({
        "postSynapticCurrent_multiplier": -2.0, "plasticity_constant": 4, "ltd_multiplier": 3, "plasticity_window": 11, "synaptic_delay_bursts": 6
    }));
    new.as_object_mut().unwrap().remove("ltp_multiplier");
    assert_eq!(
        brain.edit_mapping_properties(&memory, &to, json!([new])).unwrap()["apply_mode"],
        "in_place"
    );
    let rules = brain.mapping_rules(&memory, &to);
    assert_has(&rules[0], &new);
    assert_has(&rules[0], &json!({"ltp_multiplier": 1}));
    // The links stay, and so does the switch
    assert_eq!(links(&mut brain, &memory, &to), held);
    assert_eq!(brain.is_mapping_frozen(&memory, &to), true);

    brain.edit_mapping_properties(&memory, &to, json!([])).unwrap();
    assert_eq!((brain.engine_counts(), brain.mapping_pairs()), (counts, pairs.clone()));
    assert!(brain.mapping_rules(&memory, &to).is_empty());
    brain.edit_mapping_properties(&memory, &to, json!([learned_rule()])).unwrap();
    assert_eq!(links(&mut brain, &memory, &to), 0, "it starts empty");
    assert_eq!(brain.is_mapping_frozen(&memory, &to), false);
    brain.delete_mapping(&memory, &to).unwrap();
    assert_eq!((brain.engine_counts(), brain.mapping_pairs()), (counts, pairs));
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

/// Two memory areas can have both: one watches the other, and makes links to it
#[test]
fn a_memory_input_and_a_learned_connection_between_the_same_areas_are_two_rules() {
    let Scene {
        mut brain, layout, memory, ..
    } = scene();
    let second = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain.edit_mapping_properties(&memory, &second, json!([learned_rule()])).unwrap();
    // The input can't be added in the call that keeps the learned connection
    let error = brain
        .edit_mapping_properties(&memory, &second, json!([learned_rule(), input_rule()]))
        .unwrap_err();
    assert_eq!(error, "MemoryConnectionsOneAtATime");
    brain.delete_mapping(&memory, &second).unwrap();

    brain.edit_mapping_properties(&memory, &second, json!([input_rule()])).unwrap();
    let both = json!([learned_rule(), input_rule()]);
    brain.edit_mapping_properties(&memory, &second, both).unwrap();
    assert_eq!(brain.mapping_rules(&memory, &second).len(), 2);
    assert_eq!(
        brain.mapping_pairs().iter().filter(|[from, to]| (from, to) == (&memory, &second)).count(),
        1
    );
    let error = brain.edit_mapping_properties(&memory, &second, json!([learned_rule()])).unwrap_err();
    assert_eq!(error, "MemoryConnectionsOneAtATime");
    // Without the learned one, that one goes and the input stays
    brain.edit_mapping_properties(&memory, &second, json!([input_rule()])).unwrap();
    assert_has(&brain.mapping_rules(&memory, &second)[0], &input_rule());
    assert_eq!(brain.mapping_rules(&memory, &second).len(), 1);
    brain.delete_mapping(&memory, &second).unwrap();
    assert!(brain.mapping_rules(&memory, &second).is_empty());
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn what_a_learned_connection_does_not_have_is_refused_and_changes_nothing() {
    let Scene {
        mut brain,
        layout,
        source,
        memory,
    } = scene();
    let id = |number: usize| base_64(&layout.areas[number].0).as_str().to_string();
    let to = id(2);
    brain.edit_mapping_properties(&memory, &to, json!([learned_rule()])).unwrap();
    let state = |brain: &mut RealBrain| (brain.engine_counts(), brain.mapping_pairs(), brain.mapping_rules(&memory, &to));
    let before = state(&mut brain);
    let ordinary = changed(json!({"morphology_id": "All to All"}));
    let without_window = {
        let mut rule = learned_rule();
        rule.as_object_mut().unwrap().remove("plasticity_window");
        rule
    };
    for (from, to, rules, wanted) in [
        (&memory, &to, json!([learned_rule(), learned_rule()]), "OneLearnedConnection"),
        (&memory, &to, json!([learned_rule(), ordinary]), "InvalidMapping"),
        (&memory, &to, json!([ordinary]), "InvalidMapping"),
        (
            &memory,
            &to,
            json!([changed(json!({"plasticity_flag": false}))]),
            "LearnedConnectionMustLearn",
        ),
        (&memory, &to, json!([learned_rule(), input_rule()]), "MemoryConnectionsOneAtATime"),
        (&memory, &to, json!([changed(json!({"modulators": ["dopamine"]}))]), "UnknownModulator"),
        (
            &memory,
            &to,
            json!([changed(json!({"synaptic_delay_bursts": 0}))]),
            "UnsupportedSynapticDelay",
        ),
        (&memory, &to, json!([changed(json!({"plasticity_window": 0}))]), "InvalidPlasticityWindow"),
        (&memory, &to, json!([changed(json!({"plasticity_eta": 0.0}))]), "InvalidPlasticityEta"),
        // A new one has nothing to take a number from
        (&memory, &id(3), json!([without_window]), "MissingPlasticityWindow"),
        // Only a memory area makes connections itself
        (&source, &id(3), json!([learned_rule()]), "InvalidMapping"),
    ] {
        let error = brain.edit_mapping_properties(from, to, rules.clone()).unwrap_err();
        assert_eq!(error, wanted, "{rules}");
        assert_eq!(state(&mut brain), before, "{rules} changed something");
        assert!(brain.is_bursting() && !brain.is_paused(), "{rules} stopped the brain");
    }
    // For the one that is there the number stays
    brain.edit_mapping_properties(&memory, &to, json!([without_window])).unwrap();
    assert_eq!(state(&mut brain), before);
    brain.stop();
}
