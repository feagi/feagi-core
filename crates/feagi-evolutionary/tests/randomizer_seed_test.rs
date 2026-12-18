// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! The seed of a `randomizer` mapping rule lives on the rule: it is given once, survives
//! save and load, and survives the area-id remap of amalgamation.

use feagi_evolutionary::{
    load_genome_from_json, remap_guest_custom_memory_cortical_ids_for_amalgamation, rule_seed,
    save_genome_to_json, GenomeMetadata, GenomeSignatures, GenomeStats, MorphologyRegistry,
    PhysiologyConfig, RuntimeGenome,
};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn area(id: CorticalID, idx: u32, name: &str) -> CorticalArea {
    CorticalArea::new(
        id,
        idx,
        name.to_string(),
        CorticalAreaDimensions::new(2, 2, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .unwrap()
}

/// Two areas, `src -> dst` carrying one rule of `morphology_id` with the given extra keys.
fn genome_with_rule(rule: Value) -> (RuntimeGenome, CorticalID, CorticalID) {
    let src = CorticalID::try_from_bytes(b"csrc0001").unwrap();
    let dst = CorticalID::try_from_bytes(b"cdst0001").unwrap();
    let mut src_area = area(src, 9, "Src");
    src_area.properties.insert(
        "cortical_mapping_dst".to_string(),
        json!({ dst.as_base_64(): [rule] }),
    );
    let genome = RuntimeGenome {
        metadata: GenomeMetadata {
            genome_id: "randomizer-seed".to_string(),
            genome_title: "Randomizer seed".to_string(),
            genome_description: String::new(),
            version: "3.0".to_string(),
            timestamp: 1.0,
            brain_regions_root: None,
        },
        cortical_areas: HashMap::from([(src, src_area), (dst, area(dst, 10, "Dst"))]),
        brain_regions: HashMap::new(),
        classifiers: HashMap::new(),
        io_plates: HashMap::new(),
        morphologies: MorphologyRegistry::new(),
        modulators: feagi_evolutionary::ModulatorRegistry::new(),
        physiology: PhysiologyConfig::default(),
        signatures: GenomeSignatures {
            genome: "0000000000000000".to_string(),
            blueprint: "0000000000000000".to_string(),
            physiology: "0000000000000000".to_string(),
            morphologies: None,
        },
        stats: GenomeStats::default(),
        change_history: Vec::new(),
    };
    (genome, src, dst)
}

fn seed_of(genome: &RuntimeGenome, src: &CorticalID, dst: &CorticalID) -> Option<u64> {
    let rule = &genome.cortical_areas[src].properties["cortical_mapping_dst"][dst.as_base_64()][0];
    rule_seed(rule.as_object().unwrap())
}

#[test]
fn seed_survives_save_and_load() {
    let (genome, src, dst) = genome_with_rule(json!({
        "morphology_id": "randomizer",
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
        "seed": 123456789012u64,
    }));
    let json = save_genome_to_json(&genome).unwrap();
    let loaded = load_genome_from_json(&json).unwrap();
    assert_eq!(seed_of(&loaded, &src, &dst), Some(123456789012));
}

#[test]
fn rule_without_seed_gets_one_at_load_and_the_save_contains_it() {
    let (genome, src, dst) = genome_with_rule(json!({
        "morphology_id": "randomizer",
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
    }));
    let loaded = load_genome_from_json(&save_genome_to_json(&genome).unwrap()).unwrap();
    let seed = seed_of(&loaded, &src, &dst).expect("seed given at load");

    // The saved genome carries it, and a second load keeps the same value.
    let saved_again = save_genome_to_json(&loaded).unwrap();
    assert!(
        saved_again.contains(&seed.to_string()),
        "saved genome must contain seed {seed}"
    );
    let reloaded = load_genome_from_json(&saved_again).unwrap();
    assert_eq!(seed_of(&reloaded, &src, &dst), Some(seed));
}

#[test]
fn other_morphologies_get_no_seed() {
    let (genome, src, dst) = genome_with_rule(json!({
        "morphology_id": "projector",
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
    }));
    let loaded = load_genome_from_json(&save_genome_to_json(&genome).unwrap()).unwrap();
    assert_eq!(seed_of(&loaded, &src, &dst), None);
}

#[test]
fn seed_survives_amalgamation_area_id_remap() {
    let (mut genome, src, dst) = genome_with_rule(json!({
        "morphology_id": "randomizer",
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
        "seed": 987654321u64,
    }));
    // The host already uses both ids, so the guest areas are given new ids.
    let reserved: HashSet<String> = [src.as_base_64(), dst.as_base_64()].into_iter().collect();
    let remap =
        remap_guest_custom_memory_cortical_ids_for_amalgamation(&mut genome, &reserved).unwrap();
    assert_eq!(remap.len(), 2, "both areas are remapped");
    let new_src = CorticalID::try_from_base_64(&remap[&src.as_base_64()]).unwrap();
    let new_dst = CorticalID::try_from_base_64(&remap[&dst.as_base_64()]).unwrap();
    assert_ne!((new_src, new_dst), (src, dst));
    assert_eq!(seed_of(&genome, &new_src, &new_dst), Some(987654321));
}
