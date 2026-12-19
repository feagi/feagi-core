//! The 7 to 8 step on small made up genomes, one test per case of the design (section 5, item 8).
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use feagi_genome::basis::brain_region::BrainRegionID;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use migrator_legacy_v7::constants::*;
use migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use migrator_legacy_v7::report::{ChainSummary, ConnectionEntry};
use migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

//region Helpers

fn old_id(kind: u8, tag: u8) -> String {
    STANDARD.encode([kind, tag, 1, 2, 3, 4, 5, 6])
}

fn custom(tag: u8) -> String {
    old_id(b'c', tag)
}

fn power_id() -> String {
    STANDARD.encode(OLD_POWER_ID)
}

fn area(name: &str, dimensions: [u32; 3], density: u32) -> Value {
    json!({
        "cortical_name": name,
        "block_boundaries": dimensions,
        "per_voxel_neuron_cnt": density,
        "relative_coordinate": [1, 2, 3],
        "2d_coordinate": [4, 5],
        "refractory_period": 2,
        "firing_threshold": 1.5,
        "firing_threshold_limit": 0.0,
        "firing_threshold_increment_x": 0.25,
        "firing_threshold_increment_y": 0.0,
        "firing_threshold_increment_z": 0.0,
        "leak_coefficient": 0.5,
        "leak_variability": 0.0,
        "neuron_excitability": 1.0,
        "postsynaptic_current": 3.0,
        "postsynaptic_current_max": 30.0,
        "degeneration": 0.0,
        "psp_uniform_distribution": false,
        "mp_charge_accumulation": true,
        "mp_driven_psp": false,
        "consecutive_fire_cnt_max": 0,
        "snooze_length": 0,
        "cortical_mapping_dst": {}
    })
}

/// Adds one connection to the area
fn connect(area: &mut Value, destination: &str, rule: Value) {
    let list = &mut area["cortical_mapping_dst"][destination];
    if list.is_null() {
        *list = json!([]);
    }
    if let Some(list) = list.as_array_mut() {
        list.push(rule);
    }
}

fn rule(morphology: &str) -> Value {
    json!({"morphology_id": morphology, "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": false})
}

fn patterns(pairs: Value) -> Value {
    json!({"type": "patterns", "class": "custom", "parameters": {"patterns": pairs}})
}

fn vectors(list: Value) -> Value {
    json!({"type": "vectors", "class": "custom", "parameters": {"vectors": list}})
}

fn genome(areas: Vec<(String, Value)>, morphologies: Value) -> GenomeV7 {
    genome_with_regions(areas, morphologies, json!({}))
}

fn genome_with_regions(areas: Vec<(String, Value)>, morphologies: Value, regions: Value) -> GenomeV7 {
    let blueprint: serde_json::Map<String, Value> = areas.into_iter().collect();
    let document = json!({
        "genome_id": "test genome",
        "genome_title": "Test",
        "genome_schema_version": 7,
        "blueprint": blueprint,
        "brain_regions": regions,
        "neuron_morphologies": morphologies,
        "physiology": {"simulation_timestep": 0.05, "max_age": 5}
    });
    serde_json::from_value(document).expect("the made up genome has the version 7 shape")
}

fn run(genome: &GenomeV7) -> Migrated {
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

/// Two areas of the same size, the first connected to the second by the morphology
fn pair_with(morphology_name: &str, morphology: Value, size: [u32; 3]) -> Migrated {
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", size, 1);
    connect(&mut first, &b, rule(morphology_name));
    let second = area("B", size, 1);
    run(&genome(vec![(a, first), (b, second)], json!({ morphology_name: morphology })))
}

fn only_connection(migrated: &Migrated) -> &ConnectionEntry {
    assert_eq!(migrated.report.connections.len(), 1);
    &migrated.report.connections[0]
}

fn skip_reason(migrated: &Migrated) -> Option<&str> {
    only_connection(migrated).skip_reason.as_deref()
}

//endregion

//region Patterns: each row of the table

#[test]
fn any_to_all_is_the_built_in_all_to_all() {
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]])), [3, 3, 3]);
    let connection = only_connection(&migrated);
    assert!(connection.converted, "{:?}", connection.skip_reason);
    assert_eq!(connection.rule.as_deref(), Some("All to All (built in)"));
    assert_eq!(connection.pairs, Some(27 * 27));
    assert!(migrated.report.rules.is_empty(), "the built in rule is not made again");
}

#[test]
fn any_to_one_voxel_is_all_to_voxel() {
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], [1, 1, 1]]])), [3, 3, 3]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "all to voxel");
    assert_eq!(only_connection(&migrated).pairs, Some(27));
}

#[test]
fn one_voxel_to_all_is_voxel_to_all() {
    let migrated = pair_with("m", patterns(json!([[[1, 1, 1], ["*", "*", "*"]]])), [3, 3, 3]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "voxel to all");
    assert_eq!(only_connection(&migrated).pairs, Some(27));
}

#[test]
fn one_voxel_to_a_voxel_is_single_voxel() {
    // Exact numbers, `?` and steps on the destination side: (1, 1, 1) goes to (2, 1, 0)
    let migrated = pair_with("m", patterns(json!([[[1, 1, 1], [2, "?", "?-1"]]])), [3, 3, 3]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "single voxel");
    assert_eq!(only_connection(&migrated).pairs, Some(1));
    let dump = migrated.dump();
    let pairs = serde_json::to_value(&dump.connections[0].pairs).unwrap();
    assert_eq!(pairs, json!([[1, 1, 1, 0, 2, 1, 0, 0]]));
}

#[test]
fn any_to_steps_is_a_vector() {
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], ["?+1", "?", "?"]]])), [3, 3, 3]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "vector");
    // 2 of the 3 positions on the first axis have a target, in 3 x 3 rows
    assert_eq!(only_connection(&migrated).pairs, Some(18));
}

#[test]
fn any_other_pattern_is_skipped() {
    // A wildcard on the source side next to an exact number is a selection, not "any"
    let migrated = pair_with("m", patterns(json!([[["*", "*", 0], ["?", "?", 1]]])), [3, 3, 3]);
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_PATTERN));
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], ["!", "?", "?"]]])), [3, 3, 3]);
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_PATTERN));
}

#[test]
fn a_question_mark_on_the_source_side_means_any() {
    let migrated = pair_with("m", patterns(json!([[["?", "?", "?"], ["*", "*", "*"]]])), [2, 2, 2]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(only_connection(&migrated).pairs, Some(8 * 8));
    // `?+1` on the source side is any as well
    let migrated = pair_with("m", patterns(json!([[["?+1", "?-1", "?"], [0, 0, 0]]])), [2, 2, 2]);
    assert_eq!(migrated.report.rules[0].form, "all to voxel");
}

#[test]
fn a_negative_position_is_skipped() {
    let migrated = pair_with("m", patterns(json!([[[0, 0, 0], [-1, 0, 0]]])), [2, 2, 2]);
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_PATTERN_NEGATIVE));
}

//endregion

//region Vectors, fixed points, projector

#[test]
fn repeated_vectors_are_removed() {
    let migrated = pair_with("v", vectors(json!([[1, 0, 0], [1, 0, 0], [0, 1, 0]])), [3, 3, 3]);
    let connection = only_connection(&migrated);
    assert!(connection.converted);
    assert!(connection.notes.iter().any(|note| note == NOTE_REPEATED_VECTORS));
    // Two distinct vectors, 18 targets each
    assert_eq!(connection.pairs, Some(36));
}

#[test]
fn fixed_points_between_two_pairs_of_sizes_make_two_known_lists() {
    let fixed = patterns(json!([
        [[0, 0, 0], [1, 0, 0]],
        [[1, 1, 0], [0, 1, 0]],
        [[1, 1, 0], [0, 1, 0]],
        [[3, 0, 0], [0, 0, 0]]
    ]));
    let (a, b, c, d) = (custom(1), custom(2), custom(3), custom(4));
    let mut first = area("A", [2, 2, 1], 1);
    connect(&mut first, &b, rule("fixed"));
    let mut third = area("C", [4, 1, 1], 1);
    connect(&mut third, &d, rule("fixed"));
    let migrated = run(&genome(
        vec![(a, first), (b, area("B", [2, 2, 1], 1)), (c, third), (d, area("D", [4, 1, 1], 1))],
        json!({"fixed": fixed}),
    ));
    assert_eq!(migrated.report.rules.len(), 2, "one list per pair of sizes");
    assert_ne!(migrated.report.rules[0].id, migrated.report.rules[1].id);
    assert_ne!(migrated.report.rules[0].name, migrated.report.rules[1].name);
    assert!(migrated.report.rules.iter().all(|rule| rule.form == "known list"));
    let by_pairs: Vec<Option<u64>> = migrated.report.connections.iter().map(|connection| connection.pairs).collect();
    // A to B: the repeated pair once, the point outside A dropped. C to D: (3,0,0) is inside C, the first two are not
    assert_eq!(by_pairs, vec![Some(2), Some(2)]);
    let dump = migrated.dump();
    let first_pairs = serde_json::to_value(&dump.connections[0].pairs).unwrap();
    assert_eq!(first_pairs, json!([[0, 0, 0, 0, 1, 0, 0, 0], [1, 1, 0, 0, 0, 1, 0, 0]]));
    let second_pairs = serde_json::to_value(&dump.connections[1].pairs).unwrap();
    assert_eq!(second_pairs, json!([[0, 0, 0, 0, 1, 0, 0, 0], [3, 0, 0, 0, 0, 0, 0, 0]]));
}

#[test]
fn the_projector_between_equal_sizes_is_a_zero_vector() {
    let projector = json!({"type": "functions", "class": "core", "parameters": {}});
    let migrated = pair_with("projector", projector.clone(), [3, 2, 1]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "vector (zero)");
    assert_eq!(only_connection(&migrated).pairs, Some(6));

    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [3, 2, 1], 1);
    connect(&mut first, &b, rule("projector"));
    let migrated = run(&genome(vec![(a, first), (b, area("B", [3, 2, 2], 1))], json!({"projector": projector})));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_PROJECTOR_SIZES));
}

//endregion

//region Connections the new core would wire differently

#[test]
fn attractivity_delay_and_modulators_skip_the_connection() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    for (key, value, reason) in [
        ("synapse_attractivity", json!(50), SKIP_CONNECTION_ATTRACTIVITY),
        ("synaptic_delay_bursts", json!(3), SKIP_CONNECTION_DELAY),
        ("modulators", json!(["a"]), SKIP_CONNECTION_MODULATORS),
    ] {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [2, 2, 2], 1);
        let mut connection = rule("m");
        connection[key] = value;
        connect(&mut first, &b, connection);
        let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all.clone()})));
        assert_eq!(skip_reason(&migrated), Some(reason), "{key}");
    }
    // Full attractivity and no extra delay convert
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    connection["synapse_attractivity"] = json!(100.0);
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all})));
    assert!(only_connection(&migrated).converted);
}

#[test]
fn several_neurons_per_destination_voxel_skip_the_connection() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 1, 1], 1);
    connect(&mut first, &b, rule("m"));
    let migrated = run(&genome(
        vec![(a.clone(), first), (b.clone(), area("B", [2, 1, 1], 3))],
        json!({"m": all.clone()}),
    ));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_DENSITY));

    // Several neurons per source voxel are fine
    let mut first = area("A", [2, 1, 1], 3);
    connect(&mut first, &b, rule("m"));
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 1, 1], 1))], json!({"m": all})));
    assert!(only_connection(&migrated).converted);
    assert_eq!(only_connection(&migrated).pairs, Some(6 * 2));
}

#[test]
fn a_plastic_connection_is_built_at_its_starting_strength() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [1, 1, 1], 1);
    let mut connection = rule("m");
    connection["plasticity_flag"] = json!(true);
    connection["ltp_multiplier"] = json!(2);
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [1, 1, 1], 1))], json!({"m": all})));
    assert!(only_connection(&migrated).converted);
    assert!(only_connection(&migrated).notes.iter().any(|note| note == NOTE_PLASTIC));
    assert_eq!(migrated.report.counts.plastic_connections, 1);
}

#[test]
fn the_sign_of_the_multiplier_is_kept() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [1, 1, 1], 1);
    let mut connection = rule("m");
    connection["postSynapticCurrent_multiplier"] = json!(-4.5);
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [1, 1, 1], 1))], json!({"m": all})));
    // Read back from the built genome
    let dump = migrated.dump();
    assert_eq!(dump.connections[0].strength, 4.5);
    assert!(dump.connections[0].inhibitory);
}

//endregion

//region Areas

#[test]
fn a_percent_excitability_becomes_a_fraction() {
    let (a, b, c) = (custom(1), custom(2), custom(3));
    let mut percent = area("percent", [1, 1, 1], 1);
    percent["neuron_excitability"] = json!(25.0);
    let mut fraction = area("fraction", [1, 1, 1], 1);
    fraction["neuron_excitability"] = json!(0.5);
    let mut capped = area("capped", [1, 1, 1], 1);
    capped["neuron_excitability"] = json!(250.0);
    let migrated = run(&genome(vec![(a.clone(), percent), (b.clone(), fraction), (c.clone(), capped)], json!({})));
    let excitability = |id: &str| {
        migrated
            .areas
            .iter()
            .find(|area| area.old_id == id)
            .and_then(|area| area.settings.model.clone())
            .map(|model| model.excitability)
    };
    assert_eq!(excitability(&a), Some(0.25));
    assert_eq!(excitability(&b), Some(0.5));
    assert_eq!(excitability(&c), Some(1.0));
    assert!(
        migrated
            .report
            .areas
            .iter()
            .find(|entry| entry.old_id == a)
            .is_some_and(|entry| entry.notes.iter().any(|note| note == NOTE_PERCENT_EXCITABILITY))
    );
}

#[test]
fn every_setting_is_written_out() {
    let id = custom(1);
    let migrated = run(&genome(vec![(id, area("A", [2, 3, 4], 2))], json!({})));
    let area = &migrated.areas[0];
    assert_eq!(area.dimensions, [2, 3, 4]);
    assert_eq!(area.neurons_per_voxel, 2);
    assert_eq!(area.settings.cortical_level_psp, 3.0);
    let model = area.settings.model.clone().expect("a processing area has the model");
    assert_eq!(model.refractory_period, 2.0);
    assert_eq!(model.firing_threshold, 1.5);
    assert_eq!(model.firing_threshold_increment, [0.25, 0.0, 0.0]);
    assert!(model.is_accumulating_charge);
}

#[test]
fn power_that_is_not_one_neuron_is_skipped() {
    let power = power_id();
    let migrated = run(&genome(vec![(power.clone(), area("Power", [2, 1, 1], 1))], json!({})));
    assert_eq!(migrated.report.areas[0].skip_reason.as_deref(), Some(SKIP_POWER_SIZE));
    let migrated = run(&genome(vec![(power, area("Power", [1, 1, 1], 1))], json!({})));
    assert!(migrated.report.areas[0].converted);
    assert_eq!(migrated.areas[0].settings.cortical_level_psp, 3.0);
}

#[test]
fn memory_sensor_motor_and_other_core_areas_are_skipped_with_a_reason() {
    let areas = vec![
        (old_id(b'm', 1), area("memory", [1, 1, 1], 1)),
        (old_id(b'i', 2), area("sensor", [1, 1, 1], 1)),
        (old_id(b'o', 3), area("motor", [1, 1, 1], 1)),
        (old_id(b'g', 4), area("modulator", [1, 1, 1], 1)),
        (old_id(b'_', 5), area("core", [1, 1, 1], 1)),
        ("not base64".to_string(), area("bad", [1, 1, 1], 1)),
        (custom(6), area("kept", [1, 1, 1], 1)),
    ];
    let migrated = run(&genome(areas, json!({})));
    assert_eq!(migrated.report.counts.areas_total, 7);
    assert_eq!(migrated.report.counts.areas_converted, 1);
    assert!(
        migrated
            .report
            .areas
            .iter()
            .filter(|entry| !entry.converted)
            .all(|entry| entry.skip_reason.is_some())
    );
}

#[test]
fn keys_nobody_reads_are_named() {
    let id = custom(1);
    let mut strange = area("A", [1, 1, 1], 1);
    strange["a_key_from_the_future"] = json!(1);
    let migrated = run(&genome(vec![(id, strange)], json!({})));
    let unaccounted: Vec<&str> = migrated.report.unaccounted_keys.iter().map(|key| key.key.as_str()).collect();
    assert_eq!(unaccounted, vec!["a_key_from_the_future"]);
}

//endregion

//region Regions

#[test]
fn a_genome_without_regions_gets_a_root_and_an_added_region() {
    let migrated = run(&genome(
        vec![(custom(1), area("A", [1, 1, 1], 1)), (power_id(), area("Power", [1, 1, 1], 1))],
        json!({}),
    ));
    let roles: Vec<&str> = migrated.report.regions.iter().map(|region| region.role.as_str()).collect();
    assert_eq!(roles, vec!["root", "added"]);
    assert_eq!(migrated.report.regions[0].name, "Test");
    assert!(migrated.report.notes.iter().any(|note| note == NOTE_ROOT_MADE_UP));
    // Made up ids are version 7 UUIDs, the same on every run
    let again = run(&genome(
        vec![(custom(1), area("A", [1, 1, 1], 1)), (power_id(), area("Power", [1, 1, 1], 1))],
        json!({}),
    ));
    assert_eq!(migrated.report.regions[0].new_id, again.report.regions[0].new_id);
    assert!(BrainRegionID::try_from_uuid_str(&migrated.report.regions[0].new_id).is_ok());
}

#[test]
fn a_region_id_that_is_not_version_7_is_derived() {
    let v7 = "01a275eb-3362-77b9-9a49-f21e368e2c19";
    let regions = json!({
        "root-region": {"region_id": "root-region", "name": "Root Brain Region", "cortical_areas": [], "properties": {}},
        "not a uuid": {"region_id": "not a uuid", "name": "Odd", "cortical_areas": [custom(1)], "properties": {"parent_region_id": "root-region", "coordinate_3d": [7, 8, 9]}},
        v7: {"region_id": v7, "name": "Fine", "cortical_areas": [custom(2)], "properties": {"parent_region_id": "root-region"}}
    });
    let migrated = run(&genome_with_regions(
        vec![(custom(1), area("A", [1, 1, 1], 1)), (custom(2), area("B", [1, 1, 1], 1))],
        json!({}),
        regions,
    ));
    let find = |old: &str| {
        migrated
            .report
            .regions
            .iter()
            .find(|region| region.old_id == old)
            .expect("the region is in the report")
    };
    assert_eq!(find(v7).new_id, v7, "a version 7 id is kept");
    assert_ne!(find("not a uuid").new_id, "not a uuid");
    assert!(BrainRegionID::try_from_uuid_str(&find("not a uuid").new_id).is_ok());
    assert!(find("not a uuid").notes.iter().any(|note| note == NOTE_REGION_ID_DERIVED));
    assert_eq!(find("root-region").role, "root");
    // Nothing was in the root, so there is no added region
    assert!(migrated.report.regions.iter().all(|region| region.role != "added"));
}

#[test]
fn power_in_an_inner_region_goes_to_the_root() {
    let v7 = "01a275eb-3362-77b9-9a49-f21e368e2c19";
    let regions = json!({
        "root-region": {"region_id": "root-region", "name": "Root", "cortical_areas": [], "properties": {}},
        v7: {"region_id": v7, "name": "Inner", "cortical_areas": [power_id()], "properties": {"parent_region_id": "root-region"}}
    });
    let migrated = run(&genome_with_regions(vec![(power_id(), area("Power", [1, 1, 1], 1))], json!({}), regions));
    assert!(migrated.report.areas[0].converted);
    assert!(migrated.report.areas[0].notes.iter().any(|note| note == NOTE_POWER_MOVED));
}

//endregion

//region Repeatability

#[test]
fn two_runs_give_the_same_report() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let build = || {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [2, 2, 2], 1);
        connect(&mut first, &b, rule("m"));
        genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all.clone()}))
    };
    let first = run(&build()).report.to_json().expect("the report is JSON");
    let second = run(&build()).report.to_json().expect("the report is JSON");
    assert_eq!(first, second);
}

//endregion

#[test]
fn the_dump_connection_comes_from_the_built_genome() {
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]])), [2, 1, 1]);
    let dump = migrated.dump();
    assert_eq!(dump.connections.len(), 1);
    assert_eq!(dump.connections[0].source, custom(1));
    assert_eq!(dump.connections[0].destination, custom(2));
    assert_eq!(dump.connections[0].pair_count, 4);
    assert_eq!(dump.connections[0].strength, 1.0);
}

//region The built areas, read from the genome

/// The Debug text of the only area of the built genome, with all white space made a single space.
/// The container keeps its fields private, so this is the way to read what the builder was given
fn built_area_text(migrated: &Migrated) -> String {
    let GenomeStorageLiteOrFull::Lite(genome) = &migrated.genome else {
        panic!("the step builds the lite form");
    };
    assert_eq!(genome.get_cortical_areas().len(), 1);
    let container = genome.get_cortical_areas().values().next().expect("one area");
    format!("{container:#?}").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn assert_has(text: &str, expected: &str) {
    assert!(text.contains(expected), "the built area does not hold `{expected}`");
}

/// A potential or a period as the Debug text writes it
fn potential(name: &str, value: f32) -> String {
    format!("{name}: CorticalAreaNeuronPotential( {value:?}, )")
}

fn period_text(name: &str, value: f32) -> String {
    format!("{name}: Period( {value:?}, )")
}

#[test]
fn a_custom_area_is_built_with_every_setting_where_it_belongs() {
    // Every value differs from every other and from the default
    let mut quirk = area("Quirk", [5, 3, 7], 4);
    for (key, value) in [
        ("refractory_period", json!(3.0)),
        ("firing_threshold", json!(1.25)),
        ("firing_threshold_limit", json!(9.5)),
        ("firing_threshold_increment_x", json!(0.5)),
        ("firing_threshold_increment_y", json!(0.75)),
        ("firing_threshold_increment_z", json!(0.875)),
        ("leak_coefficient", json!(0.15625)),
        ("leak_variability", json!(0.0625)),
        ("neuron_excitability", json!(0.4375)),
        ("postsynaptic_current", json!(6.5)),
        ("postsynaptic_current_max", json!(77.0)),
        ("degeneration", json!(0.3125)),
        ("psp_uniform_distribution", json!(false)),
        ("mp_charge_accumulation", json!(true)),
        ("mp_driven_psp", json!(true)),
        ("consecutive_fire_cnt_max", json!(6)),
        ("snooze_length", json!(4.0)),
    ] {
        quirk[key] = value;
    }
    let migrated = run(&genome(vec![(custom(1), quirk)], json!({})));
    let text = built_area_text(&migrated);

    assert_has(&text, "name: \"Quirk\"");
    assert_has(&text, "dimensions: [ 5, 3, 7, 4, ]");
    // The area level psp and its two flags
    assert_has(&text, &potential("cortical_level_psp", 6.5));
    assert_has(&text, "is_psp_uniform: false,");
    assert_has(&text, "is_psp_using_neuron_potential: true,");
    // The 12 settings of the model; its own psp stays 0
    assert_has(&text, &period_text("refractory_period", 3.0));
    assert_has(&text, &potential("firing_threshold", 1.25));
    assert_has(&text, &potential("firing_threshold_limit", 9.5));
    assert_has(&text, &potential("leak_coefficient", 0.15625));
    assert_has(&text, &potential("leak_variability", 0.0625));
    assert_has(&text, &potential("postsynaptic_current", 0.0));
    assert_has(&text, &potential("postsynaptic_current_max", 77.0));
    assert_has(&text, &potential("degeneration", 0.3125));
    assert_has(&text, &potential("excitability", 0.4375));
    assert_has(&text, "consecutive_fire_count_max: 6,");
    assert_has(&text, &period_text("snooze_period", 4.0));
    assert_has(&text, "is_accumulating_charge: true,");
    // The 3 threshold steps
    assert_has(&text, &potential("firing_threshold_increment_x", 0.5));
    assert_has(&text, &potential("firing_threshold_increment_y", 0.75));
    assert_has(&text, &potential("firing_threshold_increment_z", 0.875));
    // The start countdown of each neuron
    assert_has(&text, &period_text("refractory_countdown", 0.0));
}

#[test]
fn power_is_built_with_its_psp_and_flags_where_they_belong() {
    let mut power = area("Power", [1, 1, 1], 1);
    power["postsynaptic_current"] = json!(7.25);
    power["psp_uniform_distribution"] = json!(false);
    power["mp_driven_psp"] = json!(true);
    let migrated = run(&genome(vec![(power_id(), power)], json!({})));
    let text = built_area_text(&migrated);

    assert_has(&text, "name: \"Power\"");
    assert_has(&text, "dimensions: [ 1, 1, 1, 1, ]");
    assert_has(&text, &potential("cortical_level_psp", 7.25));
    assert_has(&text, "is_psp_uniform: false,");
    assert_has(&text, "is_psp_using_neuron_potential: true,");
}

//endregion
