//! Tests of the brain server that need the inner crates. The others are in `tests/`

use crate::test_ports as ports;

/// The brain of a genome file, with each area named instead of identified, as the builder rolls the IDs of areas anew
#[cfg(feature = "std")]
fn brain_by_area_names(file: &[u8]) -> serde_json::Value {
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
    use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;

    let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<FeagiIndexQuantizationLegacy>::from_file_bytes(file).unwrap() else {
        panic!("a genome file holds a lite genome");
    };
    let mut brain = serde_json::to_value(&genome).unwrap();
    let mut names = Vec::<(serde_json::Value, serde_json::Value)>::new();
    for area in brain["areas"].as_array().unwrap() {
        let name = area["metadata"]["name"].clone();
        assert!(names.iter().all(|(_, other)| *other != name), "two areas are named {name}");
        names.push((area["id"].clone(), name));
    }
    replace(&mut brain, &names);
    // The IDs set the order of these lists
    for list in ["areas", "mappings"] {
        brain[list].as_array_mut().unwrap().sort_by_key(|entry| entry.to_string());
    }
    brain
}

#[cfg(feature = "std")]
fn replace(value: &mut serde_json::Value, names: &[(serde_json::Value, serde_json::Value)]) {
    if let Some((_, name)) = names.iter().find(|(id, _)| id == value) {
        *value = name.clone();
    } else if let Some(list) = value.as_array_mut() {
        list.iter_mut().for_each(|entry| replace(entry, names));
    } else if let Some(fields) = value.as_object_mut() {
        fields.values_mut().for_each(|field| replace(field, names));
    }
}

#[cfg(all(feature = "old-formats", feature = "runtime_feagi_design_server"))]
mod agent_areas_over_rest;
#[cfg(all(feature = "old-formats", feature = "runtime_feagi_design_server"))]
mod area_edits_over_rest;
#[cfg(feature = "runtime_feagi_design_server")]
mod burst_numbers_over_rest;
#[cfg(feature = "legacy-genomes")]
mod genome_after_clear;
#[cfg(feature = "runtime_feagi_design_server")]
mod genome_changes_over_rest;
#[cfg(all(feature = "runtime_feagi_design_server", feature = "legacy-genomes"))]
mod genome_load_over_rest;
#[cfg(feature = "runtime_feagi_design_server")]
mod genome_that_does_not_load;
#[cfg(all(feature = "std", feature = "old-formats"))]
mod legacy_registration;
#[cfg(feature = "runtime_feagi_design_server")]
mod live_data;
#[cfg(all(feature = "old-formats", feature = "runtime_feagi_design_server"))]
mod old_formats_over_rest;
#[cfg(all(feature = "old-formats", feature = "runtime_feagi_design_server"))]
mod refusals_over_rest;
#[cfg(feature = "std")]
mod trainer_live_genomes;
