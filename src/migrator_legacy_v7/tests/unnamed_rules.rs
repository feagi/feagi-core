//! A connection that names no rule is left out and reported. The rest of the genome loads
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crate::migrator_legacy_v7::chain::upgrade_to_v7;
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

fn custom(tag: u8) -> String {
    STANDARD.encode([b'c', tag, 1, 2, 3, 4, 5, 6])
}

fn named() -> Value {
    json!({"morphology_id": "projector", "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false})
}

fn convert(schema: u32, blueprint: Value) -> Migrated {
    let document = json!({
        "genome_id": "test genome",
        "genome_title": "Test",
        "genome_schema_version": schema,
        "version": if schema == 2 { "2.0" } else { "3.0" },
        "blueprint": blueprint,
        "neuron_morphologies": {},
        "physiology": {"simulation_timestep": 0.05}
    });
    let upgraded = upgrade_to_v7(&serde_json::to_vec(&document).expect("the made up genome is JSON")).expect("the chain takes it");
    migrate_to_feagi_v8_lite_or_full(&upgraded.genome, &upgraded.header, upgraded.chain).expect("the step converts")
}

/// Two connections from A to B, the first of them without a rule name
fn check(migrated: &Migrated, what: &str) {
    let counts = &migrated.report.counts;
    assert_eq!((counts.areas_converted, counts.areas_total), (2, 2), "{what}");
    assert_eq!((counts.connections_converted, counts.connections_total), (1, 2), "{what}");
    let left_out: Vec<_> = migrated.report.connections.iter().filter_map(|connection| connection.skip_reason).collect();
    assert_eq!(left_out, [SkipReason::ConnectionNoMorphology], "{what}");
    assert!(migrated.report.connections.iter().all(|connection| connection.morphology_id.as_deref() != Some("(no rule name)")), "{what}");
}

#[test]
fn a_connection_without_a_rule_name_is_the_only_one_left_out() {
    let unnamed = [
        json!({"morphology_id": null, "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false}),
        json!({"morphology_id": "", "plasticity_flag": false}),
        json!({"plasticity_flag": true}),
        json!([null, 1, 1.0, false]),
    ];
    for unnamed in unnamed {
        let connections = json!({custom(2): [unnamed, named()]});
        let area = |name: &str, connections: Value| {
            json!({
                "cortical_name": name,
                "block_boundaries": [2, 2, 1],
                "per_voxel_neuron_cnt": 1,
                "relative_coordinate": [1, 2, 3],
                "2d_coordinate": [4, 5],
                "cortical_mapping_dst": connections
            })
        };
        check(&convert(7, json!({custom(1): area("A", connections.clone()), custom(2): area("B", json!({}))})), &format!("{unnamed}"));

        let mut flat = serde_json::Map::new();
        for (id, name, connections) in [(custom(1), "A", connections), (custom(2), "B", json!({}))] {
            for (key, value) in [
                ("cx-__name-t", json!(name)),
                ("cx-_group-t", json!("CUSTOM")),
                ("cx-___bbx-i", json!(2)),
                ("cx-___bby-i", json!(2)),
                ("cx-___bbz-i", json!(1)),
                ("cx-_n_cnt-i", json!(1)),
                ("cx-rcordx-i", json!(1)),
                ("cx-rcordy-i", json!(2)),
                ("cx-rcordz-i", json!(3)),
                ("cx-dstmap-d", connections),
            ] {
                flat.insert(format!("_____10c-{id}-{key}"), value);
            }
        }
        check(&convert(2, Value::Object(flat)), &format!("flat, {unnamed}"));
    }
}
