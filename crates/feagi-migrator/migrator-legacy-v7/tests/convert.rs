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

/// The morphologies with every one of the 30 core names present, so that the old core would use the
/// file's own definitions. The ones not given are empty function definitions
fn with_all_core_rules(mut morphologies: Value) -> Value {
    for name in CORE_RULE_NAMES {
        if morphologies.get(name).is_none() {
            morphologies[name] = json!({"type": "functions", "class": "core", "parameters": {}});
        }
    }
    morphologies
}

fn functions() -> Value {
    json!({"type": "functions", "class": "core", "parameters": {}})
}

fn tile_composite() -> Value {
    json!({"type": "composite", "class": "core", "parameters": {"src_seed": [0, 0, 0], "src_pattern": [[0, 1]], "mapper_morphology": "projector"}})
}

/// The areas `A` (first size) and `B` (second size), the first connected to the second by the morphology
fn sized_pair_with(morphology_name: &str, morphology: Value, sizes: ([u32; 3], [u32; 3])) -> Migrated {
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", sizes.0, 1);
    connect(&mut first, &b, rule(morphology_name));
    run(&genome(vec![(a, first), (b, area("B", sizes.1, 1))], json!({ morphology_name: morphology })))
}

/// The connected pairs of the only connection, from the built genome: source x, y, z, rank, destination x, y, z, rank
fn pairs_of(migrated: &Migrated) -> Vec<Vec<u64>> {
    let dump = migrated.dump().unwrap();
    serde_json::from_value(serde_json::to_value(&dump.connections[0].pairs).unwrap()).unwrap()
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
    let dump = migrated.dump().unwrap();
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
fn a_selection_on_the_source_side_is_a_pattern_rule() {
    // y = 0 on the source side selects, so no simple rule says it. Each of the 9 voxels connects to the
    // same x, the next y and z 0 to 1: 18 pairs
    let migrated = pair_with("m", patterns(json!([[["*", 0, "*"], ["?", "?+1", "0..1"]]])), [3, 3, 3]);
    let connection = only_connection(&migrated);
    assert!(connection.converted, "{:?}", connection.skip_reason);
    assert_eq!(migrated.report.rules[0].form, "pattern");
    assert_eq!(connection.pairs, Some(18));
    let pairs = pairs_of(&migrated);
    assert!(pairs.contains(&vec![2, 0, 2, 0, 2, 1, 1, 0]) && pairs.contains(&vec![0, 0, 0, 0, 0, 1, 0, 0]));
    // The destination axes use every kind of element
    let migrated = pair_with("m", patterns(json!([[["*", "*", "*"], ["!", "?-1:?+1", "?+"]]])), [3, 3, 3]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "pattern");
}

#[test]
fn several_pairs_are_one_pattern_rule_and_a_voxel_reached_twice_is_one_pair() {
    let overlapping = patterns(json!([[[0, 0, 0], ["*", 0, 0]], [[0, 0, 0], [1, 0, 0]], [[1, 0, 0], [1, 0, 0]]]));
    let migrated = pair_with("m", overlapping, [2, 1, 1]);
    assert!(only_connection(&migrated).converted);
    assert_eq!(migrated.report.rules[0].form, "pattern");
    // (0,0,0) to both voxels, once each, and (1,0,0) to (1,0,0)
    assert_eq!(only_connection(&migrated).pairs, Some(3));
}

#[test]
fn a_pattern_with_nothing_readable_or_exact_is_skipped_with_its_own_reason() {
    for (pairs, reason) in [
        (json!([]), SKIP_CONNECTION_PATTERN),
        (json!([[["*", "*", "*"], ["nonsense", "?", "?"]]]), SKIP_CONNECTION_PATTERN_UNREADABLE),
        (json!([[["*", "*"], ["*", "*", "*"]]]), SKIP_CONNECTION_PATTERN_UNREADABLE),
        (json!([[[0, 0, 0], [3_000_000_000_i64, 0, 0]]]), SKIP_CONNECTION_PATTERN_TOO_LARGE),
        // The old core turns the end of this range into billions, the new rule into none
        (json!([[["*", "*", "*"], ["?-5:?-3", "?", "?"]]]), SKIP_CONNECTION_PATTERN_RANGE_BELOW_ZERO),
        (json!([[["*", "*", "*"], ["?", "?", "?-2:?-2"]]]), SKIP_CONNECTION_PATTERN_RANGE_BELOW_ZERO),
        // The old core's end of this range overflows
        (json!([[["*", "*", "*"], ["0..2147483647", "?", "?"]]]), SKIP_CONNECTION_PATTERN_TOO_LARGE),
    ] {
        let migrated = pair_with("m", patterns(pairs.clone()), [3, 3, 3]);
        assert_eq!(skip_reason(&migrated), Some(reason), "{pairs}");
    }
}

#[test]
fn an_offset_that_overflows_the_old_sum_is_skipped_and_a_small_one_is_not() {
    // Source positions up to 199,999,999 plus 2,000,000,000 do not fit the old core's 32 bit sum
    let selecting = patterns(json!([[[0, "*", "*"], ["?+2000000000", "?", "?"]]]));
    for (size, converted) in [(200_000_000u32, false), (4, true)] {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [size, 1, 1], 1);
        connect(&mut first, &b, rule("m"));
        let migrated = run(&genome(vec![(a, first), (b, area("B", [4, 1, 1], 1))], json!({"m": selecting.clone()})));
        assert_eq!(only_connection(&migrated).converted, converted, "{size}");
        if !converted {
            assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_PATTERN_TOO_LARGE));
        }
    }
}

#[test]
fn a_relative_range_that_stays_inside_is_converted() {
    // The same rule is exact when no source position that takes part has its end below 0
    for pairs in [
        json!([[["*", "*", "*"], ["?-1:?-1", "?", "?"]]]),
        json!([[[5, "*", "*"], ["?-5:?-3", "?", "?"]]]),
        // No source voxel takes part: x = 9 is outside, so there is nothing to compare
        json!([[[9, "*", "*"], ["?-5:?-3", "?", "?"]]]),
    ] {
        let migrated = pair_with("m", patterns(pairs.clone()), [6, 3, 3]);
        assert!(only_connection(&migrated).converted, "{pairs}: {:?}", skip_reason(&migrated));
    }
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
fn fixed_points_are_one_pattern_rule_for_every_pair_of_sizes() {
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
    assert_eq!(migrated.report.rules.len(), 1, "the rule does not hold the sizes");
    assert_eq!(migrated.report.rules[0].form, "pattern");
    let by_pairs: Vec<Option<u64>> = migrated.report.connections.iter().map(|connection| connection.pairs).collect();
    // A to B: the repeated pair once, the point outside A dropped. C to D: (3,0,0) is inside C, the first two are not
    assert_eq!(by_pairs, vec![Some(2), Some(2)]);
    let dump = migrated.dump().unwrap();
    let first_pairs = serde_json::to_value(&dump.connections[0].pairs).unwrap();
    assert_eq!(first_pairs, json!([[0, 0, 0, 0, 1, 0, 0, 0], [1, 1, 0, 0, 0, 1, 0, 0]]));
    let second_pairs = serde_json::to_value(&dump.connections[1].pairs).unwrap();
    assert_eq!(second_pairs, json!([[0, 0, 0, 0, 1, 0, 0, 0], [3, 0, 0, 0, 0, 0, 0, 0]]));
}

#[test]
fn the_projector_and_its_transposes_are_built_in_rules_whatever_the_sizes() {
    // Equal sizes: the rule itself, no stand in
    let migrated = sized_pair_with("projector", functions(), ([3, 2, 1], [3, 2, 1]));
    assert!(only_connection(&migrated).converted);
    assert_eq!(only_connection(&migrated).rule.as_deref(), Some("Projector (built in)"));
    assert_eq!(only_connection(&migrated).pairs, Some(6));
    assert!(migrated.report.rules.is_empty(), "a built in rule is not made");

    // Different sizes: 4x2 onto 2x2 folds two source voxels into each destination voxel
    let migrated = sized_pair_with("projector", functions(), ([4, 2, 1], [2, 2, 1]));
    assert!(only_connection(&migrated).converted);
    assert_eq!(only_connection(&migrated).pairs, Some(8));
    assert!(pairs_of(&migrated).contains(&vec![3, 1, 0, 0, 1, 1, 0, 0]));
    // A smaller source is spread: 1x1 onto 2x1 reaches both voxels
    let migrated = sized_pair_with("projector", functions(), ([1, 1, 1], [2, 1, 1]));
    assert_eq!(only_connection(&migrated).pairs, Some(2));

    // Each transpose swaps two axes: source (1,0,0) of the first goes to destination (0,1,0)
    for (name, rule_name, sizes, expected) in [
        ("transpose_xy", "Transpose XY (built in)", ([2, 3, 1], [3, 2, 1]), vec![1, 0, 0, 0, 0, 1, 0, 0]),
        ("transpose_yz", "Transpose YZ (built in)", ([1, 2, 3], [1, 3, 2]), vec![0, 1, 0, 0, 0, 0, 1, 0]),
        ("transpose_xz", "Transpose XZ (built in)", ([2, 1, 3], [3, 1, 2]), vec![1, 0, 0, 0, 0, 0, 1, 0]),
    ] {
        let migrated = sized_pair_with(name, functions(), sizes);
        let connection = only_connection(&migrated);
        assert!(connection.converted, "{name}: {:?}", connection.skip_reason);
        assert_eq!(connection.rule.as_deref(), Some(rule_name));
        assert_eq!(connection.pairs, Some(6), "{name}");
        assert!(pairs_of(&migrated).contains(&expected), "{name}");
    }
}

/// The old core connects destination 8 of 16 to source 6 of 14, where exact math gives 7
#[test]
fn a_projector_that_the_old_core_rounds_differently_becomes_a_list_of_its_pairs() {
    let migrated = sized_pair_with("projector", functions(), ([14, 2, 1], [16, 1, 1]));
    let connection = only_connection(&migrated);
    assert!(connection.converted, "{:?}", connection.skip_reason);
    assert_eq!((connection.pairs, migrated.report.rules[0].form.as_str()), (Some(32), "known list"));
    assert_eq!(connection.notes, [NOTE_PROJECTOR_LISTED]);
    let pairs = pairs_of(&migrated);
    for y in [0, 1] {
        assert!(pairs.contains(&vec![6, y, 0, 0, 8, 0, 0, 0]) && !pairs.contains(&vec![7, y, 0, 0, 8, 0, 0, 0]));
    }

    // The other way round, with the axes swapped, and with every neuron of a source voxel
    for (name, source, destination, pair) in [
        ("projector", [16, 1, 1], [14, 1, 1], [8, 0, 0, 0, 6, 0, 0, 0]),
        ("transpose_xy", [14, 1, 3], [1, 16, 3], [6, 0, 2, 1, 0, 8, 2, 0]),
        ("transpose_yz", [3, 14, 1], [3, 1, 16], [2, 6, 0, 1, 2, 0, 8, 0]),
        ("transpose_xz", [1, 3, 14], [16, 3, 1], [0, 2, 6, 1, 8, 2, 0, 0]),
    ] {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", source, 2);
        connect(&mut first, &b, rule(name));
        let migrated = run(&genome(vec![(a, first), (b, area("B", destination, 1))], json!({ name: functions() })));
        let pairs = pairs_of(&migrated);
        assert_eq!(migrated.report.rules[0].form, "known list", "{name}");
        assert_eq!(
            pairs.len(),
            2 * 16 * (source.iter().product::<u32>() / source.iter().max().unwrap()) as usize,
            "{name}"
        );
        assert!(pairs.contains(&pair.to_vec()), "{name} from {source:?}");
    }

    // Two of the same sizes share one list, as it is the same
    let (a, b, c) = (custom(1), custom(2), custom(3));
    let mut first = area("A", [14, 1, 1], 1);
    for destination in [&b, &c] {
        connect(&mut first, destination, rule("projector"));
    }
    let areas = vec![(a, first), (b, area("B", [16, 1, 1], 1)), (c, area("C", [16, 1, 1], 1))];
    assert_eq!(run(&genome(areas, json!({"projector": functions()}))).report.rules.len(), 1);
}

#[test]
fn a_projector_with_too_many_pairs_to_list_is_skipped() {
    let migrated = sized_pair_with("projector", functions(), ([14, 3000, 1], [16, 3000, 400]));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_LIST_TOO_LONG));
}

/// The destination voxels are those `randomizer_destination` of the old core draws for seed 7
#[test]
fn a_randomizer_keeps_its_seed_and_with_it_its_pairs() {
    let seeded = |seed: Value| {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [2, 1, 2], 2);
        let mut connection = rule("randomizer");
        connection["seed"] = seed;
        connect(&mut first, &b, connection);
        run(&genome(
            vec![(a, first), (b, area("B", [5, 4, 3], 1))],
            json!({"randomizer": functions()}),
        ))
    };
    let expected = [2u64, 56, 18, 4, 1, 9, 57, 23].iter().enumerate().map(|(source, to)| {
        let source = source as u64;
        vec![source % 2, 0, source / 2 % 2, source / 4, to % 5, to / 5 % 4, to / 20, 0]
    });
    let sorted = |mut pairs: Vec<Vec<u64>>| {
        pairs.sort();
        pairs
    };
    let expected = sorted(expected.collect());
    for seed in [json!(7), json!(7.0)] {
        let migrated = seeded(seed);
        assert_eq!(migrated.report.rules[0].form, "randomizer");
        assert!(only_connection(&migrated).notes.is_empty());
        assert_eq!(sorted(pairs_of(&migrated)), expected);
    }
    // Not a seed the old core can use. One is made up, the same every time
    for seed in [json!(null), json!(-7), json!(7.5), json!("7")] {
        let migrated = seeded(seed.clone());
        assert_eq!(only_connection(&migrated).notes, [NOTE_SEED_MADE_UP], "{seed}");
        assert_eq!(pairs_of(&migrated), pairs_of(&seeded(json!(null))), "{seed}");
        assert_ne!(sorted(pairs_of(&migrated)), expected, "{seed}");
    }
}

/// Connections with one seed share a rule, all others have one each
#[test]
fn randomizers_share_a_rule_only_if_they_share_the_seed() {
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [3, 1, 1], 1);
    for seed in [json!(1), json!(1), json!(2), json!(null), json!(null)] {
        let mut connection = rule("randomizer");
        connection["seed"] = seed;
        connect(&mut first, &b, connection);
    }
    let migrated = run(&genome(
        vec![(a, first), (b, area("B", [9, 9, 1], 1))],
        json!({"randomizer": functions()}),
    ));
    let rules: Vec<_> = migrated
        .report
        .connections
        .iter()
        .map(|connection| connection.rule.clone().unwrap())
        .collect();
    assert_eq!(migrated.report.rules.len(), 4);
    assert_eq!(rules[0], rules[1]);
    let distinct: std::collections::BTreeSet<_> = rules[1..].iter().collect();
    assert_eq!(distinct.len(), 4);
}

#[test]
fn a_projector_defined_as_vectors_or_patterns_is_wired_by_its_type() {
    // The old core looks at the name only for functions
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [3, 1, 1], 1);
    connect(&mut first, &b, rule("projector"));
    let morphologies = with_all_core_rules(json!({"projector": vectors(json!([[1, 0, 0]]))}));
    let migrated = run(&genome(vec![(a, first), (b, area("B", [3, 1, 1], 1))], morphologies));
    assert_eq!(migrated.report.rules[0].form, "vector");
    assert_eq!(only_connection(&migrated).pairs, Some(2));
}

#[test]
fn last_to_first_first_to_last_sweeper_and_rotator_are_built_in_rules() {
    let migrated = sized_pair_with("last_to_first", functions(), ([2, 2, 2], [2, 2, 2]));
    assert_eq!(only_connection(&migrated).rule.as_deref(), Some("Last to First (built in)"));
    assert_eq!(pairs_of(&migrated), vec![vec![1, 1, 1, 0, 0, 0, 0, 0]]);

    let migrated = sized_pair_with("first_to_last", functions(), ([2, 2, 2], [2, 2, 2]));
    assert_eq!(only_connection(&migrated).rule.as_deref(), Some("First to Last (built in)"));
    assert_eq!(pairs_of(&migrated), vec![vec![0, 0, 0, 0, 1, 1, 1, 0]]);

    // Each voxel to the next one, X first, then Y: nothing after the last
    let migrated = sized_pair_with("sweeper", functions(), ([2, 2, 1], [2, 2, 1]));
    assert_eq!(only_connection(&migrated).rule.as_deref(), Some("Sweeper (built in)"));
    let mut pairs = pairs_of(&migrated);
    pairs.sort();
    assert_eq!(pairs, vec![vec![0, 0, 0, 0, 1, 0, 0, 0], vec![0, 1, 0, 0, 1, 1, 0, 0], vec![1, 0, 0, 0, 0, 1, 0, 0]]);

    // Three layers: the middle one is the source turned by 0 degrees
    let migrated = sized_pair_with("rotator_z", functions(), ([2, 2, 1], [2, 2, 3]));
    let connection = only_connection(&migrated);
    assert!(connection.converted, "{:?}", connection.skip_reason);
    assert_eq!(connection.rule.as_deref(), Some("Rotator Z (built in)"));
    let pairs = pairs_of(&migrated);
    for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(pairs.contains(&vec![x, y, 0, 0, x, y, 1, 0]), "({x},{y})");
    }
}

#[test]
fn tile_as_a_composite_folds_a_larger_source_and_repeats_a_smaller_one() {
    let migrated = sized_pair_with("tile", tile_composite(), ([4, 4, 1], [2, 2, 1]));
    let connection = only_connection(&migrated);
    assert!(connection.converted, "{:?}", connection.skip_reason);
    assert_eq!(connection.rule.as_deref(), Some("Tile (built in)"));
    assert_eq!(connection.pairs, Some(16));
    assert!(pairs_of(&migrated).contains(&vec![3, 2, 0, 0, 1, 0, 0, 0]));
    // 2 onto 4 on one axis: source voxel 1 goes to destination 1 and 3
    let migrated = sized_pair_with("tile", tile_composite(), ([2, 1, 1], [4, 1, 1]));
    assert_eq!(only_connection(&migrated).pairs, Some(4));
}

#[test]
fn a_name_with_another_type_is_wired_as_the_old_core_does_and_skipped_when_it_has_no_equal() {
    // Tile as a function makes no synapses in the old core. The old core's definitions would replace
    // this one, so the file names all 30 core rules
    let migrated = {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [2, 2, 1], 1);
        connect(&mut first, &b, rule("tile"));
        run(&genome(vec![(a, first), (b, area("B", [2, 2, 1], 1))], with_all_core_rules(json!({}))))
    };
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_TILE_AS_FUNCTION));
    // A composite other than tile is not wired at all
    let migrated = sized_pair_with("other", tile_composite(), ([2, 2, 1], [2, 2, 1]));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_COMPOSITE));
    // A function with no built in rule
    for name in ["centered_projector", "unknown_thing"] {
        let migrated = sized_pair_with(name, functions(), ([2, 2, 1], [2, 2, 1]));
        assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_FUNCTION), "{name}");
    }
    // An unknown type
    let migrated = sized_pair_with("m", json!({"type": "strange", "parameters": {}}), ([2, 2, 1], [2, 2, 1]));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_TYPE));
}

#[test]
fn a_missing_type_is_inferred_from_the_parameters_like_the_old_core_does() {
    let two = [3, 1, 1];
    // vectors, patterns, composite, functions (empty parameters, a `function` key, no parameters)
    for (name, definition, form) in [
        ("m", json!({"parameters": {"vectors": [[1, 0, 0]]}}), Some("vector")),
        ("m", json!({"parameters": {"patterns": [[["*", 0, "*"], ["?", "?", "?"]]]}}), Some("pattern")),
        ("tile", json!({"parameters": {"src_seed": [0, 0, 0], "src_pattern": [[0, 1]], "mapper_morphology": "projector"}}), None),
        ("projector", json!({"parameters": {}}), None),
        ("projector", json!({"parameters": {"function": "x"}}), None),
        ("projector", json!({}), None),
    ] {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", two, 1);
        connect(&mut first, &b, rule(name));
        let migrated = run(&genome(vec![(a, first), (b, area("B", two, 1))], with_all_core_rules(json!({ name: definition.clone() }))));
        let connection = only_connection(&migrated);
        assert!(connection.converted, "{definition}: {:?}", connection.skip_reason);
        assert!(connection.notes.iter().any(|note| note == NOTE_TYPE_INFERRED), "{definition}");
        if let Some(form) = form {
            assert_eq!(migrated.report.rules[0].form, form);
        }
    }
    // A type that is present but unknown stays skipped, and a missing one that names nothing too
    for definition in [json!({"type": "strange", "parameters": {}}), json!({"parameters": {"something": 1}})] {
        let migrated = sized_pair_with("m", definition.clone(), (two, two));
        assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_TYPE), "{definition}");
    }
}

//region The old core's own definitions of the core rules

/// A genome whose morphology `block_to_block` is the vector (1, 0, 0), as some files define it, with a
/// connection that uses it between two areas of 3x1x1
fn block_to_block_genome(morphologies: Value) -> GenomeV7 {
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [3, 1, 1], 1);
    connect(&mut first, &b, rule("block_to_block"));
    genome(vec![(a, first), (b, area("B", [3, 1, 1], 1))], morphologies)
}

#[test]
fn when_a_core_rule_is_missing_the_old_cores_definitions_replace_the_files() {
    let file_definition = vectors(json!([[1, 0, 0]]));
    // 29 names are there and `last_to_first` is not: the file's definition of `block_to_block` is replaced
    let mut morphologies = with_all_core_rules(json!({ "block_to_block": file_definition.clone() }));
    morphologies.as_object_mut().unwrap().remove("last_to_first");
    let migrated = run(&block_to_block_genome(morphologies));
    let report = &migrated.report.core_rules;
    assert!(report.replaced);
    assert_eq!(report.missing, vec!["last_to_first".to_string()]);
    assert_eq!(report.used_and_different, vec!["block_to_block".to_string()]);
    assert!(report.used_and_added.is_empty());
    assert!(migrated.report.notes.iter().any(|note| note == NOTE_CORE_RULES_REPLACED));
    // The shipped one is the vector (0, 0, 0): each voxel to itself
    assert_eq!(pairs_of(&migrated), vec![vec![0, 0, 0, 0, 0, 0, 0, 0], vec![1, 0, 0, 0, 1, 0, 0, 0], vec![2, 0, 0, 0, 2, 0, 0, 0]]);
}

#[test]
fn when_all_core_rules_are_there_the_files_definitions_are_used() {
    let migrated = run(&block_to_block_genome(with_all_core_rules(json!({ "block_to_block": vectors(json!([[1, 0, 0]])) }))));
    let report = &migrated.report.core_rules;
    assert!(!report.replaced);
    assert!(report.missing.is_empty() && report.used_and_different.is_empty());
    assert!(!migrated.report.notes.iter().any(|note| note == NOTE_CORE_RULES_REPLACED));
    // The file's vector (1, 0, 0): each voxel to the next, the last has none
    assert_eq!(pairs_of(&migrated), vec![vec![0, 0, 0, 0, 1, 0, 0, 0], vec![1, 0, 0, 0, 2, 0, 0, 0]]);
}

#[test]
fn a_missing_definition_that_a_connection_uses_is_added() {
    // The file has no `tile`; the old core adds its own, which is a composite, so the connection converts
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [4, 4, 1], 1);
    connect(&mut first, &b, rule("tile"));
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 1], 1))], json!({})));
    assert_eq!(migrated.report.core_rules.used_and_added, vec!["tile".to_string()]);
    assert_eq!(only_connection(&migrated).rule.as_deref(), Some("Tile (built in)"));
    assert_eq!(migrated.report.core_rules.missing.len(), 30);
}

#[test]
fn a_function_defined_block_to_block_has_no_equal_when_the_file_is_complete() {
    // Complete file: the file's definition runs, and the old core's function of that name moves positions
    // past the edge to the last voxel, which the new core does not have
    let migrated = run(&block_to_block_genome(with_all_core_rules(json!({ "block_to_block": functions() }))));
    assert_eq!(skip_reason(&migrated), Some(SKIP_CONNECTION_FUNCTION));
}

//endregion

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

/// Converts one connection with the given value in one field, and says why it was skipped, if it was
fn skip_reason_with(key: &str, value: Value) -> Option<String> {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    connection[key] = value;
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all})));
    skip_reason(&migrated).map(str::to_string)
}

/// The old core reads the attractivity as an unsigned whole number, keeps it in one byte (cutting
/// off the rest), and a missing value or any other number is 100
#[test]
fn attractivity_follows_how_the_old_core_reads_it() {
    for (value, expected) in [
        (json!(0), Some(SKIP_CONNECTION_ATTRACTIVITY)),
        (json!(99), Some(SKIP_CONNECTION_ATTRACTIVITY)),
        (json!(100), None),
        (json!(255), None),
        (json!(256), Some(SKIP_CONNECTION_ATTRACTIVITY_WRAPS)),
        (json!(300), Some(SKIP_CONNECTION_ATTRACTIVITY_WRAPS)),
        (json!(355), Some(SKIP_CONNECTION_ATTRACTIVITY_WRAPS)),
        // 356 is 100 in one byte, so every synapse is wired
        (json!(356), None),
        (json!(1000), None),
        (json!(1100), Some(SKIP_CONNECTION_ATTRACTIVITY_WRAPS)),
        // Not whole and unsigned: read as the default
        (json!(50.0), None),
        (json!(50.5), None),
        (json!(300.0), None),
        (json!(-5), None),
        (json!(-300), None),
    ] {
        assert_eq!(skip_reason_with("synapse_attractivity", value.clone()).as_deref(), expected, "{value}");
    }
}

/// The old core reads the delay as an unsigned whole number in one byte, refuses 0, and reads a
/// missing value, any other number, and one above 255, as 1
#[test]
fn delay_follows_how_the_old_core_reads_it() {
    for (value, expected) in [
        (json!(0), Some(SKIP_CONNECTION_DELAY_ZERO)),
        (json!(1), None),
        (json!(2), Some(SKIP_CONNECTION_DELAY)),
        (json!(255), Some(SKIP_CONNECTION_DELAY)),
        (json!(256), None),
        (json!(100000), None),
        (json!(0.0), None),
        (json!(0.5), None),
        (json!(3.0), None),
        (json!(2.5), None),
        (json!(-1), None),
    ] {
        assert_eq!(skip_reason_with("synaptic_delay_bursts", value.clone()).as_deref(), expected, "{value}");
    }
}

#[test]
fn a_missing_attractivity_and_delay_convert() {
    // `rule` sets the delay, so take it away as well
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    connection.as_object_mut().unwrap().remove("synaptic_delay_bursts");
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
    let dump = migrated.dump().unwrap();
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
    let dump = migrated.dump().unwrap();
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

/// An old fire limit of 65,535 means no limit, which the new model writes as 0. The ones next to it stay
#[test]
fn the_old_no_limit_fire_limit_becomes_zero() {
    let limit_text = |limit: u32| {
        let mut limited = area("Limited", [2, 2, 2], 1);
        limited["consecutive_fire_cnt_max"] = json!(limit);
        built_area_text(&run(&genome(vec![(custom(1), limited)], json!({}))))
    };
    assert_has(&limit_text(65_535), "consecutive_fire_count_max: 0,");
    assert_has(&limit_text(65_534), "consecutive_fire_count_max: 65534,");
    assert_has(&limit_text(3), "consecutive_fire_count_max: 3,");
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
