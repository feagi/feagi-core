#![cfg(feature = "std")]
//! What the Studio Trainer reads to change a setting of a mapping, through the genome manager with a real burst engine behind it: the rules
//! in the area properties are those of the mapping calls, and the rule schema names exactly the values an edit accepts

use super::common;

use common::real_brain::{base_64, genome, RealBrain};
use serde_json::{json, Value};

fn brain() -> (RealBrain, Vec<String>) {
    let mut state = 23u64;
    let (genome, layout) = genome(5, 6, move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    });
    let ids = layout.areas.iter().map(|(id, _)| base_64(id).as_str().to_string()).collect();
    (RealBrain::start(genome), ids)
}

/// A rule that learns, with `key` set to `value`
fn rule_with(key: &str, value: &Value) -> Value {
    let mut rule = json!({
        "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1,
        "plasticity_flag": true, "plasticity_mode": "stdp", "plasticity_constant": 5, "ltp_multiplier": 2, "ltd_multiplier": 1, "plasticity_window": 3,
        "eligibility_decay_bursts": 0, "plasticity_eta": 1.0, "one_sided_firing": "decrement"
    });
    rule[key] = value.clone();
    rule
}

#[test]
fn the_area_properties_hold_the_rules_to_every_destination() {
    let (mut brain, ids) = brain();
    brain
        .edit_mapping_properties(&ids[0], &ids[1], json!([rule_with("plasticity_window", &json!(9))]))
        .unwrap();
    let pairs = brain.mapping_pairs();
    assert!(pairs.contains(&[ids[0].clone(), ids[1].clone()]));
    let mut found = 0;
    for from in &ids {
        let area = brain.area_properties(from);
        assert_eq!(area["cortical_id"], json!(from), "the properties are at the top level");
        let rules = area["properties"]["cortical_mapping_dst"].as_object().unwrap();
        for (to, rules) in rules {
            assert!(pairs.contains(&[from.clone(), to.clone()]), "{from} to {to} is not mapped");
            assert_eq!(rules, &json!(brain.mapping_rules(from, to)), "{from} to {to}");
            found += 1;
        }
    }
    let between_these = pairs.iter().filter(|[from, _]| ids.contains(from)).count();
    assert_eq!(found, between_these, "every mapping from these areas is in their properties");
    // Gone with the mapping
    brain.delete_mapping(&ids[0], &ids[1]).unwrap();
    assert!(brain.area_properties(&ids[0])["properties"]["cortical_mapping_dst"]
        .get(&ids[1])
        .is_none());
    brain.stop();
}

#[test]
fn the_schema_has_the_shape_the_trainer_reads() {
    let (mut brain, _) = brain();
    let schema = brain.rule_schema();
    assert_eq!(
        schema["ltp_multiplier"],
        json!({"type": "integer", "min": -128.0, "max": 127.0, "default": null, "plasticity_only": true})
    );
    assert_eq!(
        schema["plasticity_eta"],
        json!({"type": "number", "min": 0.0, "min_exclusive": true, "max": f64::from(f32::MAX), "default": 1.0, "plasticity_only": true})
    );
    assert_eq!(
        schema["plasticity_mode"],
        json!({"type": "string", "min": null, "max": null, "default": "stdp", "enum": ["off", "stdp"], "plasticity_only": true})
    );
    assert_eq!(
        schema["morphology_id"],
        json!({"type": "string", "min": null, "max": null, "default": null, "plasticity_only": false})
    );
    brain.stop();
}

/// Each limit of the schema is accepted by an edit, and the next value past it is refused
#[test]
fn an_edit_accepts_what_the_schema_says_and_refuses_the_rest() {
    let (mut brain, ids) = brain();
    let (from, to) = (ids[0].clone(), ids[1].clone());
    let schema = brain.rule_schema();
    // Every field of a rule that is read back is described
    brain
        .edit_mapping_properties(&from, &to, json!([rule_with("max_weight", &json!(4.0))]))
        .unwrap();
    for key in brain.mapping_rules(&from, &to)[0].as_object().unwrap().keys() {
        assert!(schema.get(key).is_some(), "{key} is read back but not described");
    }

    for (key, field) in schema.as_object().unwrap() {
        let mut accepted: Vec<Value> = Vec::new();
        let mut refused: Vec<Value> = Vec::new();
        let is_whole = field["type"] == "integer";
        let number = |value: f64| if is_whole { json!(value as i64) } else { json!(value) };
        if let Some(min) = field["min"].as_f64() {
            if field.get("min_exclusive").is_some() {
                refused.push(number(min));
            } else {
                accepted.push(number(min));
                // A field that can't be written below 0 has no such value to refuse
                if min > 0.0 || key.ends_with("_multiplier") {
                    refused.push(number(min - 1.0));
                }
            }
        }
        if let Some(max) = field["max"].as_f64() {
            accepted.push(number(max));
            refused.push(number(if is_whole { max + 1.0 } else { max * 2.0 }));
        }
        for text in field.get("enum").and_then(Value::as_array).into_iter().flatten() {
            accepted.push(text.clone());
            refused.push(json!(format!("{}x", text.as_str().unwrap())));
        }
        for value in accepted {
            // From the same rule each time, so that only this field changes
            brain
                .edit_mapping_properties(&from, &to, json!([rule_with("max_weight", &json!(4.0))]))
                .unwrap();
            let mut rule = rule_with("max_weight", &json!(4.0));
            rule[key] = value.clone();
            let reply = brain
                .edit_mapping_properties(&from, &to, json!([rule]))
                .unwrap_or_else(|error| panic!("{key} = {value}: {error}"));
            if field["plasticity_only"] == json!(true) {
                assert_eq!(reply["apply_mode"], "in_place", "{key} = {value}");
            }
        }
        for value in refused {
            assert!(
                brain.edit_mapping_properties(&from, &to, json!([rule_with(key, &value)])).is_err(),
                "{key} = {value} was accepted"
            );
        }
        // The default is what leaving the field out gives
        if !field["default"].is_null() && key != "plasticity_flag" {
            let mut rule = rule_with(key, &field["default"]);
            brain.edit_mapping_properties(&from, &to, json!([rule.clone()])).unwrap();
            let written = brain.mapping_rules(&from, &to);
            rule.as_object_mut().unwrap().remove(key);
            brain.edit_mapping_properties(&from, &to, json!([rule])).unwrap();
            assert_eq!(brain.mapping_rules(&from, &to), written, "{key} left out");
        }
    }
    brain.check_counts();
    brain.stop();
}
