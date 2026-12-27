//! The ports of the regions: what converts, what is dropped and named in the report, and what refuses the file
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_io_units::Frames;
use crate::migrator_legacy_v7::chain::upgrade_to_v7;
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::{MigrateError, Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

//region Helpers

fn custom(tag: u8) -> String {
    STANDARD.encode([b'c', tag, 1, 2, 3, 4, 5, 6])
}

fn area(name: &str) -> Value {
    json!({
        "cortical_name": name,
        "block_boundaries": [1, 1, 1],
        "per_voxel_neuron_cnt": 1,
        "relative_coordinate": [1, 2, 3],
        "2d_coordinate": [4, 5],
        "cortical_mapping_dst": {}
    })
}

/// An outer region with an inner one that holds A, B and C
fn document(outer: Value, mut inner: Value) -> Vec<u8> {
    inner["parent_region_id"] = json!("outer");
    let document = json!({
        "genome_id": "test genome",
        "genome_title": "Test",
        "genome_schema_version": 7,
        "blueprint": { custom(1): area("A"), custom(2): area("B"), custom(3): area("C") },
        "brain_regions": {
            "root": {"name": "Root", "cortical_areas": [], "properties": {}},
            "outer": {"name": "Outer", "cortical_areas": [], "properties": outer},
            "inner": {"name": "Inner", "cortical_areas": [custom(1), custom(2), custom(3)], "properties": inner}
        },
        "brain_regions_root": "root",
        "neuron_morphologies": {},
        "physiology": {"simulation_timestep": 0.05}
    });
    serde_json::to_vec(&document).expect("the made up genome is JSON")
}

fn convert(bytes: &[u8]) -> Result<Migrated, MigrateError> {
    let upgraded = upgrade_to_v7(bytes)?;
    migrate_to_feagi_v8_lite_or_full(&upgraded.genome, &upgraded.header, upgraded.chain)
}

fn ports_of<'a>(migrated: &'a Migrated, old_region: &str) -> &'a RegionPorts {
    let GenomeStorageLiteOrFull::Lite(genome) = &migrated.genome else {
        panic!("not a lite genome")
    };
    let new = &migrated.report.ids.regions[old_region];
    let (_, region) = genome
        .get_inner_brain_regions()
        .iter()
        .find(|(id, _)| id.to_uuid_string() == *new)
        .expect("the region");
    region.get_ports()
}

fn names(migrated: &Migrated, areas: &[crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier]) -> Vec<String> {
    areas
        .iter()
        .map(|area| {
            migrated
                .report
                .ids
                .areas
                .iter()
                .find(|(_, new)| **new == area.to_string())
                .expect("an old id")
                .0
                .clone()
        })
        .collect()
}

fn dropped(migrated: &Migrated) -> Vec<(String, String, String)> {
    let mut all: Vec<_> = migrated
        .report
        .dropped_ports
        .iter()
        .map(|port| (port.region.clone(), port.list.clone(), port.area.clone()))
        .collect();
    all.sort();
    all
}

//endregion

#[test]
fn ports_and_signal_types_convert_and_what_does_not_is_named() {
    let stated = json!({"kind": "SignedPercentage", "signed": true, "frame": "Incremental", "positioning": null, "source": "author"});
    let missing = custom(9);
    let outer = json!({
        "designated_inputs": [custom(2), custom(1)],
        "designated_outputs": [custom(3)],
        "port_encoding": { custom(1): stated.clone() }
    });
    let inner = json!({
        "designated_inputs": [custom(1), missing.clone(), custom(2)],
        "designated_outputs": [],
        "port_encoding": { custom(1): stated }
    });
    let migrated = convert(&document(outer, inner)).expect("the genome converts");

    let inner = ports_of(&migrated, "inner");
    assert_eq!(names(&migrated, inner.inputs()), [custom(1), custom(2)]);
    assert!(inner.outputs().is_empty());
    let signal = PortSignal {
        kind: Some(PortKind::SignedPercentage),
        signed: Some(true),
        frame: Some(Frames::Incremental),
        positioning: None,
        source: PortSignalSource::Author,
    };
    assert_eq!(inner.signals().iter().map(|(_, signal)| *signal).collect::<Vec<_>>(), [signal]);

    // The outer region keeps the order of its own list. C is in its child, which does not list it
    let outer = ports_of(&migrated, "outer");
    assert_eq!(names(&migrated, outer.inputs()), [custom(2), custom(1)]);
    assert!(outer.outputs().is_empty() && outer.signals().is_empty());

    let mut expected = vec![
        ("inner".to_string(), KEY_DESIGNATED_INPUTS.to_string(), missing),
        ("outer".to_string(), KEY_DESIGNATED_OUTPUTS.to_string(), custom(3)),
        ("outer".to_string(), KEY_PORT_ENCODING.to_string(), custom(1)),
    ];
    expected.sort();
    assert_eq!(dropped(&migrated), expected);
    assert!(migrated.report.dropped_ports.iter().any(|port| port.reason == DROP_PORT_EXPORTED));
}

#[test]
fn ports_next_to_the_properties_are_read_too() {
    let mut bytes: Value = serde_json::from_slice(&document(json!({}), json!({}))).expect("JSON");
    bytes["brain_regions"]["inner"]["designated_outputs"] = json!([custom(3)]);
    let migrated = convert(&serde_json::to_vec(&bytes).expect("JSON")).expect("the genome converts");
    assert_eq!(names(&migrated, ports_of(&migrated, "inner").outputs()), [custom(3)]);
    assert!(migrated.report.dropped_ports.is_empty());
}

#[test]
fn a_port_encoding_of_another_shape_refuses_the_file() {
    for entry in [
        json!({ custom(1): {"kind": "Boolean"} }),
        json!({ custom(1): {"kind": "Boolean", "source": "guess"} }),
        json!({ custom(1): {"kind": "Boolean", "source": "author", "more": 1} }),
        json!({ custom(1): {"kind": "Colour", "source": "author"} }),
    ] {
        let result = convert(&document(json!({}), json!({"designated_inputs": [custom(1)], "port_encoding": entry})));
        assert!(matches!(result, Err(MigrateError::NotVersion7(_))), "{entry}");
    }
    let entry = json!({ "no id": {"source": "author"} });
    let result = convert(&document(json!({}), json!({"port_encoding": entry})));
    assert!(matches!(result, Err(MigrateError::PortEncodingKey { .. })), "{:?}", result.err());
}
