#![cfg(feature = "std")]
//! Replacing the rules of a mapping with rules that learn, through the genome manager with a real burst engine behind it: what Brain
//! Visualizer sends is accepted, the numbers come back as typed, a change of only the plasticity settings keeps what the synapses learned
//! (the checksum of every weight and trace is the same before and after the call, in every burst the engine runs), numbers left out keep
//! the stored value, and each refusal names its field and changes nothing

mod common;

use common::real_brain::{base_64, genome, RealBrain, WeightsOfBurst};
use serde_json::{json, Value};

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

/// A pair that has no mapping, so that its bundles are the first the engine gives out
fn unmapped_pair(brain: &mut RealBrain, ids: &[String]) -> (String, String) {
    let pairs = brain.mapping_pairs();
    for from in ids {
        for to in ids {
            if !pairs.contains(&[from.clone(), to.clone()]) {
                return (from.clone(), to.clone());
            }
        }
    }
    panic!("every pair is mapped");
}

/// Exactly the keys Brain Visualizer sends for a connection that learns, with its decimals, as JSON text the way a request arrives
const BV_LEARNING_TEXT: &str = r#"[{"ltd_multiplier":1.0,"ltp_multiplier":2.0,"morphology_id":"All to All","morphology_scalar":[1,1,1],"plasticity_constant":5.0,"plasticity_flag":true,"plasticity_window":3,"postSynapticCurrent_multiplier":1.0,"synaptic_delay_bursts":1}]"#;
const BV_LEARNING_STDP_TEXT: &str = r#"[{"ltd_multiplier":1.0,"ltp_multiplier":2.0,"morphology_id":"All to All","morphology_scalar":[1,1,1],"plasticity_constant":5.0,"plasticity_flag":true,"plasticity_mode":"stdp","plasticity_window":3,"postSynapticCurrent_multiplier":1.0,"synaptic_delay_bursts":1}]"#;
/// The five keys of a connection that doesn't learn
const BV_ORDINARY_TEXT: &str = r#"[{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1}]"#;

/// A rule that learns as the area properties give it, with `changes` applied. A null removes a key
fn learning_rule(changes: Value) -> Value {
    let mut rule = json!({
        "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true, "plasticity_constant": 5.0,
        "ltp_multiplier": 2.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1
    });
    for (key, value) in changes.as_object().unwrap() {
        if value.is_null() {
            rule.as_object_mut().unwrap().remove(key);
        } else {
            rule[key] = value.clone();
        }
    }
    rule
}

fn fixed_rule(multiplier: f64) -> Value {
    json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": multiplier, "plasticity_flag": false, "synaptic_delay_bursts": 1})
}

/// The numbers a rule reads back with
fn numbers(rule: &Value) -> [Value; 4] {
    ["plasticity_constant", "ltp_multiplier", "ltd_multiplier", "plasticity_window"].map(|key| rule[key].clone())
}

/// Checks that the weights went through the bursts in `bursts` without a jump: every burst starts with what the one before it ended with,
/// and the number of synapses that learn is the same
fn assert_weights_continue(bursts: &[WeightsOfBurst], what: &str) {
    assert!(!bursts.is_empty(), "{what}: no bursts to look at");
    for pair in bursts.windows(2) {
        assert_eq!(pair[0].synapses, pair[1].synapses, "{what}: the number of synapses that learn changed");
        assert_eq!(pair[0].after, pair[1].before, "{what}: the weights jumped between two bursts");
    }
}

/// Waits until the weights have moved in some burst, as the synapses learn
fn wait_until_learned(brain: &mut RealBrain) {
    let start = std::time::Instant::now();
    loop {
        let bursts = brain.weights_of_next_bursts(20);
        if bursts.iter().any(|burst| burst.before != burst.after) {
            return;
        }
        assert!(start.elapsed() < common::real_brain::WAIT_LIMIT, "the weights never moved");
    }
}

//region What BV sends

#[test]
fn what_bv_sends_is_accepted_read_back_as_typed_and_sent_twice_the_second_sends_no_step() {
    let (mut brain, ids) = brain();
    let (from, to) = (ids[0].clone(), ids[0].clone());
    for (name, text) in [("learning", BV_LEARNING_TEXT), ("learning, stdp", BV_LEARNING_STDP_TEXT)] {
        let reply = brain
            .edit_mapping_properties_text(&from, &to, text)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let read = brain.mapping_rules(&from, &to);
        assert_eq!(read.len(), 1, "{name}");
        // The decimals come back as whole numbers
        assert_eq!(numbers(&read[0]), [json!(5), json!(2), json!(1), json!(3)], "{name}");
        assert_eq!(read[0]["plasticity_flag"], true);
        assert_eq!(read[0]["plasticity_mode"], "stdp");
        assert_eq!(read[0]["plasticity_eta"], 1.0);
        assert_eq!(read[0]["one_sided_firing"], "decrement");
        assert_eq!(read[0]["eligibility_decay_bursts"], 0);
        assert!(read[0].get("max_weight").is_none());
        assert!(reply["synapse_count"].as_u64().unwrap() > 0);
        brain.check_counts();
        // Sent again, it sends no step
        brain.steps_sent();
        let again = brain.edit_mapping_properties_text(&from, &to, text).unwrap();
        assert_eq!(again["apply_mode"], "in_place", "{name}");
        assert_eq!(brain.steps_sent(), 0, "{name}: the second call sent steps");
        assert_eq!(brain.mapping_rules(&from, &to), read);
    }
    // The first one with this pair made it, as a rebuild
    let (mut other, ids) = self::brain();
    let (from, to) = unmapped_pair(&mut other, &ids);
    assert_eq!(
        other.edit_mapping_properties_text(&from, &to, BV_LEARNING_TEXT).unwrap()["apply_mode"],
        "rebuilt"
    );
    other.stop();

    // The ordinary five keys switch learning off where it stands, and the same again sends nothing
    brain.steps_sent();
    let off = brain.edit_mapping_properties_text(&from, &to, BV_ORDINARY_TEXT).unwrap();
    assert_eq!(off["apply_mode"], "in_place");
    assert_eq!(brain.steps_sent(), 1);
    let read = brain.mapping_rules(&from, &to);
    assert_eq!(
        (read[0]["plasticity_flag"].clone(), read[0]["plasticity_mode"].clone()),
        (json!(false), json!("off"))
    );
    assert_eq!(numbers(&read[0]), [json!(5), json!(2), json!(1), json!(3)], "the other settings stay");
    assert_eq!(
        brain.edit_mapping_properties_text(&from, &to, BV_ORDINARY_TEXT).unwrap()["apply_mode"],
        "in_place"
    );
    assert_eq!(brain.steps_sent(), 0);
    // And learning again is one step too
    assert_eq!(
        brain.edit_mapping_properties_text(&from, &to, BV_LEARNING_TEXT).unwrap()["apply_mode"],
        "in_place"
    );
    assert_eq!(brain.steps_sent(), 1);
    brain.check_counts();
    // An empty list takes the mapping away, which is a rebuild
    assert_eq!(brain.edit_mapping_properties(&from, &to, json!([])).unwrap()["apply_mode"], "rebuilt");
    brain.stop();
}

//endregion

//region Weights

/// Settings changed one at a time, and what is left of the weights straight after the call: the checksum of every weight and trace is the one
/// the burst before the call ended with, and learning goes on afterwards (or stops, for mode off)
#[test]
fn a_change_of_only_plasticity_settings_keeps_what_was_learned_and_learning_goes_on() {
    let (mut brain, ids) = brain();
    let (from, to) = (ids[0].clone(), ids[0].clone());
    brain.edit_mapping_properties(&from, &to, json!([learning_rule(json!({}))])).unwrap();
    wait_until_learned(&mut brain);
    let synapse_count = brain.mapping_rules(&from, &to).len();
    assert_eq!(synapse_count, 1);

    // Each change is a rule as the area properties give it, with one setting changed
    let changes: Vec<(&str, Value, bool)> = vec![
        ("window", json!({"plasticity_window": 6}), true),
        ("constant", json!({"plasticity_window": 6, "plasticity_constant": 9.0}), true),
        (
            "ltp",
            json!({"plasticity_window": 6, "plasticity_constant": 9.0, "ltp_multiplier": 3.0}),
            true,
        ),
        (
            "ltd",
            json!({"plasticity_window": 6, "plasticity_constant": 9.0, "ltp_multiplier": 3.0, "ltd_multiplier": 2.0}),
            true,
        ),
        (
            "eta",
            json!({"plasticity_window": 6, "plasticity_constant": 9.0, "ltp_multiplier": 3.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5}),
            true,
        ),
        (
            "max weight",
            json!({"plasticity_window": 6, "plasticity_constant": 9.0, "ltp_multiplier": 3.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5, "max_weight": 1000.0}),
            true,
        ),
        (
            "one sided firing",
            json!({"plasticity_window": 6, "plasticity_constant": 9.0, "ltp_multiplier": 3.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5, "max_weight": 1000.0, "one_sided_firing": "IGNORE"}),
            true,
        ),
        // The same steps by other numbers: 9 x 3 is 27, and so is 27 x 1
        (
            "same steps, other numbers",
            json!({"plasticity_window": 6, "plasticity_constant": 27.0, "ltp_multiplier": 1.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5, "max_weight": 1000.0, "one_sided_firing": "ignore"}),
            true,
        ),
        (
            "mode off",
            json!({"plasticity_window": 6, "plasticity_constant": 27.0, "ltp_multiplier": 1.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5, "max_weight": 1000.0, "one_sided_firing": "ignore", "plasticity_mode": "off"}),
            false,
        ),
        (
            "off to on",
            json!({"plasticity_window": 6, "plasticity_constant": 27.0, "ltp_multiplier": 1.0, "ltd_multiplier": 2.0, "plasticity_eta": 0.5, "max_weight": 1000.0, "one_sided_firing": "ignore", "plasticity_mode": "stdp"}),
            true,
        ),
    ];
    for (name, change, goes_on) in changes {
        brain.weights_since_last_asked();
        brain.steps_sent();
        let reply = brain
            .edit_mapping_properties(&from, &to, json!([learning_rule(change.clone())]))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(reply["apply_mode"], "in_place", "{name}");
        assert_eq!(brain.steps_sent(), 1, "{name}: one step");
        let (bursts, first_after) = brain.weights_around_last_step(60);
        assert_weights_continue(&bursts, name);
        // Only bursts after the edit reached the engine show what it did
        let moved = bursts[first_after..].iter().filter(|burst| burst.before != burst.after).count();
        if goes_on {
            assert!(moved > 0, "{name}: the weights stopped moving");
        } else {
            // With learning off, the weights stay as they are from the burst after the edit on
            assert_eq!(moved, 0, "{name}: the weights moved while off");
        }
        let read = brain.mapping_rules(&from, &to);
        assert_eq!(read.len(), 1);
        for key in ["plasticity_window", "plasticity_constant", "ltp_multiplier", "ltd_multiplier"] {
            if let Some(sent) = change.get(key) {
                assert_eq!(read[0][key].as_f64(), sent.as_f64(), "{name}: {key} reads back as sent");
            }
        }
        // The same call again changes nothing, except from mode off, which reads back as flag false and so differs from the call
        if name != "mode off" {
            brain.steps_sent();
            let again = brain.edit_mapping_properties(&from, &to, json!([learning_rule(change.clone())])).unwrap();
            assert_eq!(again["apply_mode"], "in_place");
            assert_eq!(brain.steps_sent(), 0, "{name}: the same call again");
        }
        brain.check_counts();
    }
    brain.stop();
}

//endregion

//region Numbers left out

#[test]
fn a_number_left_out_keeps_the_stored_value_from_a_rule_that_learns_or_is_off() {
    let (mut brain, ids) = brain();
    let (from, to) = (ids[0].clone(), ids[0].clone());
    brain.edit_mapping_properties(&from, &to, json!([learning_rule(json!({}))])).unwrap();
    wait_until_learned(&mut brain);
    let stored = brain.mapping_rules(&from, &to);
    let keys = ["plasticity_constant", "ltp_multiplier", "ltd_multiplier", "plasticity_window"];

    // Each alone, and all four, against a stored rule that learns: kept, in place, nothing sent
    let mut left_out: Vec<Vec<&str>> = keys.iter().map(|key| vec![*key]).collect();
    left_out.push(keys.to_vec());
    for omitted in left_out {
        brain.weights_since_last_asked();
        brain.steps_sent();
        let changes: serde_json::Map<String, Value> = omitted.iter().map(|key| (key.to_string(), Value::Null)).collect();
        let reply = brain
            .edit_mapping_properties(&from, &to, json!([learning_rule(Value::Object(changes))]))
            .unwrap_or_else(|error| panic!("{omitted:?}: {error}"));
        assert_eq!(reply["apply_mode"], "in_place", "{omitted:?}");
        assert_eq!(brain.steps_sent(), 0, "{omitted:?}: nothing to send");
        assert_eq!(brain.mapping_rules(&from, &to), stored, "{omitted:?}: the stored numbers are kept");
        assert_weights_continue(&brain.weights_of_next_bursts(20), &format!("{omitted:?}"));
    }
    // One left out while another changes: the one that changes is set, the other kept
    brain.steps_sent();
    let reply = brain
        .edit_mapping_properties(
            &from,
            &to,
            json!([learning_rule(json!({"plasticity_window": null, "plasticity_constant": 9.0}))]),
        )
        .unwrap();
    assert_eq!(reply["apply_mode"], "in_place");
    assert_eq!(brain.steps_sent(), 1);
    let read = brain.mapping_rules(&from, &to);
    assert_eq!(numbers(&read[0]), [json!(9), json!(2), json!(1), json!(3)]);

    // Against a stored rule that is off: the numbers are kept, and it learns again
    brain.edit_mapping_properties(&from, &to, json!([fixed_rule(1.0)])).unwrap();
    assert_eq!(brain.mapping_rules(&from, &to)[0]["plasticity_mode"], "off");
    brain.steps_sent();
    brain.weights_since_last_asked();
    let reply = brain
        .edit_mapping_properties(
            &from,
            &to,
            json!([learning_rule(
                json!({"plasticity_constant": null, "ltp_multiplier": null, "ltd_multiplier": null, "plasticity_window": null})
            )]),
        )
        .unwrap();
    assert_eq!(reply["apply_mode"], "in_place");
    assert_eq!(brain.steps_sent(), 1);
    let read = brain.mapping_rules(&from, &to);
    assert_eq!(
        (read[0]["plasticity_flag"].clone(), read[0]["plasticity_mode"].clone()),
        (json!(true), json!("stdp"))
    );
    assert_eq!(numbers(&read[0]), [json!(9), json!(2), json!(1), json!(3)]);
    assert_weights_continue(&brain.weights_of_next_bursts(20), "from off");
    brain.stop();
}

#[test]
fn a_number_left_out_is_refused_by_name_against_a_fixed_rule_and_for_a_new_pair_and_nothing_changes() {
    let (mut brain, ids) = brain();
    let names = [
        ("plasticity_constant", "MissingPlasticityConstant"),
        ("ltp_multiplier", "MissingLtpMultiplier"),
        ("ltd_multiplier", "MissingLtdMultiplier"),
        ("plasticity_window", "MissingPlasticityWindow"),
    ];
    let (new_from, new_to) = unmapped_pair(&mut brain, &ids);
    // A pair with a fixed rule
    let (fixed_from, fixed_to) = (ids[1].clone(), ids[2].clone());
    brain.edit_mapping_properties(&fixed_from, &fixed_to, json!([fixed_rule(1.5)])).unwrap();
    for (from, to, what) in [(&fixed_from, &fixed_to, "a fixed rule"), (&new_from, &new_to, "a new pair")] {
        let rules_before = brain.mapping_rules(from, to);
        let dump = brain.dump(&[]);
        let counts = brain.engine_counts();
        brain.steps_sent();
        for (key, name) in names {
            let error = brain
                .edit_mapping_properties(from, to, json!([learning_rule(json!({key: null}))]))
                .unwrap_err();
            assert_eq!(error, json!(name), "{what}");
            // Several left out: the first in the order of the keys is named
            let error = brain
                .edit_mapping_properties(
                    from,
                    to,
                    json!([learning_rule(json!({"ltd_multiplier": null, "plasticity_window": null}))]),
                )
                .unwrap_err();
            assert_eq!(error, json!("MissingLtdMultiplier"), "{what}");
        }
        assert_eq!(brain.steps_sent(), 0, "{what}");
        assert_eq!(brain.mapping_rules(from, to), rules_before, "{what}");
        assert_eq!(brain.dump(&[]), dump, "{what}");
        assert_eq!(brain.engine_counts(), counts, "{what}");
        assert!(brain.is_bursting());
    }
    brain.stop();
}

#[test]
fn with_two_stored_rules_of_the_same_name_a_number_left_out_keeps_the_one_with_the_highest_axon_bundle() {
    let (mut brain, ids) = brain();
    let (from, to) = unmapped_pair(&mut brain, &ids);
    // The second is added after the first, to a pair that never had a bundle: it has the higher index
    let first = learning_rule(json!({"plasticity_constant": 5.0, "postSynapticCurrent_multiplier": 1.0}));
    let second =
        learning_rule(json!({"plasticity_constant": 7.0, "ltp_multiplier": 3.0, "plasticity_window": 4, "postSynapticCurrent_multiplier": 2.0}));
    brain.edit_mapping_properties(&from, &to, json!([first, second])).unwrap();
    // The rule of the request is a third one, so the pair is rebuilt, with what the second has
    let reply = brain
        .edit_mapping_properties(
            &from,
            &to,
            json!([learning_rule(
                json!({"plasticity_constant": null, "ltp_multiplier": null, "plasticity_window": null, "postSynapticCurrent_multiplier": 3.0})
            )]),
        )
        .unwrap();
    assert_eq!(reply["apply_mode"], "rebuilt");
    let read = brain.mapping_rules(&from, &to);
    assert_eq!(read.len(), 1);
    assert_eq!(
        (
            read[0]["plasticity_constant"].clone(),
            read[0]["ltp_multiplier"].clone(),
            read[0]["plasticity_window"].clone()
        ),
        (json!(7), json!(3), json!(4))
    );
    // ltd was given, not left out
    assert_eq!(read[0]["ltd_multiplier"], 1);
    brain.stop();
}

//endregion

//region Refusals

#[test]
fn every_refused_field_has_its_own_error_and_changes_nothing() {
    let (mut brain, ids) = brain();
    let (from, to) = (ids[0].clone(), ids[0].clone());
    brain.edit_mapping_properties(&from, &to, json!([learning_rule(json!({}))])).unwrap();
    wait_until_learned(&mut brain);
    let rules_before = brain.mapping_rules(&from, &to);
    let cases: Vec<(Value, &str)> = vec![
        (json!({"plasticity_constant": 1.5}), "InvalidPlasticityConstant"),
        (json!({"plasticity_constant": 1e30}), "InvalidPlasticityConstant"),
        (json!({"plasticity_constant": 9.3e18}), "InvalidPlasticityConstant"),
        (json!({"ltp_multiplier": 128}), "InvalidLtpLtdMultiplier"),
        (json!({"ltd_multiplier": -129}), "InvalidLtpLtdMultiplier"),
        (json!({"ltp_multiplier": 1.5}), "InvalidLtpLtdMultiplier"),
        (json!({"plasticity_window": 0}), "InvalidPlasticityWindow"),
        (json!({"plasticity_window": 32768}), "InvalidPlasticityWindow"),
        (json!({"plasticity_window": -1}), "InvalidPlasticityWindow"),
        (json!({"plasticity_window": 2.5}), "InvalidPlasticityWindow"),
        (json!({"plasticity_eta": 0.0}), "InvalidPlasticityEta"),
        (json!({"plasticity_eta": -1.0}), "InvalidPlasticityEta"),
        (json!({"max_weight": 0.0}), "InvalidMaxWeight"),
        (json!({"max_weight": -2.0}), "InvalidMaxWeight"),
        (json!({"eligibility_decay_bursts": 5}), "InvalidEligibilityDecay"),
        (json!({"one_sided_firing": "sometimes"}), "InvalidOneSidedFiring"),
        (json!({"plasticity_mode": "fancy"}), "UnsupportedPlasticity"),
        (json!({"plasticity_mode": "rstdp"}), "UnsupportedRewardGatedPlasticity"),
        (
            json!({"plasticity_mode": "r-stdp", "plasticity_flag": false}),
            "UnsupportedRewardGatedPlasticity",
        ),
        (json!({"classifier_instance_reward": "x"}), "UnsupportedRewardSource"),
        (json!({"reward_source_area": "X19fcG93ZXI="}), "UnsupportedRewardSource"),
        (json!({"synaptic_delay_bursts": 256}), "UnsupportedSynapticDelay"),
    ];
    let dump = brain.dump(&[]);
    let counts = brain.engine_counts();
    brain.steps_sent();
    brain.weights_since_last_asked();
    for (change, name) in cases {
        let error = brain
            .edit_mapping_properties(&from, &to, json!([learning_rule(change.clone())]))
            .unwrap_err();
        assert_eq!(error, json!(name), "{change}");
    }
    assert_eq!(brain.steps_sent(), 0);
    assert_eq!(brain.mapping_rules(&from, &to), rules_before);
    assert_eq!(brain.dump(&[]), dump);
    assert_eq!(brain.engine_counts(), counts);
    assert!(brain.is_bursting());
    // The weights did not jump through all of it
    assert_weights_continue(&brain.weights_of_next_bursts(20), "after the refusals");
    brain.stop();
}

//endregion

//region File

/// What the genome holds of a rule that learns survives a file: the properties the shared function makes of the numbers sent are put in a
/// genome with a plastic mapping, saved, loaded and started again, and read back as the brain that took the request reads them
#[test]
fn the_rule_read_back_is_the_same_after_a_genome_with_those_properties_is_saved_and_loaded() {
    use feagi_connectome::connectome_basis::synapse_models::plasticity::OneSidedFiring;
    use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
    use feagi_genome::data::genomes::legacy_plastic_bridge::{plastic_properties_from_legacy_numbers, LegacyPlasticNumbers};
    use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;

    let (mut brain, ids) = brain();
    let (from, to) = unmapped_pair(&mut brain, &ids);
    let sent = json!([learning_rule(
        json!({"plasticity_eta": 0.1, "max_weight": 0.1, "one_sided_firing": "ignore", "postSynapticCurrent_multiplier": -2.0})
    )]);
    brain.edit_mapping_properties(&from, &to, sent).unwrap();
    let read = brain.mapping_rules(&from, &to);
    assert_eq!(read.len(), 1);
    // The 32 bit numbers come back as typed
    assert_eq!(
        (read[0]["plasticity_eta"].clone(), read[0]["max_weight"].clone()),
        (json!(0.1), json!(0.1))
    );
    brain.stop();
    // The shared function, given the same numbers
    let properties = plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers {
        mode: PlasticityMode::CoFiring,
        multiplier: -2.0,
        window: 3,
        constant: 5,
        ltp_multiplier: 2,
        ltd_multiplier: 1,
        eligibility_decay_bursts: 0,
        eta: 0.1,
        max_weight: Some(0.1),
        one_sided_firing: OneSidedFiring::IsIgnored,
    })
    .unwrap();
    let mut state = 11u64;
    let (saved, _) = common::real_brain::genome_with_learning(
        4,
        3,
        move |below| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        },
        Some((
            ids.iter().position(|id| *id == from).unwrap(),
            ids.iter().position(|id| *id == to).unwrap(),
            properties,
        )),
    );
    let loaded = GenomeStorageLiteOrFull::from_file_bytes(&saved.to_file_bytes().unwrap()).unwrap();
    let mut second = RealBrain::start(loaded);
    let again = second.mapping_rules(&from, &to);
    assert_eq!(again, read, "what the request made and what the file holds read back the same");
    second.stop();
}

//endregion
