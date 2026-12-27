//! The 7 to 8 step on small made up genomes, one test per case of the design (section 5, item 8).
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use crate::migrator_legacy_v7::report::{ChainSummary, ConnectionEntry};
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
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

fn skip_reason(migrated: &Migrated) -> Option<SkipReason> {
    only_connection(migrated).skip_reason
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
        (json!([]), SkipReason::ConnectionPattern),
        (json!([[["*", "*", "*"], ["nonsense", "?", "?"]]]), SkipReason::ConnectionPatternUnreadable),
        (json!([[["*", "*"], ["*", "*", "*"]]]), SkipReason::ConnectionPatternUnreadable),
        (json!([[[0, 0, 0], [3_000_000_000_i64, 0, 0]]]), SkipReason::ConnectionPatternTooLarge),
        // The old core turns the end of this range into billions, the new rule into none
        (json!([[["*", "*", "*"], ["?-5:?-3", "?", "?"]]]), SkipReason::ConnectionPatternRangeBelowZero),
        (json!([[["*", "*", "*"], ["?", "?", "?-2:?-2"]]]), SkipReason::ConnectionPatternRangeBelowZero),
        // The old core's end of this range overflows
        (json!([[["*", "*", "*"], ["0..2147483647", "?", "?"]]]), SkipReason::ConnectionPatternTooLarge),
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
            assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionPatternTooLarge));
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
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionPatternNegative));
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
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionListTooLong));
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
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionTileAsFunction));
    // A composite other than tile is not wired at all
    let migrated = sized_pair_with("other", tile_composite(), ([2, 2, 1], [2, 2, 1]));
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionComposite));
    // A function with no built in rule
    for name in ["centered_projector", "unknown_thing"] {
        let migrated = sized_pair_with(name, functions(), ([2, 2, 1], [2, 2, 1]));
        assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionFunction), "{name}");
    }
    // An unknown type
    let migrated = sized_pair_with("m", json!({"type": "strange", "parameters": {}}), ([2, 2, 1], [2, 2, 1]));
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionType));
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
        assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionType), "{definition}");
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
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionFunction));
}

//endregion

//endregion

//region Connections the new core would wire differently

#[test]
fn attractivity_skips_the_connection() {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    for (key, value, reason) in [("synapse_attractivity", json!(50), SkipReason::ConnectionAttractivity)] {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [2, 2, 2], 1);
        let mut connection = rule("m");
        connection[key] = value;
        connect(&mut first, &b, connection);
        let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all.clone()})));
        assert_eq!(skip_reason(&migrated), Some(reason), "{key}");
    }
    // Full attractivity converts
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    connection["synapse_attractivity"] = json!(100.0);
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all})));
    assert!(only_connection(&migrated).converted);
}

/// Converts one connection with the given value in one field, and says why it was skipped, if it was
fn skip_reason_with(key: &str, value: Value) -> Option<SkipReason> {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    connection[key] = value;
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all})));
    skip_reason(&migrated)
}

/// The old core reads the attractivity as an unsigned whole number, keeps it in one byte (cutting
/// off the rest), and a missing value or any other number is 100
#[test]
fn attractivity_follows_how_the_old_core_reads_it() {
    for (value, expected) in [
        (json!(0), Some(SkipReason::ConnectionAttractivity)),
        (json!(99), Some(SkipReason::ConnectionAttractivity)),
        (json!(100), None),
        (json!(255), None),
        (json!(256), Some(SkipReason::ConnectionAttractivityWraps)),
        (json!(300), Some(SkipReason::ConnectionAttractivityWraps)),
        (json!(355), Some(SkipReason::ConnectionAttractivityWraps)),
        // 356 is 100 in one byte, so every synapse is wired
        (json!(356), None),
        (json!(1000), None),
        (json!(1100), Some(SkipReason::ConnectionAttractivityWraps)),
        // Not whole and unsigned: read as the default
        (json!(50.0), None),
        (json!(50.5), None),
        (json!(300.0), None),
        (json!(-5), None),
        (json!(-300), None),
    ] {
        assert_eq!(skip_reason_with("synapse_attractivity", value.clone()), expected, "{value}");
    }
}

/// The old core reads the delay as an unsigned whole number in one byte, refuses 0, and reads a
/// missing value, any other number, and one above 255, as 1
#[test]
fn delay_follows_how_the_old_core_reads_it() {
    for (value, expected) in [
        (json!(0), Some(SkipReason::ConnectionDelayZero)),
        (json!(1), None),
        (json!(2), None),
        (json!(255), None),
        (json!(256), None),
        (json!(100000), None),
        (json!(0.0), None),
        (json!(0.5), None),
        (json!(3.0), None),
        (json!(2.5), None),
        (json!(-1), None),
    ] {
        assert_eq!(skip_reason_with("synaptic_delay_bursts", value.clone()), expected, "{value}");
    }
}

/// The delay the built genome holds for the only connection
fn delay_with(value: Option<Value>) -> u8 {
    let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let (a, b) = (custom(1), custom(2));
    let mut first = area("A", [2, 2, 2], 1);
    let mut connection = rule("m");
    match value {
        Some(value) => connection["synaptic_delay_bursts"] = value,
        None => {
            connection.as_object_mut().unwrap().remove("synaptic_delay_bursts");
        }
    }
    connect(&mut first, &b, connection);
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 2, 2], 1))], json!({"m": all})));
    migrated.dump().unwrap().connections[0].delay
}

#[test]
fn a_delay_of_2_to_255_bursts_is_carried_and_any_other_value_is_1() {
    for (value, expected) in [(json!(1), 1), (json!(2), 2), (json!(12), 12), (json!(255), 255)] {
        assert_eq!(delay_with(Some(value.clone())), expected, "{value}");
    }
    for value in [json!(256), json!(100000), json!(3.0), json!(2.5), json!(-1)] {
        assert_eq!(delay_with(Some(value.clone())), 1, "{value}");
    }
    assert_eq!(delay_with(None), 1);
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
    assert_eq!(skip_reason(&migrated), Some(SkipReason::ConnectionDensity));

    // Several neurons per source voxel are fine
    let mut first = area("A", [2, 1, 1], 3);
    connect(&mut first, &b, rule("m"));
    let migrated = run(&genome(vec![(a, first), (b, area("B", [2, 1, 1], 1))], json!({"m": all})));
    assert!(only_connection(&migrated).converted);
    assert_eq!(only_connection(&migrated).pairs, Some(6 * 2));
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
    assert_eq!(migrated.report.areas[0].skip_reason, Some(SkipReason::PowerSize));
    let migrated = run(&genome(vec![(power, area("Power", [1, 1, 1], 1))], json!({})));
    assert!(migrated.report.areas[0].converted);
    assert_eq!(migrated.areas[0].settings.cortical_level_psp, 3.0);
}

/// The core areas that stand for a signal, by the ids the old core gives them
const OLD_SIGNAL_IDS: [&[u8; 8]; 6] = [b"___death", b"___fatig", b"___pain_", b"___pleas", b"___fear_", b"___hope_"];

#[test]
fn the_core_areas_keep_their_ids_and_the_settings_of_the_file() {
    let areas = OLD_SIGNAL_IDS.iter().map(|id| (STANDARD.encode(id), area("Signal", [1, 1, 1], 1))).collect();
    let migrated = run(&genome(areas, json!({})));
    assert_eq!((migrated.report.counts.areas_total, migrated.report.counts.areas_converted), (6, 6));
    for old_id in OLD_SIGNAL_IDS.map(|id| STANDARD.encode(id)) {
        let entry = migrated.report.areas.iter().find(|entry| entry.old_id == old_id).expect("the area");
        assert_eq!((entry.kind.as_str(), entry.name.as_str()), (KIND_CORE, "Signal"));
        // The base 64 text of the id is the same in both cores
        assert_eq!(entry.new_id.as_deref(), Some(old_id.as_str()));
        assert!(!entry.notes.iter().any(|note| note == NOTE_AREA_IN_ROOT || note == NOTE_SIGNAL_MOVED));
        let converted = migrated.areas.iter().find(|area| area.old_id == old_id).expect("the converted area");
        let model = converted.settings.model.as_ref().expect("a core area has the model");
        assert_eq!((converted.settings.cortical_level_psp, model.firing_threshold, model.refractory_period), (3.0, 1.5, 2.0));
        assert_eq!((model.leak_coefficient, model.is_accumulating_charge), (0.5, true));
    }
    // They sit in the root, so no region is added for them
    let roles: Vec<&str> = migrated.report.regions.iter().map(|region| region.role.as_str()).collect();
    assert_eq!(roles, vec!["root"]);
}

#[test]
fn a_core_area_that_is_not_one_neuron_or_not_known_is_skipped() {
    let pain = STANDARD.encode(b"___pain_");
    for raw in [area("Pain", [1, 2, 1], 1), area("Pain", [1, 1, 1], 2)] {
        let migrated = run(&genome(vec![(pain.clone(), raw)], json!({})));
        assert_eq!(migrated.report.areas[0].skip_reason, Some(SkipReason::SignalSize));
    }
    for id in [b"___other", b"_a_pain_"] {
        let migrated = run(&genome(vec![(STANDARD.encode(id), area("Other", [1, 1, 1], 1))], json!({})));
        assert_eq!(migrated.report.areas[0].skip_reason, Some(SkipReason::AreaCore));
    }
}

#[test]
fn a_core_area_is_connected_and_feeds_a_memory_area_without_a_new_twin() {
    let (pain, ordinary, memory) = (STANDARD.encode(b"___pain_"), custom(1), old_id(b'm', 2));
    let mut from = area("Pain", [1, 1, 1], 1);
    connect(&mut from, &ordinary, rule("any"));
    connect(&mut from, &memory, rule(FEEDING_RULE_WITH_TWIN));
    let mut back = area("Ordinary", [1, 1, 1], 1);
    connect(&mut back, &pain, rule("any"));
    let mut remembers = area("Memory", [1, 1, 1], 1);
    remembers["is_mem_type"] = json!(true);
    let everything = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
    let migrated = run(&genome(vec![(pain.clone(), from), (ordinary, back), (memory.clone(), remembers)], json!({"any": everything})));
    assert!(migrated.report.connections.iter().all(|connection| connection.converted), "{:?}", migrated.report.connections);
    assert_eq!((migrated.report.connections.len(), migrated.report.counts.memory_inputs, migrated.report.counts.twins_made), (3, 1, 0));
    let fed = migrated.report.connections.iter().find(|connection| connection.destination == memory).expect("the input");
    assert!(fed.source == pain && fed.notes.iter().any(|note| note == NOTE_TWIN_NOT_OF_SIGNAL), "{:?}", fed.notes);
}

#[test]
fn unknown_units_and_other_core_areas_are_skipped_and_a_memory_id_without_its_switch_is_ordinary() {
    let areas = vec![
        // The id says memory, the area is not switched on as memory: the old core runs it as an ordinary area
        (old_id(b'm', 1), area("not memory", [1, 1, 1], 1)),
        (old_id(b'i', 2), area("sensor", [1, 1, 1], 1)),
        (old_id(b'o', 3), area("motor", [1, 1, 1], 1)),
        (old_id(b'g', 4), area("modulator", [1, 1, 1], 1)),
        (old_id(b'_', 5), area("core", [1, 1, 1], 1)),
        ("not base64".to_string(), area("bad", [1, 1, 1], 1)),
        (custom(6), area("kept", [1, 1, 1], 1)),
    ];
    let migrated = run(&genome(areas, json!({})));
    assert_eq!(migrated.report.counts.areas_total, 7);
    assert_eq!(migrated.report.counts.areas_converted, 2);
    let unflagged = migrated.report.areas.iter().find(|entry| entry.name == "not memory").expect("the area");
    assert!(unflagged.converted && unflagged.kind == KIND_CUSTOM && unflagged.notes.iter().any(|note| note == NOTE_MEMORY_NOT_FLAGGED));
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

#[test]
fn a_core_area_in_an_inner_region_goes_to_the_root() {
    let v7 = "01a275eb-3362-77b9-9a49-f21e368e2c19";
    let death = STANDARD.encode(b"___death");
    let regions = json!({
        "root-region": {"region_id": "root-region", "name": "Root", "cortical_areas": [], "properties": {}},
        v7: {"region_id": v7, "name": "Inner", "cortical_areas": [death], "properties": {"parent_region_id": "root-region"}}
    });
    let migrated = run(&genome_with_regions(vec![(death, area("Death", [1, 1, 1], 1))], json!({}), regions));
    assert!(migrated.report.areas[0].converted);
    assert!(migrated.report.areas[0].notes.iter().any(|note| note == NOTE_SIGNAL_MOVED));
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

//region Memory areas, inputs and twins

fn memory_id(tag: u8) -> String {
    old_id(b'm', tag)
}

fn memory_area(name: &str) -> Value {
    let mut memory = area(name, [1, 1, 1], 1);
    memory["is_mem_type"] = json!(true);
    memory
}

fn memory_areas_of(migrated: &Migrated) -> Vec<&crate::migrator_legacy_v7::areas::MemoryAreaSettings> {
    migrated.areas.iter().filter_map(|area| area.settings.memory.as_ref()).collect()
}

/// `source` feeds `memory` by the rule
fn feed(source: &mut Value, memory: &str, rule_name: &str) {
    connect(source, memory, rule(rule_name));
}

fn skip_of(migrated: &Migrated, source: &str, destination: &str) -> Option<SkipReason> {
    let entry = migrated.report.connections.iter().find(|entry| entry.source == source && entry.destination == destination).expect("the connection");
    entry.skip_reason
}

fn with_classifier(areas: Vec<(String, Value)>, classifiers: Value) -> GenomeV7 {
    let blueprint: serde_json::Map<String, Value> = areas.into_iter().collect();
    serde_json::from_value(json!({
        "genome_id": "test genome", "genome_title": "Test", "genome_schema_version": 7,
        "blueprint": blueprint, "brain_regions": {}, "neuron_morphologies": {}, "classifiers": classifiers,
        "physiology": {"simulation_timestep": 0.05}
    }))
    .expect("the made up genome has the version 7 shape")
}

#[test]
fn a_switched_on_memory_area_converts_with_its_settings() {
    let mut memory = memory_area("M");
    memory["temporal_depth"] = json!(3);
    memory["init_lifespan"] = json!(5);
    memory["lifespan_growth_rate"] = json!(2.7);
    memory["longterm_mem_threshold"] = json!(50);
    memory["memory_neuron_cap"] = json!(10);
    memory["ltm_eviction"] = json!("none");
    memory["firing_threshold"] = json!(2.0);
    memory["firing_threshold_limit"] = json!(4.0);
    memory["refractory_period"] = json!(2);
    memory["consecutive_fire_cnt_max"] = json!(3);
    memory["snooze_length"] = json!(1);
    memory["capture_max_bursts"] = json!(8);
    memory["neuron_excitability"] = json!(0.5);
    let migrated = run(&genome(vec![(memory_id(1), memory)], json!({})));
    let settings = memory_areas_of(&migrated)[0];
    assert_eq!((settings.temporal_depth, settings.initial_lifespan, settings.lifespan_growth, settings.longterm_threshold), (3, 5, 2, 50));
    assert_eq!((settings.slots, settings.most_neurons, settings.makes_room), (10, Some(10), false));
    assert_eq!((settings.pattern_firing_potential, settings.recall_threshold, settings.recall_threshold_limit), (1.5, 2.0, 4.0));
    assert_eq!((settings.refractory_period, settings.consecutive_fire_limit, settings.snooze_period), (2, 3, 1));
    let entry = &migrated.report.areas[0];
    assert!(entry.converted && entry.kind == KIND_MEMORY);
    assert!(entry.notes.iter().any(|note| note == NOTE_MEMORY_CAPTURE) && entry.notes.iter().any(|note| note == NOTE_MEMORY_EXCITABILITY));
    assert_eq!(migrated.report.counts.memory_areas, 1);
}

#[test]
fn a_lifespan_setting_above_what_is_counted_is_cut_and_noted() {
    let mut area = memory_area("M");
    area["init_lifespan"] = json!(u64::MAX);
    area["lifespan_growth_rate"] = json!(1.0e30);
    area["longterm_mem_threshold"] = json!(100_000_000u64);
    let migrated = run(&genome(vec![(memory_id(1), area)], json!({})));
    let settings = memory_areas_of(&migrated)[0];
    assert_eq!((settings.initial_lifespan, settings.lifespan_growth, settings.longterm_threshold), (1 << 24, 1 << 24, 1 << 24));
    assert!(migrated.report.areas[0].converted);
    assert!(migrated.report.areas[0].notes.iter().any(|note| note == NOTE_MEMORY_LIFESPAN_CUT));
}

#[test]
fn a_memory_area_sends_what_the_file_says() {
    let memory = memory_id(1);
    let mut area = memory_area("M");
    area["postsynaptic_current"] = json!(500.0);
    area["psp_uniform_distribution"] = json!(true);
    let migrated = run(&genome(vec![(memory, area)], json!({})));
    let settings = &migrated.areas.iter().find(|area| area.settings.memory.is_some()).expect("the memory area").settings;
    assert_eq!((settings.cortical_level_psp, settings.is_psp_uniform, settings.is_psp_using_neuron_potential), (500.0, true, false));
    // Also in the genome itself, not only in what the converter says of it
    let text = built_area_text(&migrated);
    assert_has(&text, &potential("cortical_level_psp", 500.0));
    assert_has(&text, "is_psp_uniform: true");
}

#[test]
fn missing_and_zero_memory_settings_start_differently_and_an_uncapped_area_has_the_constant() {
    let missing = run(&genome(vec![(memory_id(1), memory_area("M"))], json!({})));
    let settings = memory_areas_of(&missing)[0];
    assert_eq!((settings.temporal_depth, settings.initial_lifespan, settings.lifespan_growth, settings.longterm_threshold), (1, 9, 1, 100));
    assert_eq!((settings.slots as usize, settings.most_neurons, settings.makes_room), (crate::feagi_genome::basis::cortical_area::processing::memory::MEMORIES_OF_AN_UNCAPPED_AREA, None, true));
    // The helper area has a firing threshold of 1.5, which the recall takes
    assert_eq!((settings.recall_threshold, settings.pattern_firing_potential), (1.5, 1.5));
    for growth in [json!(0), json!(-2.5)] {
        let mut zero = memory_area("M");
        zero["temporal_depth"] = json!(0);
        zero["init_lifespan"] = json!(0);
        zero["lifespan_growth_rate"] = growth;
        zero["longterm_mem_threshold"] = json!(0);
        let migrated = run(&genome(vec![(memory_id(1), zero)], json!({})));
        let settings = memory_areas_of(&migrated)[0];
        assert_eq!((settings.temporal_depth, settings.initial_lifespan, settings.lifespan_growth, settings.longterm_threshold), (1, 20, 3, 100));
    }
    // A number written with a decimal point is not a whole number to the old core: it counts as missing
    let mut decimal = memory_area("M");
    decimal["init_lifespan"] = json!(7.0);
    let migrated = run(&genome(vec![(memory_id(1), decimal)], json!({})));
    assert_eq!(memory_areas_of(&migrated)[0].initial_lifespan, 9);
}

#[test]
fn a_memory_area_with_a_setting_no_genome_uses_is_skipped_with_its_own_reason() {
    let cases: [(&str, Value, SkipReason); 5] = [
        ("mp_change_mode", json!("differential"), SkipReason::AreaMemoryChangeMode),
        ("mp_learning_enabled", json!(true), SkipReason::AreaMemoryMpLearning),
        ("replay_trigger", json!("on_long_term"), SkipReason::AreaMemoryReplayTrigger),
        ("mp_driven_psp", json!(true), SkipReason::AreaMemoryDrivenPsp),
        ("min_window_activity", json!(2), SkipReason::AreaMemoryWindowActivity),
    ];
    for (key, value, reason) in cases {
        let mut memory = memory_area("M");
        memory[key] = value;
        let migrated = run(&genome(vec![(memory_id(1), memory)], json!({})));
        assert_eq!(migrated.report.areas[0].skip_reason, Some(reason), "{key}");
    }
    // The values the old core runs as the default are no reason
    let mut fine = memory_area("M");
    fine["mp_change_mode"] = json!("none");
    fine["mp_learning_enabled"] = json!(false);
    fine["replay_trigger"] = json!("any_fire");
    fine["min_window_activity"] = json!(1);
    assert!(run(&genome(vec![(memory_id(1), fine)], json!({}))).report.areas[0].converted);
}

#[test]
fn a_c_id_that_is_switched_on_is_memory_too() {
    let migrated = run(&genome(vec![(custom(1), memory_area("M"))], json!({})));
    assert_eq!(migrated.report.areas[0].kind, KIND_MEMORY);
    assert!(migrated.report.areas[0].converted);
}

#[test]
fn a_feeding_rule_makes_one_input_also_in_the_list_form_and_a_second_rule_is_noted() {
    let (source_id, second_id, third_id, memory) = (custom(1), custom(2), custom(3), memory_id(9));
    let mut first = area("S1", [2, 1, 1], 1);
    feed(&mut first, &memory, "classifier_sample");
    feed(&mut first, &memory, "classifier_class");
    let mut second = area("S2", [1, 1, 1], 1);
    // The list form, whose first entry the old core reads
    connect(&mut second, &memory, json!(["classifier_sample", "other", 1]));
    let mut third = area("S3", [1, 1, 1], 1);
    connect(&mut third, &memory, json!(["projector", 1]));
    let migrated = run(&genome(
        vec![(source_id.clone(), first), (second_id.clone(), second), (third_id.clone(), third), (memory.clone(), memory_area("M"))],
        with_all_core_rules(json!({})),
    ));
    assert_eq!(migrated.memory_inputs.len(), 2);
    assert_eq!(migrated.report.counts.memory_inputs, 2);
    let first_entries: Vec<&ConnectionEntry> = migrated.report.connections.iter().filter(|entry| entry.source == source_id).collect();
    assert!(first_entries.iter().all(|entry| entry.converted));
    assert!(first_entries[1].notes.iter().any(|note| note == NOTE_SECOND_FEEDING_RULE));
    let list = migrated.report.connections.iter().find(|entry| entry.source == second_id).expect("the list form");
    assert!(list.converted && list.notes.iter().any(|note| note == NOTE_FEEDING_LIST_FORM));
    // Another rule in the list form stays skipped
    assert_eq!(skip_of(&migrated, &third_id, &memory), Some(SkipReason::ConnectionMemoryOther));
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("lite") };
    assert_eq!(built.get_memory_inputs().len(), 2);
    assert!(built.get_mappings_voxel_to_voxel().is_empty());
}

#[test]
fn a_feeding_rule_with_values_the_old_core_ignores_is_noted() {
    let (source_id, memory) = (custom(1), memory_id(9));
    let mut source = area("S", [1, 1, 1], 1);
    connect(&mut source, &memory, json!({"morphology_id": "episodic_memory", "synaptic_delay_bursts": 2, "postSynapticCurrent_multiplier": 3.0}));
    let migrated = run(&genome(vec![(source_id, source), (memory, memory_area("M"))], json!({})));
    assert!(migrated.report.connections[0].converted);
    assert!(migrated.report.connections[0].notes.iter().any(|note| note == NOTE_FEEDING_IGNORED));
}

#[test]
fn a_twin_in_the_file_is_the_twin_of_its_input() {
    let (source_id, twin_id, memory) = (custom(1), custom(2), memory_id(9));
    let mut source = area("S", [2, 2, 1], 1);
    feed(&mut source, &memory, "episodic_memory");
    let mut memory_area_value = memory_area("M");
    connect(&mut memory_area_value, &twin_id, rule("memory_replay"));
    let mut twin = area("S twin", [2, 2, 1], 1);
    twin["memory_twin_of"] = json!(source_id.clone());
    let migrated = run(&genome(
        vec![(source_id.clone(), source), (twin_id.clone(), twin), (memory.clone(), memory_area_value)],
        with_all_core_rules(json!({})),
    ));
    assert_eq!(migrated.memory_inputs.len(), 1);
    assert_eq!(migrated.memory_inputs[0].twin.as_deref(), Some(twin_id.as_str()));
    assert!(!migrated.memory_inputs[0].twin_made);
    let link = migrated.report.connections.iter().find(|entry| entry.source == memory).expect("the link");
    assert!(link.converted, "{link:?}");
    assert_eq!((migrated.report.counts.twins_in_file, migrated.report.counts.twins_made), (1, 0));
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("lite") };
    assert_eq!(built.get_memory_inputs().values().filter(|input| input.twin.is_some()).count(), 1);
    // A replay rule to an area that is not a twin of any input does nothing
    let mut other = memory_area("M");
    let stray = custom(3);
    connect(&mut other, &stray, rule("memory_replay"));
    let mut feeder = area("S", [1, 1, 1], 1);
    feed(&mut feeder, &memory, "classifier_class");
    let migrated = run(&genome(vec![(source_id, feeder), (stray.clone(), area("Stray", [1, 1, 1], 1)), (memory.clone(), other)], json!({})));
    assert_eq!(skip_of(&migrated, &memory, &stray), Some(SkipReason::ConnectionNotATwin));
}

#[test]
fn an_episodic_input_without_a_twin_gets_one_made_and_other_inputs_do_not() {
    let (source_id, class_source, memory, class_memory) = (custom(1), custom(2), memory_id(9), memory_id(8));
    let mut source = area("Some source", [3, 1, 1], 1);
    feed(&mut source, &memory, "episodic_memory");
    let mut class = area("Class", [1, 1, 1], 1);
    feed(&mut class, &memory, "classifier_class");
    let areas = vec![
        (source_id.clone(), source),
        (class_source.clone(), class),
        (memory.clone(), memory_area("M")),
        (class_memory.clone(), memory_area("N")),
    ];
    let migrated = run(&genome(areas, json!({})));
    assert_eq!(migrated.report.counts.twins_made, 1);
    let made = migrated.memory_inputs.iter().filter(|input| input.twin_made).collect::<Vec<_>>();
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].source.as_str(), made[0].memory.as_str()), (source_id.as_str(), memory.as_str()));
    let twin_old = made[0].twin.clone().expect("the twin");
    assert_eq!(twin_old, crate::migrator_legacy_v7::ids::made_twin_old_id(&memory, &source_id));
    let twin = migrated.areas.iter().find(|area| area.old_id == twin_old).expect("the twin is a converted area");
    assert_eq!((twin.dimensions, twin.name.as_str(), twin.kind), ([3, 1, 1], "Some_source_twin", KIND_MEMORY_TWIN));
    assert_eq!(migrated.report.ids.areas[&twin_old], twin.new_id);
    // The classifier input has no twin
    assert_eq!(migrated.memory_inputs.len(), 2);
    assert!(migrated.memory_inputs.iter().any(|input| input.source == class_source && input.twin.is_none()));
    // A memory area as source has none either
    let mut feeder = memory_area("Feeds");
    feed(&mut feeder, &memory, "episodic_memory");
    let migrated = run(&genome(vec![(memory_id(7), feeder), (memory.clone(), memory_area("M"))], json!({})));
    assert_eq!((migrated.memory_inputs.len(), migrated.report.counts.twins_made), (1, 0));
}

#[test]
fn making_a_twin_moves_no_other_area_id_and_its_id_is_new() {
    let (source_id, memory) = (custom(1), memory_id(9));
    let make = |feeds: bool| {
        let mut source = area("S", [1, 1, 1], 1);
        if feeds {
            feed(&mut source, &memory, "episodic_memory");
        }
        run(&genome(vec![(source_id.clone(), source), (memory.clone(), memory_area("M")), (custom(4), area("Z", [1, 1, 1], 1))], json!({})))
    };
    let (with, without) = (make(true), make(false));
    for (old, new) in &without.report.ids.areas {
        assert_eq!(with.report.ids.areas[old], *new, "the id of {old}");
    }
    let twin_old = crate::migrator_legacy_v7::ids::made_twin_old_id(&memory, &source_id);
    assert!(!without.report.ids.areas.values().any(|new| *new == with.report.ids.areas[&twin_old]));
}

#[test]
fn a_classifier_memory_has_the_twin_its_classifier_names_and_no_other() {
    let (class_input, named_twin, loose_twin, sample_input, sample_memory, class_memory) = (custom(1), custom(2), custom(3), custom(4), memory_id(8), memory_id(9));
    let build = |named: bool| {
        let mut class = area("Class", [1, 1, 1], 1);
        feed(&mut class, &class_memory, "classifier_class");
        let mut sample = area("Sample", [1, 1, 1], 1);
        feed(&mut sample, &sample_memory, "episodic_memory");
        let mut memory = memory_area("Class memory");
        connect(&mut memory, &named_twin, rule("episodic_memory"));
        connect(&mut memory, &loose_twin, rule("episodic_memory"));
        let mut twin = area("Twin", [1, 1, 1], 1);
        twin["memory_twin_of"] = json!(class_input.clone());
        let mut loose = area("Loose", [1, 1, 1], 1);
        loose["memory_twin_of"] = json!(class_input.clone());
        let bindings = if named { json!([{"class_area_id": class_input.clone(), "class_output_area_id": named_twin.clone()}]) } else { json!([]) };
        let classifiers = json!({"c1": {"sample_memory_id": sample_memory.clone(), "class_memory_id": class_memory.clone(), "class_bindings": bindings}});
        run(&with_classifier(
            vec![
                (class_input.clone(), class),
                (sample_input.clone(), sample),
                (named_twin.clone(), twin),
                (loose_twin.clone(), loose),
                (sample_memory.clone(), memory_area("Sample memory")),
                (class_memory.clone(), memory),
            ],
            classifiers,
        ))
    };
    let named = build(true);
    let input = named.memory_inputs.iter().find(|input| input.memory == class_memory).expect("the class input");
    assert_eq!(input.twin.as_deref(), Some(named_twin.as_str()));
    assert_eq!(skip_of(&named, &class_memory, &loose_twin), Some(SkipReason::ConnectionReplayClassifier));
    // Not named: the area is kept, nothing plays into it, and no twin is made for the sample memory either
    let unnamed = build(false);
    assert!(unnamed.memory_inputs.iter().all(|input| input.twin.is_none()));
    assert_eq!(unnamed.report.counts.twins_made, 0);
    assert_eq!(skip_of(&unnamed, &class_memory, &named_twin), Some(SkipReason::ConnectionReplayClassifier));
}

#[test]
fn feeding_rules_into_an_ordinary_area_and_other_memory_connections_are_skipped_with_their_reasons() {
    let (source_id, ordinary, memory, other_memory) = (custom(1), custom(2), memory_id(9), memory_id(8));
    let mut source = area("S", [1, 1, 1], 1);
    for rule_name in FEEDING_RULES {
        feed(&mut source, &ordinary, rule_name);
    }
    feed(&mut source, &memory, "associative_memory");
    feed(&mut source, &memory, "projector");
    let mut from_memory = memory_area("M");
    feed(&mut from_memory, &ordinary, "associative_memory");
    feed(&mut from_memory, &ordinary, "projector");
    feed(&mut from_memory, &other_memory, "associative_memory");
    let migrated = run(&genome(
        vec![(source_id.clone(), source), (ordinary.clone(), area("O", [1, 1, 1], 1)), (memory.clone(), from_memory), (other_memory.clone(), memory_area("N"))],
        with_all_core_rules(json!({})),
    ));
    let reasons = |source: &str, destination: &str| -> Vec<Option<SkipReason>> {
        migrated.report.connections.iter().filter(|entry| entry.source == source && entry.destination == destination).map(|entry| entry.skip_reason).collect()
    };
    assert_eq!(reasons(&source_id, &ordinary)[..3], [Some(SkipReason::ConnectionFeedingWithoutEffect); 3]);
    // The learned connections here name no window, and the one from an ordinary area has no memory area to leave
    assert_eq!(reasons(&source_id, &memory), vec![Some(SkipReason::ConnectionLearnedSourceNotMemory), Some(SkipReason::ConnectionMemoryOther)]);
    assert_eq!(reasons(&memory, &ordinary), vec![Some(SkipReason::ConnectionLearnedNoWindow), Some(SkipReason::ConnectionMemoryOther)]);
    assert_eq!(reasons(&memory, &other_memory), vec![Some(SkipReason::ConnectionLearnedNoWindow)]);
    // None of them made an input
    assert!(migrated.memory_inputs.is_empty());
}

/// Only what the old core's code shows says that it had no effect: two converted areas that aren't memory, learning off
#[test]
fn a_feeding_rule_had_no_effect_only_where_it_is_proven() {
    let (first, second, memory) = (custom(1), custom(2), memory_id(9));
    let defined = |rules: Value, source_id: &str, mut source: Value, destination: Value, connection: Value, to: &str| {
        source["cortical_mapping_dst"] = json!({ to: [connection] });
        let migrated = run(&genome(vec![(source_id.to_string(), source), (to.to_string(), destination)], rules));
        let reason = skip_of(&migrated, source_id, to).unwrap();
        assert_eq!(migrated.report.skipped_by_reason.get(&reason), Some(&1));
        reason
    };
    let reason = |source_id: &str, source: Value, destination: Value, connection: Value, to: &str| {
        defined(with_all_core_rules(json!({})), source_id, source, destination, connection, to)
    };
    let ordinary = || area("A", [1, 1, 1], 1);
    let rule = |learns: bool| json!({"morphology_id": "episodic_memory", "plasticity_flag": learns});
    let core_area = STANDARD.encode(b"___pain_");
    let switched_on = || {
        let mut area = ordinary();
        area["is_mem_type"] = json!(true);
        area
    };
    // The id of the second source says memory, but it isn't switched on as memory, also not for its twin
    let mut twin = ordinary();
    twin["memory_twin_of"] = json!(first);
    let as_vectors = json!({"episodic_memory": {"type": "vectors", "parameters": {"vectors": [[0, 0, 0]]}}});
    for without_effect in [
        reason(&first, ordinary(), ordinary(), rule(false), &second),
        reason(&memory, ordinary(), twin, rule(false), &second),
        // Other core rules are missing here, so the old core puts its own in the place of all of them
        defined(as_vectors.clone(), &first, ordinary(), ordinary(), rule(false), &second),
    ] {
        assert_eq!(without_effect, SkipReason::ConnectionFeedingWithoutEffect);
        assert!(without_effect.did_nothing_before());
    }

    let mut too_flat = ordinary();
    too_flat["block_boundaries"] = json!([1, 0, 1]);
    for (reason, expected) in [
        (reason(&first, ordinary(), ordinary(), rule(true), &second), SkipReason::ConnectionFeedingOrdinary),
        (reason(&first, ordinary(), ordinary(), json!(["episodic_memory", 1, 1]), &second), SkipReason::ConnectionFeedingOrdinary),
        // An error in the old core, which then leaves out the rules after it too
        (
            reason(&first, ordinary(), ordinary(), json!({"morphology_id": "episodic_memory", "synaptic_delay_bursts": 0}), &second),
            SkipReason::ConnectionFeedingOrdinary,
        ),
        // Memory by its switch, although it is a core area. Then as the source of the rule
        (reason(&first, ordinary(), switched_on(), rule(false), &core_area), SkipReason::ConnectionFeedingOrdinary),
        (reason(&core_area, switched_on(), ordinary(), rule(false), &second), SkipReason::ConnectionFeedingOrdinary),
        // The genome's own definition counts, as it has all core rules, and it makes synapses
        (
            defined(with_all_core_rules(as_vectors), &first, ordinary(), ordinary(), rule(false), &second),
            SkipReason::ConnectionFeedingOrdinary,
        ),
        // The old core makes a twin for an id that says memory, switched on or not
        (reason(&first, ordinary(), ordinary(), rule(false), &memory), SkipReason::ConnectionFeedingOrdinary),
        (reason(&memory, memory_area("M"), ordinary(), json!({"morphology_id": "classifier_sample"}), &second), SkipReason::ConnectionFeedingFromMemory),
        (reason(&first, too_flat.clone(), ordinary(), rule(false), &second), SkipReason::ConnectionSource),
        (reason(&first, ordinary(), too_flat, rule(false), &second), SkipReason::ConnectionDestination),
    ] {
        assert_eq!(reason, expected);
        assert!(!reason.did_nothing_before(), "{reason:?}");
    }
}

#[test]
fn a_classifier_is_named_as_left_out() {
    let mut genome = genome(vec![(custom(1), area("A", [1, 1, 1], 1))], with_all_core_rules(json!({})));
    genome.classifiers = Some(serde_json::from_value(json!({"id": {"name": "Digits"}})).unwrap());
    let report = run(&genome).report;
    assert_eq!(report.classifiers.len(), 1);
    assert_eq!((report.classifiers[0].old_id.as_str(), report.classifiers[0].name.as_deref()), ("id", Some("Digits")));
    assert_eq!(report.skipped_by_reason.get(&SkipReason::Classifier), Some(&1));
}

#[test]
fn a_skipped_memory_area_takes_its_connections_with_it() {
    let (source_id, memory) = (custom(1), memory_id(9));
    let mut source = area("S", [1, 1, 1], 1);
    feed(&mut source, &memory, "episodic_memory");
    let mut off = memory_area("M");
    off["mp_learning_enabled"] = json!(true);
    let migrated = run(&genome(vec![(source_id.clone(), source), (memory.clone(), off)], json!({})));
    assert_eq!(skip_of(&migrated, &source_id, &memory), Some(SkipReason::ConnectionDestination));
    assert!(migrated.memory_inputs.is_empty());
}

#[test]
fn memory_areas_inputs_and_twins_give_the_same_report_digest_and_file_twice() {
    let (source_id, memory) = (custom(1), memory_id(9));
    let make = || {
        let mut source = area("S", [2, 1, 1], 1);
        feed(&mut source, &memory, "episodic_memory");
        run(&genome(vec![(source_id.clone(), source), (memory.clone(), memory_area("M"))], json!({})))
    };
    let (first, second) = (make(), make());
    assert_eq!(first.report.digest, second.report.digest);
    assert_eq!(first.report.to_json().unwrap(), second.report.to_json().unwrap());
    let (first_bytes, second_bytes) = (first.genome.to_file_bytes().unwrap(), second.genome.to_file_bytes().unwrap());
    assert!(first_bytes == second_bytes);
    // Saved, read back and saved again
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first_bytes).expect("the file loads");
    assert!(loaded.to_file_bytes().unwrap() == first_bytes);
    let GenomeStorageLiteOrFull::Lite(read_back) = &loaded else { panic!("lite") };
    assert_eq!(read_back.get_memory_inputs().len(), 1);
    assert!(read_back.get_memory_inputs().values().all(|input| input.twin.is_some()));
    // A memory input is part of the digest
    let mut without = area("S", [2, 1, 1], 1);
    without["cortical_mapping_dst"] = json!({});
    let alone = run(&genome(vec![(source_id.clone(), without), (memory.clone(), memory_area("M"))], json!({})));
    assert_ne!(alone.report.digest, first.report.digest);
}

//endregion

//region Leak

/// The one area of a genome with these settings added: what the built genome holds, and the report's notes
fn leak_of(settings: &[(&str, Value)]) -> (Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>, Vec<String>) {
    let mut one = area("A", [1, 1, 1], 1);
    for (key, value) in settings {
        one[*key] = value.clone();
    }
    let migrated = run(&genome(vec![(custom(1), one)], json!({})));
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("lite") };
    let leak = built.get_cortical_areas().values().next().expect("the area converts").get_leak();
    assert_eq!(migrated.areas[0].settings.leak, leak);
    (leak, migrated.report.areas[0].notes.iter().filter(|note| note.contains("leak")).cloned().collect())
}

fn homeostat_of(block: Value) -> (Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>, Vec<String>) {
    let (leak, notes) = leak_of(&[("rate_modulated_leak", block)]);
    (leak.and_then(|leak| leak.homeostat), notes)
}

/// A block on a leak current, with every setting given and different from its default
fn current_block() -> Value {
    json!({
        "enabled": true,
        "update_rule": "counter",
        "leak_target": "current",
        "target_mode": "per_neuron",
        "silent_neurons": "unregulated",
        "target_firing_per_burst": 0.25,
        "rate_ema_tau_bursts": 40.0,
        "gain": 0.5,
        "leak_current_min": 1.5,
        "leak_current_max": 2.5,
        "update_every_n_bursts": 3,
        "arm_bursts": 70,
        "arm_tau_bursts": 9.0,
        "min_target_firing_per_burst": 0.125,
        "leak_levels": 4,
        "counter_timeout_bursts": 6
    })
}

#[test]
fn a_constant_leak_is_carried_and_one_of_0_or_none_is_nothing() {
    assert_eq!(leak_of(&[]), (None, Vec::new()));
    assert_eq!(leak_of(&[("neuron_constant_leak", json!(0.0))]), (None, Vec::new()));
    let (leak, notes) = leak_of(&[("neuron_constant_leak", json!(0.5))]);
    assert_eq!(leak, Some(LeakRegulationSettings { constant_leak: 0.5, homeostat: None }));
    assert!(notes.is_empty());
}

#[test]
fn a_negative_or_too_large_constant_leak_skips_the_area() {
    for value in [json!(-0.5), json!(1e39)] {
        let mut one = area("A", [1, 1, 1], 1);
        one["neuron_constant_leak"] = value.clone();
        let migrated = run(&genome(vec![(custom(1), one)], json!({})));
        assert_eq!(migrated.report.areas[0].skip_reason, Some(SkipReason::AreaSetting), "{value}");
    }
}

#[test]
fn a_block_that_is_switched_off_is_noted_and_not_carried() {
    for block in [json!({}), json!({"enabled": false, "gain": 0.5}), json!({"gain": "much"})] {
        assert_eq!(homeostat_of(block.clone()), (None, vec![NOTE_LEAK_SWITCHED_OFF.to_string()]), "{block}");
    }
}

#[test]
fn every_setting_of_a_block_that_is_on_is_carried() {
    let (homeostat, notes) = homeostat_of(current_block());
    assert_eq!(
        homeostat,
        Some(LeakHomeostatSettings {
            rule: LeakRule::Counter,
            target: LeakTarget::Current,
            set_point: LeakSetPoint::PerNeuron,
            silent_neurons: SilentNeurons::Unregulated,
            target_firing_per_burst: 0.25,
            rate_ema_tau_bursts: 40.0,
            gain: 0.5,
            min: 1.5,
            max: 2.5,
            update_every_n_bursts: 3.0,
            arm_bursts: 70.0,
            arm_tau_bursts: Some(9.0),
            min_target_firing_per_burst: 0.125,
            leak_levels: 4.0,
            counter_timeout_bursts: 6.0,
        })
    );
    assert!(notes.is_empty());
}

#[test]
fn a_block_that_only_switches_on_has_the_defaults_of_the_old_core() {
    let (homeostat, notes) = homeostat_of(json!({"enabled": true}));
    assert_eq!(
        homeostat,
        Some(LeakHomeostatSettings {
            rule: LeakRule::Proportional,
            target: LeakTarget::Coefficient,
            set_point: LeakSetPoint::Area,
            silent_neurons: SilentNeurons::OneSided,
            target_firing_per_burst: 0.1,
            rate_ema_tau_bursts: 50.0,
            gain: 0.2,
            min: 0.02,
            max: 0.5,
            update_every_n_bursts: 1.0,
            arm_bursts: 500.0,
            arm_tau_bursts: None,
            min_target_firing_per_burst: 0.001,
            leak_levels: 2.0,
            counter_timeout_bursts: 1.0,
        })
    );
    assert_eq!(notes, vec![NOTE_LEAK_BETWEEN_INPUTS.to_string()]);
}

#[test]
fn the_note_on_fires_between_inputs_is_for_the_proportional_rule_on_the_share_with_one_rate_only() {
    for (key, value) in [("update_rule", "counter"), ("leak_target", "current"), ("target_mode", "per_neuron")] {
        let mut block = json!({"enabled": true, "leak_levels": 3, "counter_timeout_bursts": 2, "leak_current_min": 0.0, "leak_current_max": 1.0});
        block[key] = json!(value);
        // The pair of the target that is not used is given too, which has its own note
        let (homeostat, notes) = homeostat_of(block);
        assert!(homeostat.is_some(), "{key}");
        assert!(!notes.iter().any(|note| note == NOTE_LEAK_BETWEEN_INPUTS), "{key}");
    }
}

#[test]
fn settings_without_effect_are_noted_as_not_carried() {
    for (key, value) in [("arm_epoch", json!(0)), ("leak_min", json!(0.02)), ("leak_max", json!(0.5))] {
        let mut block = current_block();
        block[key] = value;
        let (homeostat, notes) = homeostat_of(block);
        assert_eq!(homeostat.map(|homeostat| (homeostat.min, homeostat.max)), Some((1.5, 2.5)), "{key}");
        assert_eq!(notes, vec![NOTE_LEAK_NOT_CARRIED.to_string()], "{key}");
    }
    for key in ["leak_current_min", "leak_current_max"] {
        let mut block = json!({"enabled": true, "target_mode": "per_neuron", "leak_min": 0.25, "leak_max": 0.75});
        block[key] = json!(1.0);
        let (homeostat, notes) = homeostat_of(block);
        assert_eq!(homeostat.map(|homeostat| (homeostat.min, homeostat.max)), Some((0.25, 0.75)), "{key}");
        assert_eq!(notes, vec![NOTE_LEAK_NOT_CARRIED.to_string()], "{key}");
    }
}

#[test]
fn every_block_the_old_core_refuses_leaks_without_it() {
    // Each is `current_block` or the block that only switches on, with one thing wrong
    let on = json!({"enabled": true});
    let counter = json!({"enabled": true, "update_rule": "counter", "leak_levels": 3, "counter_timeout_bursts": 2});
    let current = current_block();
    let mut refused = vec![json!("on"), json!([true]), json!({"enabled": 1}), json!({"enabled": null})];
    let mut with = |base: &Value, key: &str, value: Value| {
        let mut block = base.clone();
        block[key] = value;
        refused.push(block);
    };
    for key in ["silent_neurons", "target_mode", "update_rule", "leak_target"] {
        with(&on, key, json!("other"));
        with(&on, key, json!(null));
    }
    with(&on, "gain", json!("much"));
    with(&on, "arm_epoch", json!(-1));
    with(&on, "arm_bursts", json!(2.5));
    with(&on, "leak_levels", json!(1));
    with(&on, "counter_timeout_bursts", json!(0));
    with(&on, "rate_ema_tau_bursts", json!(0.0));
    with(&on, "rate_ema_tau_bursts", json!(1e39));
    with(&on, "gain", json!(-0.1));
    with(&on, "gain", json!(1e39));
    with(&on, "target_firing_per_burst", json!(1.5));
    with(&on, "leak_min", json!(-0.1));
    with(&on, "leak_max", json!(1.5));
    with(&on, "leak_min", json!(0.75));
    with(&on, "arm_bursts", json!(0));
    with(&on, "arm_tau_bursts", json!(0.0));
    with(&on, "min_target_firing_per_burst", json!(2.0));
    with(&counter, "leak_levels", json!(null));
    with(&counter, "counter_timeout_bursts", json!(null));
    with(&current, "leak_current_min", json!(null));
    with(&current, "leak_current_max", json!(null));
    with(&current, "leak_current_min", json!(-1.0));
    with(&current, "leak_current_max", json!(1e39));
    with(&current, "leak_current_min", json!(3.0));
    // The blocks they are made from are taken
    for block in [on, counter, current] {
        assert!(homeostat_of(block.clone()).0.is_some(), "{block}");
    }
    for block in refused {
        let (leak, notes) = leak_of(&[("rate_modulated_leak", block.clone()), ("neuron_constant_leak", json!(0.5))]);
        assert_eq!(leak, Some(LeakRegulationSettings { constant_leak: 0.5, homeostat: None }), "{block}");
        assert_eq!(notes, vec![NOTE_LEAK_REFUSED.to_string()], "{block}");
    }
}

#[test]
fn the_leak_of_power_and_of_a_memory_area_is_noted_and_not_carried() {
    let mut power = area("Power", [1, 1, 1], 1);
    power["neuron_constant_leak"] = json!(0.5);
    let mut memory = memory_area("M");
    memory["rate_modulated_leak"] = json!({"enabled": true});
    let migrated = run(&genome(vec![(power_id(), power), (memory_id(9), memory)], json!({})));
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("lite") };
    assert!(built.get_cortical_areas().values().all(|area| area.get_leak().is_none()));
    assert_eq!(migrated.report.areas.len(), 2);
    for entry in &migrated.report.areas {
        assert!(entry.converted && entry.notes.iter().any(|note| note == NOTE_LEAK_NOT_OF_THIS_KIND), "{}", entry.name);
    }
}

#[test]
fn a_twin_the_converter_makes_has_the_leak_of_its_source() {
    let (source_id, memory) = (custom(1), memory_id(9));
    let mut source = area("S", [2, 1, 1], 1);
    source["neuron_constant_leak"] = json!(0.5);
    feed(&mut source, &memory, "episodic_memory");
    let migrated = run(&genome(vec![(source_id, source), (memory, memory_area("M"))], json!({})));
    assert!(migrated.memory_inputs[0].twin_made);
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("lite") };
    let leaks: Vec<_> = built.get_cortical_areas().values().filter_map(|area| area.get_leak()).collect();
    let expected = LeakRegulationSettings { constant_leak: 0.5, homeostat: None };
    assert_eq!(leaks, [expected, expected]);
}

#[test]
fn the_digest_tells_leaks_and_delays_apart() {
    let digest = |leak: f64, delay: u64| {
        let (a, b) = (custom(1), custom(2));
        let mut first = area("A", [1, 1, 1], 1);
        first["neuron_constant_leak"] = json!(leak);
        let mut connection = rule("m");
        connection["synaptic_delay_bursts"] = json!(delay);
        connect(&mut first, &b, connection);
        let all = patterns(json!([[["*", "*", "*"], ["*", "*", "*"]]]));
        run(&genome(vec![(a, first), (b, area("B", [1, 1, 1], 1))], json!({"m": all}))).report.digest
    };
    assert_eq!(digest(0.5, 2), digest(0.5, 2));
    assert_ne!(digest(0.5, 2), digest(0.25, 2));
    assert_ne!(digest(0.5, 2), digest(0.5, 3));
}

//endregion

#[test]
fn the_visibility_and_sub_group_of_an_area_are_carried() {
    let mut hidden = area("Hidden", [1, 1, 1], 1);
    hidden["visualization"] = json!(false);
    hidden["sub_group_id"] = json!("eyes");
    let mut plain = area("Plain", [1, 1, 1], 1);
    plain["sub_group_id"] = json!("");
    let migrated = run(&genome(vec![(custom(1), hidden), (custom(2), plain)], json!({})));
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else { panic!("a lite genome") };
    let mut read: Vec<(bool, Option<&str>)> = built.get_cortical_areas().values().map(|area| (area.is_visible(), area.get_sub_group())).collect();
    read.sort_unstable();
    assert_eq!(read, [(false, Some("eyes")), (true, None)]);
}
