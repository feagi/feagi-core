// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! The top-level `io_plates` genome key: absent when empty, loads when absent, round-trips with
//! the `io_plate_id` area property.

use feagi_evolutionary::{
    load_genome_from_json, save_genome_to_json, GenomeMetadata, GenomeSignatures, GenomeStats,
    MorphologyRegistry, PhysiologyConfig, RuntimeGenome,
};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
    IOCorticalAreaConfigurationFlag,
};
use feagi_structures::genomic::io_plates::{
    assign_io_areas, raw_io_plate_id, IO_PLATE_ID_PROPERTY,
};
use std::collections::HashMap;

fn io_area(is_input: bool, group: u16, x: i32) -> CorticalArea {
    let id = IOCorticalAreaConfigurationFlag::Boolean.as_io_cortical_id(
        is_input,
        *b"abc",
        group.into(),
        0u8.into(),
    );
    let kind = if is_input {
        CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean)
    } else {
        CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean)
    };
    CorticalArea::new(
        id,
        group as u32,
        format!("io{group}"),
        CorticalAreaDimensions::new(2, 1, 1).unwrap(),
        (x, 0, 0).into(),
        kind,
    )
    .unwrap()
}

fn genome(areas: Vec<CorticalArea>) -> RuntimeGenome {
    RuntimeGenome {
        metadata: GenomeMetadata {
            genome_id: "plates".to_string(),
            genome_title: "Plates".to_string(),
            genome_description: String::new(),
            version: "3.0".to_string(),
            timestamp: 1.0,
            brain_regions_root: None,
        },
        cortical_areas: areas.into_iter().map(|a| (a.cortical_id, a)).collect(),
        brain_regions: HashMap::new(),
        classifiers: HashMap::new(),
        io_plates: HashMap::new(),
        morphologies: MorphologyRegistry::new(),
        modulators: feagi_evolutionary::modulators::ModulatorRegistry::new(),
        physiology: PhysiologyConfig::default(),
        signatures: GenomeSignatures {
            genome: "0000000000000000".to_string(),
            blueprint: "0000000000000000".to_string(),
            physiology: "0000000000000000".to_string(),
            morphologies: None,
        },
        stats: GenomeStats::default(),
        change_history: Vec::new(),
    }
}

#[test]
fn io_plates_absent_key_loads_and_empty_map_saves_no_key() {
    let g = genome(vec![io_area(true, 1, 0)]);
    let json = save_genome_to_json(&g).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(value.get("io_plates").is_none(), "empty map omits the key");
    let loaded = load_genome_from_json(&json).unwrap();
    assert!(loaded.io_plates.is_empty());
    assert_eq!(loaded.cortical_areas.len(), 1);
}

#[test]
fn io_plates_round_trip_through_json() {
    let mut g = genome(vec![io_area(true, 1, 0), io_area(false, 2, 10)]);
    let ids: Vec<CorticalID> = g.cortical_areas.keys().copied().collect();
    let owner = uuid_v7();
    let out = assign_io_areas(
        &mut g.io_plates,
        &mut g.cortical_areas,
        &owner,
        "agent a",
        &ids,
        None,
    )
    .unwrap();
    g.io_plates
        .get_mut(&out.plate_id)
        .unwrap()
        .reservation_scope = Some("scope-1".to_string());
    let expected = g.io_plates[&out.plate_id].clone();

    let json = save_genome_to_json(&g).unwrap();
    let loaded = load_genome_from_json(&json).unwrap();

    assert_eq!(loaded.io_plates.len(), 1);
    assert_eq!(loaded.io_plates[&out.plate_id], expected);
    assert_eq!(loaded.io_plates[&out.plate_id].owner_agent_uuid, owner);
    for id in &ids {
        assert_eq!(
            raw_io_plate_id(&loaded.cortical_areas[id]),
            Some(out.plate_id.as_str()),
            "{IO_PLATE_ID_PROPERTY} survives save and load"
        );
    }
}

fn uuid_v7() -> String {
    uuid::Uuid::now_v7().to_string()
}
