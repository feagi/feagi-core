//! Connections that learn: each old key against its field of the plastic mapping, each default, each skip with its
//! reason, delays, pairs of areas, and a converted genome that saves, loads and saves to the same bytes.
#![cfg(feature = "legacy-genomes")]

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use migrator_legacy_v7::built::{built_connections, BuiltConnection};
use migrator_legacy_v7::constants::*;
use migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use migrator_legacy_v7::report::ChainSummary;
use migrator_legacy_v7::{migrate_to_feagi_v8_lite_or_full, Migrated};
use serde_json::{json, Value};
use std::collections::BTreeMap;

//region Helpers

fn old_id(tag: u8) -> String {
    STANDARD.encode([b'c', tag, 1, 2, 3, 4, 5, 6])
}

fn area(name: &str) -> Value {
    json!({
        "cortical_name": name,
        "block_boundaries": [2, 2, 2],
        "per_voxel_neuron_cnt": 1,
        "relative_coordinate": [1, 2, 3],
        "2d_coordinate": [4, 5],
        "refractory_period": 2,
        "firing_threshold": 1.5,
        "leak_coefficient": 0.5,
        "neuron_excitability": 1.0,
        "postsynaptic_current": 3.0,
        "postsynaptic_current_max": 30.0,
        "consecutive_fire_cnt_max": 0,
        "snooze_length": 0,
        "cortical_mapping_dst": {}
    })
}

fn fixed() -> Value {
    json!({"morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": false})
}

/// A connection that learns, with only the keys the old core needs. Everything else is left to its defaults
fn learning() -> Value {
    json!({
        "morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": true,
        "plasticity_window": 4, "plasticity_constant": 2, "ltp_multiplier": 3, "ltd_multiplier": 1
    })
}

/// A connection with every learning key set to a value of its own
fn learning_with_everything() -> Value {
    json!({
        "morphology_id": "m", "postSynapticCurrent_multiplier": -2.5, "synaptic_delay_bursts": 1, "plasticity_flag": true,
        "plasticity_mode": "rstdp", "plasticity_window": 17, "plasticity_constant": 5, "ltp_multiplier": 3, "ltd_multiplier": 2,
        "eligibility_decay_bursts": 41, "plasticity_eta": 0.25, "max_weight": 12.5, "one_sided_firing": "ignore"
    })
}

fn with(mut connection: Value, changes: &[(&str, Value)]) -> Value {
    for (key, value) in changes {
        if value.is_null() {
            connection.as_object_mut().expect("an object").remove(*key);
        } else {
            connection[*key] = value.clone();
        }
    }
    connection
}

/// The area `A` connected to `B` by these connections, in this order
fn convert(connections: Vec<Value>) -> Migrated {
    let (a, b) = (old_id(1), old_id(2));
    let mut first = area("A");
    first["cortical_mapping_dst"] = json!({ b.clone(): connections });
    let blueprint: serde_json::Map<String, Value> = [(a, first), (b, area("B"))].into_iter().collect();
    let all = json!({"type": "patterns", "class": "custom", "parameters": {"patterns": [[["*", "*", "*"], ["*", "*", "*"]]]}});
    let genome: GenomeV7 = serde_json::from_value(json!({
        "genome_id": "test genome", "genome_title": "Test", "genome_schema_version": 7,
        "blueprint": blueprint, "brain_regions": {}, "neuron_morphologies": {"m": all},
        "physiology": {"simulation_timestep": 0.05}
    }))
    .expect("the made up genome has the version 7 shape");
    let chain = ChainSummary {
        from_version: 7,
        to_version: 7,
        migrators_applied: Vec::new(),
        normalizers_applied: Vec::new(),
        advisory_warnings: Vec::new(),
        blocking_errors: Vec::new(),
    };
    migrate_to_feagi_v8_lite_or_full(&genome, &OriginalHeader::default(), chain).expect("the step converts")
}

fn built(migrated: &Migrated) -> BTreeMap<String, BuiltConnection<'_>> {
    let GenomeStorageLiteOrFull::Lite(genome) = &migrated.genome else {
        panic!("lite")
    };
    built_connections(genome).expect("the built genome reads")
}

/// The settings of the only connection, if it was converted as one that learns
fn learning_of(connection: Value) -> Option<(PlasticityMode, PlasticityRuleSettings)> {
    let migrated = convert(vec![connection]);
    let entry = &migrated.report.connections[0];
    assert!(entry.converted, "{:?}", entry.skip_reason);
    let built = built(&migrated);
    let entry_id = entry.entry_id.as_ref().expect("an entry id");
    built[entry_id].learning.map(|properties| (properties.mode, properties.rule.clone()))
}

/// Why each connection was skipped, in order
fn reasons(migrated: &Migrated) -> Vec<Option<&str>> {
    migrated.report.connections.iter().map(|entry| entry.skip_reason.as_deref()).collect()
}

//endregion

#[test]
fn every_old_key_reaches_its_own_field() {
    let migrated = convert(vec![learning_with_everything()]);
    assert_eq!(migrated.report.counts.plastic_connections, 1);
    let entry_id = migrated.report.connections[0].entry_id.clone().expect("converted");
    let built = built(&migrated);
    let built = &built[&entry_id];
    assert_eq!((built.strength, built.inhibitory), (2.5, true));
    let properties = built.learning.expect("a mapping that learns");
    assert_eq!((properties.start_weight, properties.is_inhibitory), (2.5, true));
    assert_eq!(properties.mode, PlasticityMode::RewardGated);
    assert_eq!(
        properties.rule,
        PlasticityRuleSettings {
            window: PlasticityWindow::new(17).unwrap(),
            constant: 5,
            ltp_multiplier: 3,
            ltd_multiplier: 2,
            learning_rate: 0.25,
            trace_decay_bursts: 41,
            max_weight: Some(12.5),
            one_sided_firing: OneSidedFiring::IsIgnored,
            is_associative: false,
        }
    );
}

#[test]
fn modes_follow_the_old_core() {
    let rstdp = (PlasticityMode::RewardGated, "rstdp");
    for (mode, text) in [
        rstdp,
        (PlasticityMode::RewardGated, "R-STDP"),
        (PlasticityMode::RewardGated, "RStdp"),
        (PlasticityMode::CoFiring, "stdp"),
        (PlasticityMode::CoFiring, "Stdp"),
        (PlasticityMode::Off, "off"),
        (PlasticityMode::Off, "OFF"),
    ] {
        let (found, _) = learning_of(with(learning(), &[("plasticity_mode", json!(text))])).expect("learns");
        assert_eq!(found, mode, "{text}");
    }
    // Only the flag, or a mode that is not text: stdp
    assert_eq!(learning_of(learning()).unwrap().0, PlasticityMode::CoFiring);
    assert_eq!(
        learning_of(with(learning(), &[("plasticity_mode", json!(7))])).unwrap().0,
        PlasticityMode::CoFiring
    );
    // A mode on a connection that does not learn changes nothing
    assert!(learning_of(with(fixed(), &[("plasticity_mode", json!("rstdp"))])).is_none());
}

#[test]
fn missing_keys_take_the_values_of_the_old_core() {
    let (mode, rule) = learning_of(learning()).expect("learns");
    assert_eq!(mode, PlasticityMode::CoFiring);
    assert_eq!(
        rule,
        PlasticityRuleSettings {
            window: PlasticityWindow::new(4).unwrap(),
            constant: 2,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            // The old core: eta 1 (`connectome_manager.rs`), no decay, no limit, one-sided firing decrements
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        }
    );
    // Null reads as missing
    let mut connection = learning();
    for key in ["plasticity_eta", "max_weight", "one_sided_firing", "plasticity_mode"] {
        connection[key] = Value::Null;
    }
    assert_eq!(learning_of(connection), learning_of(learning()));
}

#[test]
fn numbers_are_read_as_the_old_core_casts_them() {
    // A window, constant and multipliers written as decimals are cut off
    let (_, rule) = learning_of(with(
        learning(),
        &[
            ("plasticity_window", json!(4.9)),
            ("plasticity_constant", json!(2.7)),
            ("ltp_multiplier", json!(3.0)),
        ],
    ))
    .unwrap();
    assert_eq!((rule.window.bursts(), rule.constant, rule.ltp_multiplier), (4, 2, 3));
    // The decay is read as an unsigned whole number only: a decimal, a negative number and a text are 0
    for value in [json!(3.0), json!(-3), json!("3")] {
        let (_, rule) = learning_of(with(
            learning(),
            &[("plasticity_mode", json!("rstdp")), ("eligibility_decay_bursts", value.clone())],
        ))
        .unwrap();
        assert_eq!(rule.trace_decay_bursts, 0, "{value}");
    }
    let (_, rule) = learning_of(with(
        learning(),
        &[("plasticity_mode", json!("rstdp")), ("eligibility_decay_bursts", json!(9))],
    ))
    .unwrap();
    assert_eq!(rule.trace_decay_bursts, 9);
    // A limit past what 32 bits hold is no limit, as in the old core
    let (_, rule) = learning_of(with(learning(), &[("max_weight", json!(1.0e300))])).unwrap();
    assert_eq!(rule.max_weight, None);
}

#[test]
fn every_skip_has_its_own_reason() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "no window",
            with(learning(), &[("plasticity_window", Value::Null)]),
            SKIP_CONNECTION_PLASTIC_NO_WINDOW,
        ),
        (
            "window 0",
            with(learning(), &[("plasticity_window", json!(0))]),
            SKIP_CONNECTION_PLASTIC_NO_WINDOW,
        ),
        (
            "window below 1",
            with(learning(), &[("plasticity_window", json!(0.5))]),
            SKIP_CONNECTION_PLASTIC_NO_WINDOW,
        ),
        (
            "window negative",
            with(learning(), &[("plasticity_window", json!(-4))]),
            SKIP_CONNECTION_PLASTIC_NO_WINDOW,
        ),
        (
            "window text",
            with(learning(), &[("plasticity_window", json!("4"))]),
            SKIP_CONNECTION_PLASTIC_NO_WINDOW,
        ),
        (
            "reward source",
            with(learning(), &[("reward_source_area", json!("x"))]),
            SKIP_CONNECTION_PLASTIC_SOURCE_AREA,
        ),
        (
            "punishment source",
            with(learning(), &[("punishment_source_area", json!("x"))]),
            SKIP_CONNECTION_PLASTIC_SOURCE_AREA,
        ),
        (
            "classifier reward",
            with(learning(), &[("classifier_instance_reward", json!("x"))]),
            SKIP_CONNECTION_PLASTIC_CLASSIFIER_REWARD,
        ),
        (
            "no constant",
            with(learning(), &[("plasticity_constant", Value::Null)]),
            SKIP_CONNECTION_PLASTIC_NUMBER_MISSING,
        ),
        (
            "no ltp",
            with(learning(), &[("ltp_multiplier", Value::Null)]),
            SKIP_CONNECTION_PLASTIC_NUMBER_MISSING,
        ),
        (
            "ltd text",
            with(learning(), &[("ltd_multiplier", json!("1"))]),
            SKIP_CONNECTION_PLASTIC_NUMBER_MISSING,
        ),
        (
            "ltp above i8",
            with(learning(), &[("ltp_multiplier", json!(128))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "ltd below i8",
            with(learning(), &[("ltd_multiplier", json!(-129))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "eta 0",
            with(learning(), &[("plasticity_eta", json!(0))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "eta negative",
            with(learning(), &[("plasticity_eta", json!(-1.5))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "eta text",
            with(learning(), &[("plasticity_eta", json!("big"))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "max weight 0",
            with(learning(), &[("max_weight", json!(0))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "max weight text",
            with(learning(), &[("max_weight", json!("big"))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "one sided unknown",
            with(learning(), &[("one_sided_firing", json!("bogus"))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "one sided number",
            with(learning(), &[("one_sided_firing", json!(1))]),
            SKIP_CONNECTION_PLASTIC_VALUE_REFUSED,
        ),
        (
            "unknown mode",
            with(learning(), &[("plasticity_mode", json!("hebb"))]),
            SKIP_CONNECTION_PLASTIC_MODE_UNKNOWN,
        ),
        (
            "decay without rstdp",
            with(learning(), &[("eligibility_decay_bursts", json!(5))]),
            SKIP_CONNECTION_PLASTIC_OPTION_NOT_FOR_MODE,
        ),
        (
            "max weight when off",
            with(learning(), &[("plasticity_mode", json!("off")), ("max_weight", json!(3.0))]),
            SKIP_CONNECTION_PLASTIC_OPTION_NOT_FOR_MODE,
        ),
        (
            "eta when off",
            with(learning(), &[("plasticity_mode", json!("off")), ("plasticity_eta", json!(0.5))]),
            SKIP_CONNECTION_PLASTIC_OPTION_NOT_FOR_MODE,
        ),
        (
            "window too long",
            with(learning(), &[("plasticity_window", json!(40_000))]),
            SKIP_CONNECTION_PLASTIC_NEW_RULE_REFUSES,
        ),
        (
            "window past 32 bits",
            with(learning(), &[("plasticity_window", json!(5_000_000_000u64))]),
            SKIP_CONNECTION_PLASTIC_NEW_RULE_REFUSES,
        ),
        // The modulator check comes first, so a connection with both is a modulator one
        (
            "modulators and source",
            with(learning(), &[("modulators", json!(["a"])), ("reward_source_area", json!("x"))]),
            SKIP_CONNECTION_MODULATORS,
        ),
    ];
    for (name, connection, reason) in cases {
        let migrated = convert(vec![connection]);
        assert_eq!(reasons(&migrated), vec![Some(reason)], "{name}");
        assert_eq!(migrated.report.counts.plastic_connections, 0, "{name}");
        assert!(migrated.report.rules.is_empty(), "{name}: a skipped connection leaves no rule behind");
    }
    // The edge of the window
    assert!(learning_of(with(learning(), &[("plasticity_window", json!(32_767))])).is_some());
    // A connection that does not learn is not checked for learning keys
    let migrated = convert(vec![with(
        fixed(),
        &[
            ("plasticity_window", json!(0)),
            ("ltp_multiplier", json!(500)),
            ("reward_source_area", json!("x")),
        ],
    )]);
    assert_eq!(reasons(&migrated), vec![None]);
    assert_eq!(migrated.report.counts.plastic_connections, 0);
}

#[test]
fn a_plastic_connection_keeps_its_delay() {
    let migrated = convert(vec![with(learning(), &[("synaptic_delay_bursts", json!(3))])]);
    let entry_id = migrated.report.connections[0].entry_id.clone().expect("converted");
    let built = built(&migrated);
    assert_eq!(built[&entry_id].delay.bursts(), 3);
    assert!(built[&entry_id].learning.is_some());
    assert_eq!(migrated.report.counts.plastic_connections, 1);
    // A delay of 0 is still refused first
    let migrated = convert(vec![with(learning(), &[("synaptic_delay_bursts", json!(0))])]);
    assert_eq!(reasons(&migrated), vec![Some(SKIP_CONNECTION_DELAY_ZERO)]);
}

#[test]
fn the_plasticity_keys_are_read_and_not_reported_as_unknown() {
    let migrated = convert(vec![with(learning_with_everything(), &[("plasticity_frozen", json!(true))])]);
    assert!(migrated.report.unaccounted_keys.is_empty(), "{:?}", migrated.report.unaccounted_keys);
    let ignored: Vec<&str> = migrated.report.ignored_keys.iter().map(|key| key.key.as_str()).collect();
    assert!(ignored.contains(&"plasticity_frozen"));
    for key in [
        "plasticity_mode",
        "plasticity_window",
        "ltp_multiplier",
        "max_weight",
        "one_sided_firing",
        "reward_source_area",
    ] {
        assert!(!ignored.contains(&key), "{key} is read, not ignored");
    }
}

//region Pairs of areas

#[test]
fn rules_of_a_pair_that_learn_the_same_way_all_convert() {
    let migrated = convert(vec![learning(), learning()]);
    assert_eq!(reasons(&migrated), vec![None, None]);
    assert_eq!(migrated.report.counts.plastic_connections, 2);
    // Fixed rules alone, and rules in mode off alone, are no mix
    let migrated = convert(vec![fixed(), fixed()]);
    assert_eq!((reasons(&migrated), migrated.report.counts.plastic_connections), (vec![None, None], 0));
    let off = with(learning(), &[("plasticity_mode", json!("off"))]);
    let migrated = convert(vec![fixed(), off]);
    assert_eq!((reasons(&migrated), migrated.report.counts.plastic_connections), (vec![None, None], 1));
}

#[test]
fn a_pair_that_mixes_learning_and_fixed_rules_is_skipped_whole() {
    for order in [vec![learning(), fixed()], vec![fixed(), learning()]] {
        let migrated = convert(order);
        assert_eq!(reasons(&migrated), vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_MIXED); 2]);
        assert_eq!(migrated.report.counts.plastic_connections, 0);
    }
    // A rule in mode off is fixed to the old core, which never registers it, and the other would make it learn
    let off = with(learning(), &[("plasticity_mode", json!("off"))]);
    assert_eq!(
        reasons(&convert(vec![learning(), off])),
        vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_MIXED); 2]
    );
}

#[test]
fn a_pair_whose_rules_learn_differently_is_skipped_whole() {
    let other_numbers = [
        ("ltp_multiplier", json!(4)),
        ("plasticity_window", json!(5)),
        ("plasticity_eta", json!(0.5)),
        ("one_sided_firing", json!("ignore")),
        ("max_weight", json!(9.0)),
    ];
    for (key, value) in other_numbers {
        let migrated = convert(vec![learning(), with(learning(), &[(key, value)])]);
        assert_eq!(reasons(&migrated), vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS); 2], "{key}");
    }
    let migrated = convert(vec![learning(), with(learning(), &[("plasticity_mode", json!("rstdp"))])]);
    assert_eq!(reasons(&migrated), vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS); 2]);
}

/// Rules that are skipped for another reason still count in the check of their pair
#[test]
fn skipped_rules_take_part_in_the_pair_check() {
    // A rule with modulators, and one without a window, skipped for their own reasons; the plain rule is left with them
    let migrated = convert(vec![learning(), with(learning(), &[("modulators", json!(["a"]))])]);
    assert_eq!(
        reasons(&migrated),
        vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS), Some(SKIP_CONNECTION_MODULATORS)]
    );
    let migrated = convert(vec![learning(), with(learning(), &[("plasticity_window", Value::Null)])]);
    assert_eq!(
        reasons(&migrated),
        vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS), Some(SKIP_CONNECTION_PLASTIC_NO_WINDOW)]
    );
    let migrated = convert(vec![learning(), with(learning(), &[("reward_source_area", json!("x"))])]);
    assert_eq!(
        reasons(&migrated),
        vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS), Some(SKIP_CONNECTION_PLASTIC_SOURCE_AREA)]
    );
    // A fixed rule that is skipped for another reason (delay 0) is still a fixed rule of the pair
    let migrated = convert(vec![learning(), with(fixed(), &[("synaptic_delay_bursts", json!(0))])]);
    assert_eq!(
        reasons(&migrated),
        vec![Some(SKIP_CONNECTION_PLASTIC_PAIR_MIXED), Some(SKIP_CONNECTION_DELAY_ZERO)]
    );
}

#[test]
fn memory_rules_are_left_out_of_the_pair_check() {
    for rule in ["episodic_memory", "classifier_sample", "associative_memory"] {
        let memory = with(fixed(), &[("morphology_id", json!(rule))]);
        let migrated = convert(vec![learning(), memory]);
        assert_eq!(migrated.report.connections[0].skip_reason, None, "{rule}");
        assert_eq!(migrated.report.counts.plastic_connections, 1, "{rule}");
    }
}

//endregion

#[test]
fn a_converted_genome_with_every_mode_saves_loads_and_saves_to_the_same_bytes() {
    let everything = learning_with_everything();
    let migrated = convert(vec![everything]);
    let first = migrated.genome.to_file_bytes().expect("saves");
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).expect("loads");
    assert!(loaded.to_file_bytes().expect("saves again") == first);
    let GenomeStorageLiteOrFull::Lite(read_back) = &loaded else {
        panic!("lite")
    };
    let rebuilt = built_connections(read_back).unwrap();
    let entry_id = migrated.report.connections[0].entry_id.clone().unwrap();
    assert_eq!(rebuilt[&entry_id].learning, built(&migrated)[&entry_id].learning);
    // The digest tells settings apart, and the same genome twice gives the same bytes
    let twice = convert(vec![learning_with_everything()]);
    assert_eq!(twice.report.digest, migrated.report.digest);
    assert!(twice.genome.to_file_bytes().unwrap() == first);
    let other = convert(vec![with(learning_with_everything(), &[("ltp_multiplier", json!(4))])]);
    assert_ne!(other.report.digest, migrated.report.digest);
    // One of each mode in the file: the three entries come back as they went
    let (stdp, rstdp, off) = (
        learning(),
        with(learning(), &[("plasticity_mode", json!("rstdp"))]),
        with(learning(), &[("plasticity_mode", json!("off"))]),
    );
    for connection in [stdp, rstdp, off] {
        let migrated = convert(vec![connection]);
        let bytes = migrated.genome.to_file_bytes().unwrap();
        let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&bytes).unwrap();
        assert!(loaded.to_file_bytes().unwrap() == bytes);
    }
}
