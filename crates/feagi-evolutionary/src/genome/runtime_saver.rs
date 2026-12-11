// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Save RuntimeGenome to JSON file.

This module provides high-level genome saving functionality that works
with RuntimeGenome objects and includes all genome sections.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::{EvoResult, RuntimeGenome};
use std::fs;
use std::path::Path;

/// Save RuntimeGenome to JSON file
pub fn save_genome_to_file<P: AsRef<Path>>(genome: &RuntimeGenome, path: P) -> EvoResult<()> {
    let json_str = save_genome_to_json(genome)?;
    fs::write(path, json_str)?;
    Ok(())
}

/// Save RuntimeGenome to JSON string in flat format (version 3.0)
pub fn save_genome_to_json(genome: &RuntimeGenome) -> EvoResult<String> {
    // Use the hierarchical-to-flat converter
    let json_value = crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(genome)?;
    let json_str = serde_json::to_string_pretty(&json_value)?;
    Ok(json_str)
}

/// Strip IO plate reservations from a genome that leaves its experiment (share, Hub publish,
/// download or export, team project copy).
///
/// Loads `genome_json` the way the loader does, runs
/// [`feagi_structures::genomic::io_plates::strip_io_plate_ownership`] (clears every plate record
/// and `io_plate_id`, unwires the areas that were plated), and returns the genome in the same flat
/// format. IO areas that never had a plate keep their mappings. Idempotent (one pass). Genome only: synapses
/// are the caller's concern.
pub fn strip_io_reservations_for_sharing(
    genome_json: &serde_json::Value,
) -> EvoResult<serde_json::Value> {
    let (mut genome, _report) =
        crate::genome::loader::load_genome_value_with_report(genome_json.clone())?;
    feagi_structures::genomic::io_plates::strip_io_plate_ownership(
        &mut genome.io_plates,
        &mut genome.cortical_areas,
    );
    crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&genome)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{GenomeMetadata, GenomeSignatures, GenomeStats, PhysiologyConfig, RuntimeGenome};
    use std::collections::HashMap;

    #[test]
    fn test_save_minimal_genome() {
        let genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "test_genome".to_string(),
                genome_title: "Test Genome".to_string(),
                genome_description: "A test genome".to_string(),
                version: "2.0".to_string(),
                timestamp: 1234567890.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: crate::MorphologyRegistry::new(),
            modulators: crate::modulators::ModulatorRegistry::new(),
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

        let json_str = save_genome_to_json(&genome).unwrap();
        assert!(json_str.contains("test_genome"));
        assert!(json_str.contains("3.0")); // Version bumped to 3.0
    }

    /// A genome saved from a brain that has modulators must come back with them: a start from
    /// the saved genome alone has no other source for the registry.
    #[test]
    fn modulators_survive_save_and_load() {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;

        let driver = CorticalID::try_from_bytes(b"cdrvmod1").unwrap();
        let area = CorticalArea::new(
            driver,
            9,
            "Reward_Drive".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut modulators = crate::modulators::ModulatorRegistry::new();
        modulators.insert(
            "Reward_Pos".to_string(),
            crate::modulators::ModulatorInstance {
                kind: ModulatorKind::Reward,
                magnitude_percent: 100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                driver_cortical_id: driver,

                recency_window_bursts: None,
            },
        );
        let genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "mods".to_string(),
                genome_title: "Mods".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 1.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(driver, area)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: crate::MorphologyRegistry::new(),
            modulators,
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
        let json = save_genome_to_json(&genome).unwrap();
        let loaded = crate::load_genome_from_json(&json).unwrap();
        assert!(
            loaded.modulators.contains("Reward_Pos"),
            "the saved genome carries the modulator registry: {json}"
        );
    }

    /// Parse -> export -> parse keeps the constant leak of an area, and an area without one
    /// writes nothing.
    #[test]
    fn neuron_constant_leak_survives_save_and_reload() {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let make = |bytes: &[u8; 8], idx: u32, constant_leak: Option<f64>| {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            let mut area = CorticalArea::new(
                id,
                idx,
                "Pacer".to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            if let Some(v) = constant_leak {
                area.properties
                    .insert("neuron_constant_leak".to_string(), serde_json::json!(v));
            }
            (id, area)
        };
        let (with_id, with_c) = make(b"cclk0001", 9, Some(0.25));
        let (without_id, without_c) = make(b"cclk0002", 10, None);
        let genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "constant-leak".to_string(),
                genome_title: "Constant leak".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 1.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(with_id, with_c), (without_id, without_c)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: crate::MorphologyRegistry::new(),
            modulators: crate::modulators::ModulatorRegistry::new(),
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
        let json = save_genome_to_json(&genome).unwrap();
        assert_eq!(json.matches("leak_k-f").count(), 1, "{json}");
        let loaded = crate::load_genome_from_json(&json).unwrap();
        assert_eq!(
            loaded.cortical_areas[&with_id].properties["neuron_constant_leak"],
            serde_json::json!(0.25)
        );
        assert!(!loaded.cortical_areas[&without_id]
            .properties
            .contains_key("neuron_constant_leak"));
        // A second export of the reloaded genome is stable.
        assert_eq!(
            save_genome_to_json(&loaded)
                .unwrap()
                .matches("leak_k-f")
                .count(),
            1
        );
    }

    pub(crate) fn sharing_fixture() -> (serde_json::Value, [String; 3]) {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            IOCorticalAreaConfigurationFlag,
        };
        use feagi_structures::genomic::io_plates::{set_area_io_plate_id, IoPlate};
        let mk = |group: u16, is_input: bool| {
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
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                kind,
            )
            .unwrap()
        };
        let (plated, free_a, free_b) = (mk(1, true), mk(2, true), mk(3, false));
        let ids = [
            plated.cortical_id.as_base_64(),
            free_a.cortical_id.as_base_64(),
            free_b.cortical_id.as_base_64(),
        ];
        let mut areas = HashMap::new();
        for a in [plated, free_a, free_b] {
            areas.insert(a.cortical_id, a);
        }
        let wire = |areas: &mut HashMap<CorticalID, CorticalArea>, s: usize, d: usize| {
            let sid = *areas.keys().find(|k| k.as_base_64() == ids[s]).unwrap();
            areas
                .get_mut(&sid)
                .unwrap()
                .properties
                .entry("cortical_mapping_dst".to_string())
                .or_insert_with(|| serde_json::json!({}))
                .as_object_mut()
                .unwrap()
                .insert(
                    ids[d].clone(),
                    serde_json::json!([{"morphology_id": "episodic_memory"}]),
                );
        };
        wire(&mut areas, 0, 1);
        wire(&mut areas, 2, 0);
        wire(&mut areas, 1, 2);
        let pid = *areas.keys().find(|k| k.as_base_64() == ids[0]).unwrap();
        set_area_io_plate_id(areas.get_mut(&pid).unwrap(), Some("plate-one")).unwrap();
        let mut plates = HashMap::new();
        plates.insert(
            "plate-one".to_string(),
            IoPlate {
                owner_agent_uuid: "0190aaaa-bbbb-7ccc-8ddd-eeeeffff0001".to_string(),
                label: "unit".to_string(),
                anchor: [0, 0, 0],
                reservation_scope: Some("scope-secret-xyz".to_string()),
                index_map: Default::default(),
            },
        );
        let genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "share".to_string(),
                genome_title: "Share".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 1.0,
                brain_regions_root: None,
            },
            cortical_areas: areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: plates,
            morphologies: crate::MorphologyRegistry::new(),
            modulators: crate::modulators::ModulatorRegistry::new(),
            physiology: PhysiologyConfig::default(),
            signatures: GenomeSignatures {
                genome: "0".to_string(),
                blueprint: "0".to_string(),
                physiology: "0".to_string(),
                morphologies: None,
            },
            stats: GenomeStats::default(),
            change_history: Vec::new(),
        };
        let flat =
            crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&genome).unwrap();
        (flat, ids)
    }

    #[test]
    fn sharing_strip_removes_plates_and_unwires_plated_areas() {
        let (flat, ids) = sharing_fixture();
        let before = flat.to_string();
        assert!(before.contains("ioplid-t") && before.contains("io_plates"));
        assert!(before.contains("0190aaaa-bbbb-7ccc-8ddd-eeeeffff0001"));
        assert!(before.contains("scope-secret-xyz"));

        let out = strip_io_reservations_for_sharing(&flat).unwrap();
        let text = out.to_string();
        assert!(out.get("io_plates").is_none());
        for needle in [
            "ioplid-t",
            "io_plate_id",
            "plate-one",
            "0190aaaa-bbbb-7ccc-8ddd-eeeeffff0001",
            "scope-secret-xyz",
            "reservation_scope",
        ] {
            assert!(!text.contains(needle), "output still has {needle}");
        }

        let back = crate::genome::loader::load_genome_value_with_report(out.clone())
            .unwrap()
            .0;
        let by_id = |i: &str| {
            back.cortical_areas
                .values()
                .find(|a| a.cortical_id.as_base_64() == i)
                .unwrap()
        };
        assert!(by_id(&ids[0])
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .is_none_or(|m| m.is_empty()));
        assert!(by_id(&ids[2])
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .is_none_or(|m| m.is_empty()));
        let kept = by_id(&ids[1]).properties["cortical_mapping_dst"]
            .as_object()
            .unwrap();
        assert!(kept.contains_key(&ids[2]), "never-plated wiring stays");
        assert!(!kept.contains_key(&ids[0]));
    }

    #[test]
    fn sharing_strip_is_idempotent() {
        let (flat, _ids) = sharing_fixture();
        let once = strip_io_reservations_for_sharing(&flat).unwrap();
        let twice = strip_io_reservations_for_sharing(&once).unwrap();
        assert!(once == twice, "second strip changed the genome");
    }

    #[test]
    fn plain_load_save_is_a_fixed_point() {
        let (flat, _ids) = sharing_fixture();
        let loaded = crate::genome::loader::load_genome_value_with_report(flat)
            .unwrap()
            .0;
        let once =
            crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&loaded).unwrap();
        let again = crate::genome::loader::load_genome_value_with_report(once.clone())
            .unwrap()
            .0;
        let twice =
            crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&again).unwrap();
        assert!(once == twice, "save(load(x)) changed on the second round");
    }

    // ---- saver round-trip checks on real genomes ----

    fn genome_with_memory_area() -> RuntimeGenome {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        let mut genome = crate::load_essential_genome().expect("essential genome");
        let mut mem = CorticalArea::new(
            CorticalID::try_from_bytes(b"mmemsave").expect("memory id"),
            0,
            "mem_save".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(2));
        mem.properties
            .insert("2d_coordinate".to_string(), serde_json::json!([0, 0]));
        mem.properties
            .insert("lifespan_growth_rate".to_string(), serde_json::json!(1.5));
        genome.cortical_areas.insert(mem.cortical_id, mem);
        genome
    }

    fn real_genomes() -> Vec<(&'static str, RuntimeGenome)> {
        vec![
            ("essential", crate::load_essential_genome().unwrap()),
            ("test", crate::load_test_genome().unwrap()),
            ("memory", genome_with_memory_area()),
        ]
    }

    /// The signatures the saver writes equal the ones the loader computes on reload.
    ///
    /// Both sign the flat form through `generate_signatures_for_flat`.
    #[test]
    fn written_signatures_equal_reloaded_signatures() {
        for (name, genome) in real_genomes() {
            let flat = crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&genome)
                .unwrap();
            let written = &flat["signatures"];
            let back = crate::genome::loader::load_genome_value_with_report(flat.clone())
                .unwrap()
                .0;
            assert_eq!(
                written["genome"],
                back.signatures.genome.as_str(),
                "{name}: genome"
            );
            assert_eq!(
                written["blueprint"],
                back.signatures.blueprint.as_str(),
                "{name}: blueprint"
            );
            assert_eq!(
                written["physiology"],
                back.signatures.physiology.as_str(),
                "{name}: physiology"
            );
        }
    }

    #[test]
    fn real_genomes_load_save_is_a_fixed_point() {
        for (name, genome) in real_genomes() {
            let once = crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&genome)
                .unwrap();
            let again = crate::genome::loader::load_genome_value_with_report(once.clone())
                .unwrap()
                .0;
            let twice = crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&again)
                .unwrap();
            assert!(once == twice, "{name}: save(load(x)) changed on round two");
        }
    }

    /// `mem_gr-i` carries the declared integer letter but the runtime value is an f32: the saver
    /// keeps a fractional value and the loader accepts an integer or a fraction.
    #[test]
    fn lifespan_growth_rate_round_trips_fractional_and_integer_values() {
        let genome = genome_with_memory_area();
        let flat =
            crate::converter_hierarchical_to_flat::convert_hierarchical_to_flat(&genome).unwrap();
        let key = flat["blueprint"]
            .as_object()
            .unwrap()
            .keys()
            .find(|k| k.ends_with("-mem_gr-i") && flat["blueprint"][k.as_str()] == 1.5)
            .cloned()
            .expect("fractional growth rate written under mem_gr-i");
        for value in [serde_json::json!(2), serde_json::json!(1.5)] {
            let mut edited = flat.clone();
            edited["blueprint"][key.as_str()] = value.clone();
            let back = crate::genome::loader::load_genome_value_with_report(edited)
                .unwrap()
                .0;
            let area = back
                .cortical_areas
                .values()
                .find(|a| a.name == "mem_save")
                .expect("memory area");
            assert_eq!(
                area.properties["lifespan_growth_rate"].as_f64(),
                value.as_f64()
            );
        }
    }
}
