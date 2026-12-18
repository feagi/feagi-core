// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
End-to-end integration test for feagi-evo.

Tests the complete genome workflow:
1. Create genome from template
2. Validate genome
3. Save to JSON
4. Load from JSON
5. Validate again

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use feagi_evolutionary::{
    create_genome_with_core_morphologies, load_genome_from_json, save_genome_to_json,
    validate_genome,
};

#[test]
fn test_complete_genome_workflow() {
    // 1. Create genome from template
    let mut genome = create_genome_with_core_morphologies(
        "test_workflow_genome".to_string(),
        "End-to-End Test Genome".to_string(),
    );

    // Add a cortical area (use valid core ID)
    let test_id = feagi_evolutionary::string_to_cortical_id("_power").expect("Valid ID");
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
    };
    let area = CorticalArea::new(
        test_id,
        0,
        "Test Area".to_string(),
        CorticalAreaDimensions::new(10, 10, 10).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .expect("Failed to create cortical area");

    genome.cortical_areas.insert(test_id, area);

    // 2. Validate genome
    let validation = validate_genome(&genome);
    assert!(
        validation.errors.is_empty(),
        "Genome should have no errors: {:?}",
        validation.errors
    );

    // 3. Save to JSON
    let json_str = save_genome_to_json(&genome).expect("Failed to save genome");
    assert!(json_str.contains("test_workflow_genome"));
    // Note: saved as base64, not "_power" directly
    assert!(json_str.contains("block_to_block"));

    // 4. Load from JSON
    let loaded_genome = load_genome_from_json(&json_str).expect("Failed to load genome");

    // 5. Validate loaded genome
    let validation2 = validate_genome(&loaded_genome);
    assert!(
        validation2.errors.is_empty(),
        "Loaded genome should have no errors: {:?}",
        validation2.errors
    );

    // 6. Verify data integrity
    assert_eq!(loaded_genome.metadata.genome_id, "test_workflow_genome");
    assert_eq!(loaded_genome.cortical_areas.len(), 1);

    let test_id = feagi_evolutionary::string_to_cortical_id("_power").expect("Valid ID");
    assert!(loaded_genome.cortical_areas.contains_key(&test_id));
    assert!(loaded_genome.morphologies.contains("block_to_block"));
    assert!(loaded_genome.morphologies.contains("projector"));
    // Version is upgraded to 3.0 (flat format) when saving
    assert_eq!(loaded_genome.metadata.version, "3.0");

    println!("✅ Complete genome workflow test passed!");
    println!(
        "   - Created genome with {} morphologies",
        loaded_genome.morphologies.count()
    );
    println!(
        "   - Cortical areas: {}",
        loaded_genome.cortical_areas.len()
    );
    println!("   - Validation: {} warnings", validation2.warnings.len());
}

#[test]
fn test_minimal_genome_creation() {
    use feagi_evolutionary::create_minimal_genome;

    let genome = create_minimal_genome("minimal_test".to_string(), "Minimal Test".to_string());

    assert_eq!(genome.metadata.genome_id, "minimal_test");
    assert_eq!(genome.cortical_areas.len(), 0);
    assert_eq!(genome.morphologies.count(), 0);

    let validation = validate_genome(&genome);
    // Should have warnings about empty areas and morphologies, but no errors
    assert!(validation.errors.is_empty());
    assert!(!validation.warnings.is_empty());

    println!("✅ Minimal genome creation test passed!");
}

#[test]
fn test_flat_to_hierarchical_conversion() {
    use feagi_evolutionary::convert_flat_to_hierarchical;
    use serde_json::json;

    let flat = json!({
        "genome_id": "flat_test",
        "genome_title": "Flat Test Genome",
        "version": "2.0",
        "blueprint": {
            "_____10c-___power-cx-__name-t": "Test Area",
            "_____10c-___power-cx-___bbx-i": 10,
            "_____10c-___power-cx-___bby-i": 10,
            "_____10c-___power-cx-___bbz-i": 10,
            "_____10c-___power-cx-rcordx-i": 0,
            "_____10c-___power-cx-rcordy-i": 0,
            "_____10c-___power-cx-rcordz-i": 0,
            "_____10c-___power-cx-_group-t": "CORE"
        },
        "neuron_morphologies": {
            "block_to_block": {
                "type": "vectors",
                "parameters": {"vectors": [[0, 0, 0]]},
                "class": "core"
            }
        },
        "physiology": {
            "simulation_timestep": 0.025,
            "max_age": 10000000
        },
    });

    // Convert flat to hierarchical
    let hierarchical = convert_flat_to_hierarchical(&flat).expect("Conversion failed");

    // Verify conversion
    assert!(hierarchical.get("blueprint").is_some());
    let blueprint = hierarchical.get("blueprint").unwrap().as_object().unwrap();
    assert!(
        blueprint.contains_key("___power"),
        "Blueprint should contain ___power area"
    );

    let area = blueprint.get("___power").unwrap().as_object().unwrap();
    assert_eq!(area.get("cortical_name").unwrap(), "Test Area");
    assert_eq!(area.get("cortical_type").unwrap(), "CORE");

    // Load as RuntimeGenome
    let json_str = serde_json::to_string_pretty(&hierarchical).unwrap();
    let genome = load_genome_from_json(&json_str).expect("Failed to load converted genome");

    assert_eq!(genome.metadata.genome_id, "flat_test");
    assert_eq!(genome.cortical_areas.len(), 1);

    println!("✅ Flat-to-hierarchical conversion test passed!");
}

#[test]
fn test_flat_dstmap_object_rules_preserved() {
    use serde_json::json;

    // This matches the real-world case where:
    // - Genome blueprint is flat (keys like "_____10c-<id>-cx-...")
    // - dstmap-d stores rules as objects (not legacy arrays)
    //
    // Historically, `converter_flat_full::process_dstmap` expected array rules and would drop
    // object rules, resulting in "no cortical mapping" and zero synapses during synaptogenesis.
    let flat = json!({
        "genome_id": "flat_dstmap_object_rules_test",
        "genome_title": "Flat dstmap object-rules test",
        "version": "3.0",
        "blueprint": {
            // src: vision_C (base64 cortical id)
            "_____10c-aXN2aQkABAA=-cx-__name-t": "vision_C",
            "_____10c-aXN2aQkABAA=-cx-_group-t": "IPU",
            "_____10c-aXN2aQkABAA=-cx-___bbx-i": 8,
            "_____10c-aXN2aQkABAA=-cx-___bby-i": 8,
            "_____10c-aXN2aQkABAA=-cx-___bbz-i": 1,
            "_____10c-aXN2aQkABAA=-cx-rcordx-i": 0,
            "_____10c-aXN2aQkABAA=-cx-rcordy-i": 0,
            "_____10c-aXN2aQkABAA=-cx-rcordz-i": 0,
            "_____10c-aXN2aQkABAA=-cx-dstmap-d": {
                // dst: oimg Unit 0 (base64 cortical id)
                "b2ltZwkAAAA=": [
                    {
                        "morphology_id": "projector",
                        "morphology_scalar": [1, 1, 1],
                        "postSynapticCurrent_multiplier": 1,
                        "plasticity_flag": false
                    }
                ]
            },
            // dst area definition (must exist for end-to-end validation)
            "_____10c-b2ltZwkAAAA=-cx-__name-t": "oimg Unit 0",
            "_____10c-b2ltZwkAAAA=-cx-_group-t": "CUSTOM",
            "_____10c-b2ltZwkAAAA=-cx-___bbx-i": 8,
            "_____10c-b2ltZwkAAAA=-cx-___bby-i": 8,
            "_____10c-b2ltZwkAAAA=-cx-___bbz-i": 1,
            "_____10c-b2ltZwkAAAA=-cx-rcordx-i": 10,
            "_____10c-b2ltZwkAAAA=-cx-rcordy-i": 0,
            "_____10c-b2ltZwkAAAA=-cx-rcordz-i": 0
        },
        "neuron_morphologies": {
            "projector": { "class": "core", "type": "functions", "parameters": {} }
        },
        "physiology": { "simulation_timestep": 0.025, "max_age": 10000000, "quantization_precision": "fp32" },
        "stats": { "innate_cortical_area_count": 2, "innate_neuron_count": 0, "innate_synapse_count": 0 },
        "signatures": { "genome": "0000000000000000", "blueprint": "0000000000000000", "physiology": "0000000000000000" },
        "timestamp": 1234567890.0
    });

    let json_str = serde_json::to_string_pretty(&flat).unwrap();
    let genome =
        feagi_evolutionary::load_genome_from_json(&json_str).expect("Failed to load genome");

    let src_id =
        feagi_evolutionary::string_to_cortical_id("aXN2aQkABAA=").expect("Valid base64 src id");
    let dst_id_b64 = "b2ltZwkAAAA=";

    let src_area = genome
        .cortical_areas
        .get(&src_id)
        .expect("Source area should exist");

    let dstmap = src_area
        .properties
        .get("cortical_mapping_dst")
        .and_then(|v| v.as_object())
        .expect("cortical_mapping_dst should be present and an object");

    let rules = dstmap
        .get(dst_id_b64)
        .and_then(|v| v.as_array())
        .expect("dst rules should be an array");

    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["morphology_id"], "projector");
    assert_eq!(rules[0]["postSynapticCurrent_multiplier"], 1);
    assert_eq!(rules[0]["plasticity_flag"], false);
}

#[test]
fn test_save_load_roundtrip_memory_plastic_and_regions() {
    use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        MemoryCorticalType,
    };
    use std::collections::HashMap;

    let src_id = CorticalID::try_from_bytes(b"csrc_e2e").expect("src id");
    let mem_id = CorticalID::try_from_bytes(b"mmem_e2e").expect("mem id");

    let mut src = CorticalArea::new(
        src_id,
        7,
        "src".to_string(),
        CorticalAreaDimensions::new(2, 2, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .unwrap();
    src.properties.insert(
        "cortical_mapping_dst".to_string(),
        serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "projector",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": true,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "plasticity_window": 3
                }]
        }),
    );

    let mut mem = CorticalArea::new(
        mem_id,
        8,
        "memory".to_string(),
        CorticalAreaDimensions::new(2, 2, 1).unwrap(),
        (5, 0, 0).into(),
        CorticalAreaType::Memory(MemoryCorticalType::Memory),
    )
    .unwrap();
    mem.properties
        .insert("is_mem_type".to_string(), serde_json::json!(true));
    mem.properties.insert(
        "memory_twin_of".to_string(),
        serde_json::json!(src_id.as_base_64()),
    );

    let region = BrainRegion::new(
        RegionID::new(),
        "e2e-region".to_string(),
        RegionType::Undefined,
    )
    .unwrap()
    .with_areas([src_id, mem_id]);
    let region_key = region.region_id.to_string();

    let mut morphologies = feagi_evolutionary::MorphologyRegistry::new();
    morphologies.add_morphology(
        "projector".to_string(),
        feagi_evolutionary::Morphology {
            morphology_type: feagi_evolutionary::MorphologyType::Functions,
            parameters: feagi_evolutionary::MorphologyParameters::Functions {},
            class: "core".to_string(),
        },
    );

    let mut cortical_areas = HashMap::new();
    cortical_areas.insert(src_id, src);
    cortical_areas.insert(mem_id, mem);
    let mut brain_regions = HashMap::new();
    brain_regions.insert(region_key.clone(), region);

    let genome = feagi_evolutionary::RuntimeGenome {
        metadata: feagi_evolutionary::GenomeMetadata {
            genome_id: "e2e_full".to_string(),
            genome_title: "E2E full".to_string(),
            genome_description: "".to_string(),
            version: "2.0".to_string(),
            timestamp: 1.0,
            brain_regions_root: Some(region_key.clone()),
        },
        cortical_areas,
        brain_regions,
        classifiers: std::collections::HashMap::new(),
        io_plates: HashMap::new(),
        morphologies,
        modulators: feagi_evolutionary::ModulatorRegistry::new(),
        physiology: feagi_evolutionary::PhysiologyConfig::default(),
        signatures: feagi_evolutionary::GenomeSignatures {
            genome: "0".to_string(),
            blueprint: "0".to_string(),
            physiology: "0".to_string(),
            morphologies: None,
        },
        stats: feagi_evolutionary::GenomeStats::default(),
        change_history: Vec::new(),
    };

    let json = save_genome_to_json(&genome).expect("save");
    let loaded = load_genome_from_json(&json).expect("load");
    assert_eq!(loaded.cortical_areas.len(), 2);
    assert!(loaded.cortical_areas.contains_key(&mem_id));
    assert!(loaded.brain_regions.contains_key(&region_key));
    assert!(loaded.morphologies.contains("projector"));
    let dstmap = loaded.cortical_areas[&src_id].properties["cortical_mapping_dst"]
        .as_object()
        .expect("dstmap present");
    let has_plastic = dstmap.values().any(|rules| {
        rules
            .as_array()
            .map(|arr| {
                arr.iter()
                    .any(|rule| rule.get("plasticity_flag") == Some(&serde_json::json!(true)))
            })
            .unwrap_or(false)
    });
    assert!(
        has_plastic,
        "plastic mapping missing after roundtrip: {dstmap:?}"
    );
    assert_eq!(
        loaded.cortical_areas[&mem_id].properties["is_mem_type"],
        true
    );
}

#[test]
fn test_save_load_roundtrip_rate_modulated_leak_per_neuron() {
    let cfg = serde_json::json!({
        "enabled": true,
        "target_mode": "per_neuron",
        "arm_bursts": 300,
        "arm_tau_bursts": 75.0,
        "min_target_firing_per_burst": 0.002,
        "arm_epoch": 4,
        "gain": 0.05,
    });
    roundtrip_rate_modulated_leak(cfg);
}

#[test]
fn test_save_load_roundtrip_rate_modulated_leak_current_mode() {
    let cfg = serde_json::json!({
        "enabled": true,
        "leak_target": "current",
        "leak_current_min": 0.0,
        "leak_current_max": 12.5,
        "gain": 0.05,
    });
    roundtrip_rate_modulated_leak(cfg);
}

fn roundtrip_rate_modulated_leak(cfg: serde_json::Value) {
    use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
    };
    use std::collections::HashMap;

    let id = CorticalID::try_from_bytes(b"chom_e2e").expect("id");
    let mut area = CorticalArea::new(
        id,
        7,
        "pop".to_string(),
        CorticalAreaDimensions::new(3, 3, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .unwrap();
    area.properties
        .insert("rate_modulated_leak".to_string(), cfg.clone());
    let region = BrainRegion::new(RegionID::new(), "r".to_string(), RegionType::Undefined)
        .unwrap()
        .with_areas([id]);
    let region_key = region.region_id.to_string();
    let mut cortical_areas = HashMap::new();
    cortical_areas.insert(id, area);
    let mut brain_regions = HashMap::new();
    brain_regions.insert(region_key.clone(), region);
    let genome = feagi_evolutionary::RuntimeGenome {
        metadata: feagi_evolutionary::GenomeMetadata {
            genome_id: "e2e_rml".to_string(),
            genome_title: "E2E rml".to_string(),
            genome_description: "".to_string(),
            version: "2.0".to_string(),
            timestamp: 1.0,
            brain_regions_root: Some(region_key.clone()),
        },
        cortical_areas,
        brain_regions,
        classifiers: std::collections::HashMap::new(),
        io_plates: HashMap::new(),
        morphologies: feagi_evolutionary::MorphologyRegistry::new(),
        modulators: feagi_evolutionary::ModulatorRegistry::new(),
        physiology: feagi_evolutionary::PhysiologyConfig::default(),
        signatures: feagi_evolutionary::GenomeSignatures {
            genome: "0".to_string(),
            blueprint: "0".to_string(),
            physiology: "0".to_string(),
            morphologies: None,
        },
        stats: feagi_evolutionary::GenomeStats::default(),
        change_history: Vec::new(),
    };
    let json = save_genome_to_json(&genome).expect("save");
    let loaded = load_genome_from_json(&json).expect("load");
    assert_eq!(
        loaded.cortical_areas[&id].properties["rate_modulated_leak"],
        cfg
    );
}
