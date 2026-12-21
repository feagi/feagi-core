//! Learned connections (`associative_memory`): each old key against its field of the learned mapping, each skip with its own
//! reason, two rules for one pair, the counts, and a converted genome that saves, loads and saves to the same bytes.
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use feagi_connectome::connectome_basis::synapse_models::plasticity::OneSidedFiring;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use migrator_legacy_v7::constants::*;
use migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use migrator_legacy_v7::report::ChainSummary;
use migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

//region Helpers

fn old_id(kind: u8, tag: u8) -> String {
    STANDARD.encode([kind, tag, 1, 2, 3, 4, 5, 6])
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

fn memory_area(name: &str) -> Value {
    let mut memory = area(name);
    memory["is_mem_type"] = json!(true);
    memory
}

/// A learned connection with only the keys the old core needs
fn learned() -> Value {
    json!({
        "morphology_id": "associative_memory", "postSynapticCurrent_multiplier": 30.0, "synaptic_delay_bursts": 1, "plasticity_flag": true,
        "plasticity_window": 4, "plasticity_constant": 2, "ltp_multiplier": 3, "ltd_multiplier": 1
    })
}

/// A learned connection with every key set to a value of its own
fn learned_with_everything() -> Value {
    json!({
        "morphology_id": "associative_memory", "postSynapticCurrent_multiplier": -2.5, "synaptic_delay_bursts": 3, "plasticity_flag": true,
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

const MEMORY: u8 = 1;
const OTHER_MEMORY: u8 = 2;
const ORDINARY: u8 = 3;

fn id_of(tag: u8) -> String {
    old_id(if tag == ORDINARY { b'c' } else { b'm' }, tag)
}

/// The genome of the made up areas: two memory areas and an ordinary one, with these connections added from the area `from` to `to`
fn genome_of(connected: Vec<(u8, u8, Value)>, changed_areas: Vec<(u8, Value)>) -> GenomeV7 {
    let mut areas: Vec<(u8, Value)> = vec![(MEMORY, memory_area("M")), (OTHER_MEMORY, memory_area("N")), (ORDINARY, area("O"))];
    for (tag, changed) in changed_areas {
        areas.iter_mut().find(|(known, _)| *known == tag).expect("an area of the genome").1 = changed;
    }
    for (from, to, connection) in connected {
        let source = &mut areas.iter_mut().find(|(known, _)| *known == from).expect("an area of the genome").1;
        let list = &mut source["cortical_mapping_dst"][id_of(to)];
        if list.is_null() {
            *list = json!([]);
        }
        list.as_array_mut().expect("a list").push(connection);
    }
    let blueprint: serde_json::Map<String, Value> = areas.into_iter().map(|(tag, area)| (id_of(tag), area)).collect();
    let all = json!({"type": "patterns", "class": "custom", "parameters": {"patterns": [[["*", "*", "*"], ["*", "*", "*"]]]}});
    serde_json::from_value(json!({
        "genome_id": "test genome", "genome_title": "Test", "genome_schema_version": 7,
        "blueprint": blueprint, "brain_regions": {}, "neuron_morphologies": {"m": all},
        "physiology": {"simulation_timestep": 0.05}
    }))
    .expect("the made up genome has the version 7 shape")
}

fn convert_genome(genome: &GenomeV7) -> Migrated {
    let chain = ChainSummary {
        from_version: 7,
        to_version: 7,
        migrators_applied: Vec::new(),
        normalizers_applied: Vec::new(),
        advisory_warnings: Vec::new(),
        blocking_errors: Vec::new(),
    };
    migrate_to_feagi_v8_lite_or_full(genome, &OriginalHeader::default(), chain).expect("the step converts")
}

/// The connections from the first memory area to `to`, in this order
fn convert(to: u8, connections: Vec<Value>) -> Migrated {
    convert_genome(&genome_of(
        connections.into_iter().map(|connection| (MEMORY, to, connection)).collect(),
        Vec::new(),
    ))
}

fn reasons(migrated: &Migrated) -> Vec<Option<&str>> {
    migrated.report.connections.iter().map(|entry| entry.skip_reason.as_deref()).collect()
}

fn lite(migrated: &Migrated) -> &feagi_genome::data::genomes::storage::GenomeStorageLite<Fiq> {
    let GenomeStorageLiteOrFull::Lite(genome) = &migrated.genome else {
        panic!("lite")
    };
    genome
}

/// The only learned mapping of the genome, as (mode, associative, window, constant, ltp, ltd, trace decay, eta, maximum, one sided, start weight, inhibits, delay, limit)
fn the_only_mapping(migrated: &Migrated) -> feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMapping {
    let mappings = lite(migrated).get_learned_mappings();
    assert_eq!(mappings.len(), 1);
    mappings.values().next().unwrap().clone()
}

//endregion

#[test]
fn every_old_key_reaches_its_own_field() {
    let migrated = convert(ORDINARY, vec![learned_with_everything()]);
    assert_eq!(reasons(&migrated), [None]);
    assert!(migrated.report.connections[0].converted);
    let mapping = the_only_mapping(&migrated);
    let properties = &mapping.properties;
    assert_eq!(properties.mode, PlasticityMode::RewardGated);
    assert!(properties.rule.is_associative);
    assert_eq!((properties.start_weight, properties.is_inhibitory), (2.5, true));
    let rule = &properties.rule;
    assert_eq!(rule.window.bursts(), 17);
    assert_eq!((rule.constant, rule.ltp_multiplier, rule.ltd_multiplier), (5, 3, 2));
    assert_eq!(rule.trace_decay_bursts, 41);
    assert_eq!(rule.learning_rate, 0.25);
    assert_eq!(rule.max_weight, Some(12.5));
    assert_eq!(rule.one_sided_firing, OneSidedFiring::IsIgnored);
    assert_eq!(mapping.delay.bursts(), 3);
    assert_eq!(mapping.most_links, None);
    // The ends are the memory area and the ordinary area, by their new ids
    let ids = &migrated.report.ids.areas;
    let new_of = |tag: u8| {
        ids.iter()
            .find(|(old, _)| old.as_str() == id_of(tag))
            .map(|(_, new)| new.clone())
            .unwrap()
    };
    let (source, destination) = lite(&migrated)
        .get_learned_mappings()
        .keys()
        .map(|id| (id.source.to_string(), id.destination.to_string()))
        .next()
        .unwrap();
    assert_eq!((source, destination), (new_of(MEMORY), new_of(ORDINARY)));
}

#[test]
fn the_modes_and_the_defaults_are_those_of_connections_that_learn() {
    let mode_of = |changes: &[(&str, Value)]| the_only_mapping(&convert(ORDINARY, vec![with(learned(), changes)])).properties.mode;
    assert_eq!(mode_of(&[("plasticity_mode", json!("rstdp"))]), PlasticityMode::RewardGated);
    assert_eq!(mode_of(&[("plasticity_mode", json!("R-STDP"))]), PlasticityMode::RewardGated);
    assert_eq!(mode_of(&[("plasticity_mode", json!("stdp"))]), PlasticityMode::CoFiring);
    assert_eq!(mode_of(&[("plasticity_mode", Value::Null)]), PlasticityMode::CoFiring);
    assert_eq!(mode_of(&[("plasticity_mode", json!("off"))]), PlasticityMode::Off);
    let defaults = the_only_mapping(&convert(ORDINARY, vec![learned()]));
    let rule = &defaults.properties.rule;
    assert_eq!(
        (rule.learning_rate, rule.max_weight, rule.trace_decay_bursts, rule.one_sided_firing),
        (1.0, None, 0, OneSidedFiring::Weakens)
    );
    assert_eq!(
        (
            defaults.properties.start_weight,
            defaults.properties.is_inhibitory,
            defaults.delay.bursts()
        ),
        (30.0, false, 1)
    );
}

#[test]
fn a_learned_connection_between_two_memory_areas_and_from_a_memory_area_onto_itself_is_converted() {
    let genome = genome_of(
        vec![
            (MEMORY, OTHER_MEMORY, learned()),
            (MEMORY, MEMORY, with(learned(), &[("plasticity_window", json!(7))])),
            (OTHER_MEMORY, ORDINARY, learned()),
        ],
        Vec::new(),
    );
    let migrated = convert_genome(&genome);
    assert_eq!(migrated.report.counts.learned_mappings, 3);
    assert_eq!(lite(&migrated).get_learned_mappings().len(), 3);
    assert_eq!(migrated.report.counts.connections_converted, 3);
    assert!(migrated.report.skipped_by_reason.is_empty(), "{:?}", migrated.report.skipped_by_reason);
}

#[test]
fn every_skip_has_its_own_reason() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "no window",
            with(learned(), &[("plasticity_window", Value::Null)]),
            SKIP_CONNECTION_LEARNED_NO_WINDOW,
        ),
        (
            "a window of 0",
            with(learned(), &[("plasticity_window", json!(0))]),
            SKIP_CONNECTION_LEARNED_NO_WINDOW,
        ),
        (
            "no constant",
            with(learned(), &[("plasticity_constant", Value::Null)]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "an unknown mode",
            with(learned(), &[("plasticity_mode", json!("hebb"))]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "a multiplier past 127",
            with(learned(), &[("ltp_multiplier", json!(200))]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "an eta of 0",
            with(learned(), &[("plasticity_eta", json!(0.0))]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "a window the rule can't hold",
            with(learned(), &[("plasticity_window", json!(40_000))]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "a decay without rstdp",
            with(learned(), &[("eligibility_decay_bursts", json!(5))]),
            SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
        ),
        (
            "modulators",
            with(learned(), &[("modulators", json!(["reward"]))]),
            SKIP_CONNECTION_MODULATORS,
        ),
        (
            "a reward source",
            with(learned(), &[("reward_source_area", json!("x"))]),
            SKIP_CONNECTION_PLASTIC_SOURCE_AREA,
        ),
        (
            "a classifier reward",
            with(learned(), &[("classifier_instance_reward", json!("x"))]),
            SKIP_CONNECTION_PLASTIC_CLASSIFIER_REWARD,
        ),
        (
            "a delay of 0",
            with(learned(), &[("synaptic_delay_bursts", json!(0))]),
            SKIP_CONNECTION_DELAY_ZERO,
        ),
        ("the list form", json!(["associative_memory", 1, 2]), SKIP_CONNECTION_LEGACY_FORM),
    ];
    for (what, connection, reason) in &cases {
        let migrated = convert(ORDINARY, vec![connection.clone()]);
        assert_eq!(reasons(&migrated), [Some(*reason)], "{what}");
        assert_eq!(migrated.report.counts.learned_mappings, 0, "{what}");
        assert!(lite(&migrated).get_learned_mappings().is_empty(), "{what}");
    }
    // Every reason of these is a different one
    let mut distinct: Vec<&str> = cases.iter().map(|(_, _, reason)| *reason).collect();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 7);
}

#[test]
fn a_source_that_is_not_a_working_memory_area_and_a_skipped_area_at_either_end_are_skipped() {
    // From an ordinary area into a memory area, and from an ordinary area into another
    let mut ordinary = area("O");
    ordinary["cortical_mapping_dst"][id_of(MEMORY)] = json!([learned()]);
    ordinary["cortical_mapping_dst"][id_of(OTHER_MEMORY)] = json!([learned()]);
    let migrated = convert_genome(&genome_of(Vec::new(), vec![(ORDINARY, ordinary)]));
    assert_eq!(
        reasons(&migrated),
        [
            Some(SKIP_CONNECTION_LEARNED_SOURCE_NOT_MEMORY),
            Some(SKIP_CONNECTION_LEARNED_SOURCE_NOT_MEMORY)
        ]
    );
    // A memory id without its switch is an ordinary area for the old core
    let mut unflagged = area("M");
    unflagged["cortical_mapping_dst"][id_of(ORDINARY)] = json!([learned()]);
    let migrated = convert_genome(&genome_of(Vec::new(), vec![(MEMORY, unflagged)]));
    assert_eq!(reasons(&migrated), [Some(SKIP_CONNECTION_LEARNED_SOURCE_NOT_MEMORY)]);
    // A memory area the new core can't hold, at the source and at the destination
    let mut skipped = memory_area("M");
    skipped["mp_change_mode"] = json!("differential");
    let migrated = convert_genome(&genome_of(
        vec![(MEMORY, ORDINARY, learned())],
        vec![(MEMORY, with(skipped.clone(), &[]))],
    ));
    assert_eq!(reasons(&migrated), [Some(SKIP_CONNECTION_SOURCE)]);
    let migrated = convert_genome(&genome_of(vec![(OTHER_MEMORY, MEMORY, learned())], vec![(MEMORY, skipped)]));
    assert_eq!(reasons(&migrated), [Some(SKIP_CONNECTION_DESTINATION)]);
    assert_eq!(migrated.report.counts.learned_mappings, 0);
}

#[test]
fn two_rules_for_a_pair_make_one_mapping_if_their_settings_are_the_same_and_none_if_they_differ() {
    let migrated = convert(ORDINARY, vec![learned(), learned()]);
    assert_eq!(reasons(&migrated), [None, None]);
    assert_eq!(
        (migrated.report.counts.learned_mappings, migrated.report.counts.connections_converted),
        (1, 2)
    );
    assert_eq!(migrated.report.connections[1].notes, [NOTE_SECOND_LEARNED_RULE]);
    assert!(migrated.report.connections[0].notes.is_empty());

    let migrated = convert(ORDINARY, vec![learned(), with(learned(), &[("ltp_multiplier", json!(4))])]);
    assert_eq!(
        reasons(&migrated),
        [Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS), Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS)]
    );
    assert_eq!(migrated.report.counts.learned_mappings, 0);
    // Another delay is another setting
    let migrated = convert(ORDINARY, vec![learned(), with(learned(), &[("synaptic_delay_bursts", json!(2))])]);
    assert_eq!(
        reasons(&migrated),
        [Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS), Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS)]
    );

    // A rule that is skipped for itself leaves the settings of the pair open: the readable ones of the pair are skipped too,
    // in both orders (the old core uses the last rule's settings for the whole pair)
    let refused = || with(learned(), &[("plasticity_window", json!(0))]);
    let migrated = convert(ORDINARY, vec![refused(), learned(), learned()]);
    assert_eq!(
        reasons(&migrated),
        [
            Some(SKIP_CONNECTION_LEARNED_NO_WINDOW),
            Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS),
            Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS)
        ]
    );
    assert_eq!(migrated.report.counts.learned_mappings, 0);
    let migrated = convert(ORDINARY, vec![learned(), refused()]);
    assert_eq!(
        reasons(&migrated),
        [Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS), Some(SKIP_CONNECTION_LEARNED_NO_WINDOW)]
    );
    assert_eq!(migrated.report.counts.learned_mappings, 0);
    // One that needs modulators, in both orders
    let modulated = || with(learned(), &[("modulators", json!({"dopamine": 1.0}))]);
    for connections in [vec![learned(), modulated()], vec![modulated(), learned()]] {
        let migrated = convert(ORDINARY, connections);
        assert_eq!(migrated.report.counts.learned_mappings, 0);
        assert!(reasons(&migrated).contains(&Some(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS)));
    }
    // Another pair is judged by itself
    let genome = genome_of(
        vec![
            (MEMORY, ORDINARY, learned()),
            (MEMORY, OTHER_MEMORY, with(learned(), &[("ltp_multiplier", json!(4))])),
            (MEMORY, ORDINARY, learned()),
        ],
        Vec::new(),
    );
    assert_eq!(convert_genome(&genome).report.counts.learned_mappings, 2);
}

#[test]
fn learned_mappings_are_counted_apart_from_plastic_and_fixed_connections() {
    // A fixed and a learning connection between the ordinary areas, and a learned one from the memory area
    let mut first = area("P");
    first["cortical_mapping_dst"] = json!({
        id_of(ORDINARY): [{"morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": false}],
        old_id(b'c', 8): [
            {"morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": true,
             "plasticity_window": 4, "plasticity_constant": 2, "ltp_multiplier": 3, "ltd_multiplier": 1, "plasticity_mode": "stdp"},
        ]
    });
    let mut genome = genome_of(vec![(MEMORY, ORDINARY, learned())], Vec::new());
    genome.blueprint.insert(old_id(b'c', 9), serde_json::from_value(first).expect("an area"));
    genome
        .blueprint
        .insert(old_id(b'c', 8), serde_json::from_value(area("Q")).expect("an area"));
    let migrated = convert_genome(&genome);
    let counts = &migrated.report.counts;
    assert_eq!(
        (counts.connections_total, counts.connections_converted),
        (3, 3),
        "{:?}",
        reasons(&migrated)
    );
    assert_eq!((counts.plastic_connections, counts.learned_mappings), (1, 1));
}

#[test]
fn a_converted_genome_saves_loads_and_saves_to_the_same_bytes_and_keeps_every_field() {
    let genome = genome_of(
        vec![
            (MEMORY, ORDINARY, learned_with_everything()),
            (
                MEMORY,
                OTHER_MEMORY,
                with(learned(), &[("plasticity_mode", json!("off")), ("synaptic_delay_bursts", json!(2))]),
            ),
        ],
        Vec::new(),
    );
    let migrated = convert_genome(&genome);
    assert_eq!(migrated.report.counts.learned_mappings, 2);
    let first = migrated.genome.to_file_bytes().expect("saves");
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).expect("loads");
    assert!(loaded.to_file_bytes().expect("saves again") == first);
    let GenomeStorageLiteOrFull::Lite(read_back) = &loaded else {
        panic!("lite")
    };
    assert_eq!(read_back.get_learned_mappings(), lite(&migrated).get_learned_mappings());
    // The same genome twice gives the same digest and bytes, and another setting another digest
    let twice = convert_genome(&genome);
    assert_eq!(twice.report.digest, migrated.report.digest);
    assert!(twice.genome.to_file_bytes().unwrap() == first);
    let other = convert_genome(&genome_of(
        vec![
            (MEMORY, ORDINARY, with(learned_with_everything(), &[("ltp_multiplier", json!(4))])),
            (
                MEMORY,
                OTHER_MEMORY,
                with(learned(), &[("plasticity_mode", json!("off")), ("synaptic_delay_bursts", json!(2))]),
            ),
        ],
        Vec::new(),
    ));
    assert_ne!(other.report.digest, migrated.report.digest);
    assert!(other.genome.to_file_bytes().unwrap() != first);
}

#[test]
fn a_genome_without_learned_connections_has_no_learned_mappings() {
    let migrated = convert_genome(&genome_of(Vec::new(), Vec::new()));
    assert_eq!(migrated.report.counts.learned_mappings, 0);
    assert!(lite(&migrated).get_learned_mappings().is_empty());
}
