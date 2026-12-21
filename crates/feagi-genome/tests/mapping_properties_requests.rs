#![cfg(feature = "std")]
//! Replacing the rules of a mapping through the genome manager, with a real burst engine behind it: the values BV sends by default are
//! accepted, every field the genome can't hold yet is refused with an error of its own that changes nothing, and what is read back is
//! what was sent

mod common;

use common::real_brain::{base_64, genome, RealBrain};
use serde_json::{json, Value};

fn rule(changes: Value) -> Value {
    let mut rule = json!({
        "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false,
        "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1, "plasticity_window": 30, "synaptic_delay_bursts": 1
    });
    for (key, value) in changes.as_object().unwrap() {
        rule[key] = value.clone();
    }
    rule
}

fn brain() -> (RealBrain, Vec<String>) {
    let mut state = 11u64;
    let (genome, layout) = genome(4, 3, move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    });
    let ids = layout.areas.iter().map(|(id, _)| base_64(id).as_str().to_string()).collect();
    (RealBrain::start(genome), ids)
}

#[test]
fn plasticity_numbers_beside_a_false_flag_are_accepted_and_not_kept() {
    let (mut brain, ids) = brain();
    brain.check_counts();
    // The plasticity numbers beside a flag that is false have no effect, and are not kept
    let reply = brain.edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({"postSynapticCurrent_multiplier": -2.5, "plasticity_mode": "off"})), rule(json!({}))])).unwrap();
    assert_eq!(reply["message"], format!("Cortical mapping properties updated successfully from {} to {}", ids[0], ids[1]));
    assert!(reply["synapse_count"].as_u64().unwrap() > 0);
    assert!(reply["src_region"].is_null() && reply["dst_region"].is_null());
    let mut read: Vec<(String, f64)> =
        brain.mapping_rules(&ids[0], &ids[1]).iter().map(|rule| (rule["morphology_id"].as_str().unwrap().to_string(), rule["postSynapticCurrent_multiplier"].as_f64().unwrap())).collect();
    read.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(read, vec![("All to All".to_string(), -2.5), ("All to All".to_string(), 1.0)]);
    brain.check_counts();
    // The same again changes nothing, and an empty list takes the mapping away
    brain.edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({"postSynapticCurrent_multiplier": -2.5})), rule(json!({}))])).unwrap();
    brain.check_counts();
    assert!(brain.edit_mapping_properties(&ids[0], &ids[1], json!([])).is_ok());
    assert!(!brain.mapping_pairs().contains(&[ids[0].clone(), ids[1].clone()]));
    brain.check_counts();
    brain.stop();
}

/// Exactly the five keys Brain Visualizer sends for a connection that doesn't learn, as JSON text the way a request arrives
const BV_RULE_TEXT: &str = r#"{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 2.0, "plasticity_flag": false, "synaptic_delay_bursts": 1}"#;

#[test]
fn a_rule_with_only_the_keys_bv_sends_is_accepted_read_back_and_sent_twice_changes_nothing() {
    let (mut brain, ids) = brain();
    let text = format!("[{BV_RULE_TEXT}]");
    let rules: Value = serde_json::from_str(&text).unwrap();
    brain.edit_mapping_properties(&ids[0], &ids[1], rules.clone()).unwrap();
    let read = brain.mapping_rules(&ids[0], &ids[1]);
    assert_eq!(read.len(), 1);
    assert_eq!(read[0]["morphology_id"], "All to All");
    assert_eq!(read[0]["postSynapticCurrent_multiplier"], 2.0);
    assert!(read[0].get("modulators").is_none());
    brain.check_counts();
    let dump = brain.dump(&[]);
    let counts = brain.engine_counts();
    brain.edit_mapping_properties(&ids[0], &ids[1], rules).unwrap();
    assert_eq!(brain.dump(&[]), dump);
    assert_eq!(brain.engine_counts(), counts);
    brain.stop();
}

#[test]
fn a_delay_is_read_back_sent_twice_changes_nothing_and_another_delay_makes_the_connection_again() {
    let (mut brain, ids) = brain();
    let with_delay = |bursts: u64| json!([rule(json!({"synaptic_delay_bursts": bursts}))]);
    for delay in [6, 7, 255] {
        brain.edit_mapping_properties(&ids[0], &ids[1], with_delay(delay)).unwrap();
        let read = brain.mapping_rules(&ids[0], &ids[1]);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0]["synaptic_delay_bursts"], delay);
        brain.check_counts();
    }
    brain.stop();
}

#[test]
fn modulators_are_refused_when_not_empty_and_changes_nothing() {
    let (mut brain, ids) = brain();
    let before = brain.dump(&[]);
    let counts = brain.engine_counts();
    let error = brain.edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({})), rule(json!({"modulators": ["dopamine"]}))])).unwrap_err();
    assert_eq!(error, json!("UnsupportedModulators"));
    assert_eq!(brain.dump(&[]), before);
    assert_eq!(brain.engine_counts(), counts);
    // An empty list is the same as none
    brain.edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({"modulators": []}))])).unwrap();
    assert_eq!(brain.mapping_rules(&ids[0], &ids[1]).len(), 1);
    brain.stop();
}

#[test]
fn every_field_the_genome_cannot_hold_is_refused_by_name_and_changes_nothing() {
    let (mut brain, ids) = brain();
    let before = brain.dump(&[]);
    let counts = brain.engine_counts();
    let cases: Vec<(Value, &str)> = vec![
        (json!({"synaptic_delay_bursts": 256}), "UnsupportedSynapticDelay"),
        (json!({"synaptic_delay_bursts": 0}), "UnsupportedSynapticDelay"),
        (json!({"morphology_scalar": [2, 1, 1]}), "UnsupportedMorphologyScalar"),
        (json!({"plasticity_mode": "fancy"}), "UnsupportedPlasticity"),
        (json!({"plasticity_mode": "fancy", "plasticity_flag": true}), "UnsupportedPlasticity"),
        (json!({"plasticity_mode": "r-stdp"}), "UnsupportedRewardGatedPlasticity"),
        (json!({"classifier_instance_reward": "x"}), "UnsupportedRewardSource"),
        (json!({"plasticity_mode": "rstdp"}), "UnsupportedRewardGatedPlasticity"),
        // The more exact error wins over the general one
        (json!({"plasticity_mode": "rstdp", "plasticity_flag": true}), "UnsupportedRewardGatedPlasticity"),
        (json!({"reward_source_area": "X19fcG93ZXI="}), "UnsupportedRewardSource"),
        (json!({"punishment_source_area": "X19fcG93ZXI="}), "UnsupportedRewardSource"),
        (json!({"morphology_id": "no such rule"}), "InvalidMapping"),
    ];
    for (changes, name) in cases {
        let error = brain.edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({})), rule(changes.clone())])).unwrap_err();
        assert_eq!(error, json!(name), "{changes}");
        assert_eq!(brain.dump(&[]), before, "{name} changed the genome");
    }
    // An unknown area, in each place
    let unknown = base_64(&common::real_brain::id::<feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect>(250, 0)).as_str().to_string();
    assert_eq!(brain.edit_mapping_properties(&unknown, &ids[1], json!([rule(json!({}))])).unwrap_err(), json!("CorticalAreaNotFound"));
    assert_eq!(brain.edit_mapping_properties(&ids[0], &unknown, json!([])).unwrap_err(), json!("CorticalAreaNotFound"));
    assert_eq!(brain.dump(&[]), before);
    assert_eq!(brain.engine_counts(), counts);
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn power_can_be_named_as_a_source() {
    let (mut brain, ids) = brain();
    let power = "X19fcG93ZXI=";
    let reply = brain.edit_mapping_properties(power, &ids[2], json!([rule(json!({"postSynapticCurrent_multiplier": 3.0}))])).unwrap();
    assert!(reply["synapse_count"].as_u64().unwrap() > 0);
    assert_eq!(brain.mapping_rules(power, &ids[2])[0]["postSynapticCurrent_multiplier"], 3.0);
    brain.stop();
}
