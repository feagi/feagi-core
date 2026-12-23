#![cfg(feature = "std")]
//! Changing, renaming and deleting morphologies with a real burst engine behind the genome. The mappings that use one are connected anew, and
//! the engine holds the synapses the genome says

mod common;

use common::real_brain::{base_64, genome, Layout, RealBrain};
use feagi_basis::parallelism::block_on_thread;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use serde_json::{json, Value};

fn brain() -> (RealBrain, Layout) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), layout)
}

/// A call on a morphology, answered as JSON
fn ask(brain: &mut RealBrain, request: MorphologyRequests) -> Value {
    serde_json::to_value(block_on_thread(brain.requesters.morphology.make_request(request)).unwrap()).unwrap()
}

fn parameters_of(parameters: Value) -> MorphologyParameters {
    serde_json::from_value(parameters).unwrap()
}

fn create(brain: &mut RealBrain, name: &str, vectors: Value) -> Value {
    ask(
        brain,
        MorphologyRequests::CreateMorphology(CreateMorphologyFeagiRequestMessage { change_agent_id: None,
            morphology_name: name.to_string(),
            morphology_type: "vectors".to_string(),
            morphology_parameters: parameters_of(json!({"vectors": vectors})),
        }),
    )
}

fn edit(brain: &mut RealBrain, name: &str, kind: &str, parameters: Value) -> Value {
    ask(
        brain,
        MorphologyRequests::EditMorphology(EditMorphologyFeagiRequestMessage { change_agent_id: None,
            morphology_name: name.to_string(),
            morphology_type: kind.to_string(),
            morphology_parameters: parameters_of(parameters),
        }),
    )
}

fn rename(brain: &mut RealBrain, from: &str, to: &str) -> Value {
    ask(
        brain,
        MorphologyRequests::EditRename(EditRenameFeagiRequestMessage { change_agent_id: None,
            old_morphology_id: from.to_string(),
            new_morphology_id: to.to_string(),
        }),
    )
}

fn delete(brain: &mut RealBrain, name: &str) -> Value {
    ask(
        brain,
        MorphologyRequests::DeleteMorphology(DeleteMorphologyFeagiRequestMessage { change_agent_id: None,
            morphology_name: name.to_string(),
        }),
    )
}

fn usage(brain: &mut RealBrain, name: &str) -> Value {
    ask(
        brain,
        MorphologyRequests::CreateMorphologyUsage(CreateMorphologyUsageFeagiRequestMessage {
            morphology_name: name.to_string(),
        }),
    )["usage"]
        .clone()
}

fn definition(brain: &mut RealBrain, name: &str) -> Value {
    ask(
        brain,
        MorphologyRequests::CreateMorphologyProperties(CreateMorphologyPropertiesFeagiRequestMessage {
            morphology_name: name.to_string(),
        }),
    )
}

/// The rules of a mapping, sorted, as they have no order of their own
fn rules_of(brain: &mut RealBrain, from: &str, to: &str) -> Vec<Value> {
    let mut rules = brain.mapping_rules(from, to);
    rules.sort_by_key(|rule| rule.to_string());
    rules
}

fn synapses(brain: &mut RealBrain) -> usize {
    let request = ConnectomeRequests::ReadSynapseCount(ReadSynapseCountFeagiRequestMessage {});
    let ConnectomeResponses::ReadSynapseCount(Ok(count)) = block_on_thread(brain.requesters.connectome.make_request(request)).unwrap() else {
        panic!("no count")
    };
    let count = count.count as usize;
    assert_eq!(count, brain.engine_counts().1, "synapses of the genome and of the engine");
    count
}

#[test]
fn an_edited_morphology_connects_every_mapping_that_uses_it_anew() {
    let (mut brain, layout) = brain();
    let area = |brain: &mut RealBrain| {
        brain.create(&layout.region, [4, 1, 1], None).unwrap()["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let [a, b, c] = [area(&mut brain), area(&mut brain), area(&mut brain)];
    let before = synapses(&mut brain);

    assert_eq!(create(&mut brain, "step", json!([[0, 0, 0]])), json!({"status": "success"}));
    assert_eq!(definition(&mut brain, "step")["class"], "custom");
    assert_eq!(definition(&mut brain, "All to All")["class"], "core");
    assert_eq!(usage(&mut brain, "step"), json!([]));
    let plain = json!({"morphology_id": "step", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": -2, "plasticity_flag": false, "synaptic_delay_bursts": 3});
    let learning = json!({"morphology_id": "step", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": true, "plasticity_constant": 5, "ltp_multiplier": 2, "ltd_multiplier": 1, "plasticity_window": 3});
    let other = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false});
    // One mapping that uses it alone, and one that uses it twice beside another rule
    brain.edit_mapping_properties(&a, &b, json!([plain])).unwrap();
    brain.edit_mapping_properties(&b, &c, json!([learning, other, plain])).unwrap();
    assert_eq!(synapses(&mut brain), before + 4 + 4 + 16 + 4);
    let mut pairs = vec![json!([a, b]), json!([b, c]), json!([b, c])];
    pairs.sort_by_key(|pair| pair.to_string());
    assert_eq!(usage(&mut brain, "step"), json!(pairs));
    let rules = [rules_of(&mut brain, &a, &b), rules_of(&mut brain, &b, &c)];

    // One voxel further, which the last one has not: three synapses for each use
    assert_eq!(
        edit(&mut brain, "step", "vectors", json!({"vectors": [[1, 0, 0]]})),
        json!({"status": "success"})
    );
    assert_eq!(definition(&mut brain, "step")["parameters"], json!({"vectors": [[1, 0, 0]]}));
    assert_eq!(synapses(&mut brain), before + 3 + 3 + 16 + 3);
    // Weights, delays and plasticity settings stay
    assert_eq!([rules_of(&mut brain, &a, &b), rules_of(&mut brain, &b, &c)], rules);

    // Of another type, with the same name
    assert_eq!(
        edit(&mut brain, "step", "patterns", json!({"patterns": [[["*", "*", "*"], [0, 0, 0]]]})),
        json!({"status": "success"})
    );
    assert_eq!(definition(&mut brain, "step")["type"], "patterns");
    assert_eq!(synapses(&mut brain), before + 4 + 4 + 16 + 4);
    assert_eq!(usage(&mut brain, "step"), json!(pairs));
    assert_eq!([rules_of(&mut brain, &a, &b), rules_of(&mut brain, &b, &c)], rules);

    // Refused, and nothing changes
    let steps = brain.steps_sent();
    assert!(steps > 0);
    for (name, kind, parameters, wanted) in [
        ("none", "vectors", json!({"vectors": [[0, 0, 0]]}), json!("MorphologyNotFound")),
        ("All to All", "vectors", json!({"vectors": [[0, 0, 0]]}), json!("MorphologyBuiltIn")),
        ("step", "functions", json!({}), json!("UnknownMorphologyType")),
        ("step", "vectors", json!({"vectors": [[0, 0]]}), json!("InvalidParameters")),
        ("step", "patterns", json!({"patterns": [1]}), json!("PatternsWrongShape")),
        ("step", "composite", json!({}), json!("NotImplemented")),
    ] {
        assert_eq!(edit(&mut brain, name, kind, parameters), wanted);
    }
    assert_eq!(delete(&mut brain, "step"), json!("MorphologyInUse"));
    assert_eq!(brain.steps_sent(), 0);

    // The mappings follow a new name
    assert_eq!(
        rename(&mut brain, "step", " stride "),
        json!({"status": "success", "old_morphology_id": "step", "new_morphology_id": "stride"})
    );
    assert_eq!(brain.mapping_rules(&a, &b)[0]["morphology_id"], "stride");
    for (from, to, wanted) in [
        ("step", "x", "MorphologyNotFound"),
        ("All to All", "x", "MorphologyBuiltIn"),
        ("stride", " ", "BlankName"),
        ("stride", "All to All", "MorphologyIdTaken"),
    ] {
        assert_eq!(rename(&mut brain, from, to), json!(wanted));
    }

    // Deleted once nothing uses it
    brain.delete_mapping(&a, &b).unwrap();
    assert_eq!(delete(&mut brain, "stride"), json!("MorphologyInUse"));
    brain.delete_mapping(&b, &c).unwrap();
    assert_eq!(delete(&mut brain, "stride"), json!({"status": "success"}));
    for (name, wanted) in [("stride", "MorphologyNotFound"), ("All to All", "MorphologyBuiltIn")] {
        assert_eq!(delete(&mut brain, name), json!(wanted));
    }
    assert_eq!(synapses(&mut brain), before);
    // The areas of the genome are untouched
    assert!(brain.geometry().get(base_64(&layout.areas[0].0).as_str()).is_some());
    brain.stop();
}
