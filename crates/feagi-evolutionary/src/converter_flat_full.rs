// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
**COMPLETE** flat genome format (2.0) to hierarchical format converter.

This is the full implementation with:
- ALL property mappings (40+ properties)
- Complete dstmap (cortical_mapping_dst) parsing
- 2D coordinates support
- All neural parameters
- Memory-specific properties

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::{EvoError, EvoResult};
use feagi_structures::genomic::cortical_area::{CoreCorticalType, PSP_UNIFORM_DISTRIBUTION_KEY};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use tracing::warn;

/// Complete genome_2_to_1 property mapping
const PROPERTY_MAPPINGS: &[(&str, &str)] = &[
    ("_n_cnt-i", "per_voxel_neuron_cnt"),
    ("gd_vis-b", "visualization"),
    ("__name-t", "cortical_name"),
    ("rcordx-i", "relative_coordinate"),
    ("rcordy-i", "relative_coordinate"),
    ("rcordz-i", "relative_coordinate"),
    ("2dcorx-i", "2d_coordinate"),
    ("2dcory-i", "2d_coordinate"),
    ("___bbx-i", "block_boundaries"),
    ("___bby-i", "block_boundaries"),
    ("___bbz-i", "block_boundaries"),
    ("__rand-b", "location_generation_type"),
    ("synatt-f", "synapse_attractivity"),
    ("pstcr_-f", "postsynaptic_current"),
    ("pstcrm-f", "postsynaptic_current_max"),
    ("fire_t-f", "firing_threshold"),
    ("ftincx-f", "firing_threshold_increment_x"),
    ("ftincy-f", "firing_threshold_increment_y"),
    ("ftincz-f", "firing_threshold_increment_z"),
    ("fthlim-f", "firing_threshold_limit"),
    ("refrac-i", "refractory_period"),
    ("leak_c-f", "leak_coefficient"),
    ("leak_v-f", "leak_variability"),
    ("leak_k-f", "neuron_constant_leak"),
    ("c_fr_c-i", "consecutive_fire_cnt_max"),
    ("snooze-f", "snooze_length"),
    ("_group-t", "group_id"),
    ("subgrp-t", "sub_group_id"),
    // Also map _group to cortical_group for classification (needed by neuroembryogenesis)
    ("_group-t", "cortical_group"),
    ("dstmap-d", "cortical_mapping_dst"),
    ("hmlk-d", "rate_modulated_leak"),
    ("de_gen-f", "degeneration"),
    ("pspuni-b", PSP_UNIFORM_DISTRIBUTION_KEY),
    ("mp_acc-b", "mp_charge_accumulation"),
    ("mp_psp-b", "mp_driven_psp"),
    ("memory-b", "is_mem_type"),
    ("mem__t-i", "longterm_mem_threshold"),
    ("mem_gr-i", "lifespan_growth_rate"),
    ("mem_ls-i", "init_lifespan"),
    ("tmpdpt-i", "temporal_depth"),
    ("mplrn-b", "mp_learning_enabled"),
    ("mpchg-t", "mp_change_mode"),
    ("mpdlq-f", "mp_delta_quantization"),
    ("mprtq-f", "mp_ratio_quantization"),
    ("mnwin-i", "min_window_activity"),
    ("scnsk-f", "scan_skip_density"),
    ("memcap-i", "memory_neuron_cap"),
    ("ltmevc-t", "ltm_eviction"),
    ("rplytr-t", "replay_trigger"),
    ("capmxb-i", "capture_max_bursts"),
    ("excite-f", "neuron_excitability"),
    ("devcnt-i", "dev_count"),
    ("twinrf-t", "memory_twin_of"),
    ("brsten-b", "burst_engine_active"),
    ("spktrn-b", "spike_train"),
    ("modls-d", "modulators"),
    ("snhold-b", "sensory_hold_last_frame"),
];

/// Build property mapping lookup table
fn build_property_map() -> HashMap<String, String> {
    PROPERTY_MAPPINGS
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Template for hierarchical genome area
fn create_area_template() -> serde_json::Map<String, Value> {
    let mut template = serde_json::Map::new();

    // Default values
    template.insert("cortical_name".to_string(), json!(""));
    template.insert("group_id".to_string(), json!("CUSTOM"));
    template.insert("block_boundaries".to_string(), json!([1, 1, 1]));
    template.insert("relative_coordinate".to_string(), json!([0, 0, 0]));
    template.insert("2d_coordinate".to_string(), json!([0, 0]));
    template.insert("cortical_mapping_dst".to_string(), json!({}));
    template.insert("location_generation_type".to_string(), json!("sequential"));
    template.insert("per_voxel_neuron_cnt".to_string(), json!(1));
    template.insert("visualization".to_string(), json!(true));

    // Neural parameters with defaults
    template.insert("firing_threshold".to_string(), json!(1.0));
    template.insert("refractory_period".to_string(), json!(0));
    template.insert("leak_coefficient".to_string(), json!(0.0));
    template.insert("neuron_excitability".to_string(), json!(1.0));
    template.insert("postsynaptic_current".to_string(), json!(1.0));

    template
}

/// Convert flat genome (2.0) to hierarchical format - COMPLETE implementation
pub fn convert_flat_to_hierarchical_full(flat_genome: &Value) -> EvoResult<Value> {
    let flat_blueprint = if let Some(bp) = flat_genome.get("blueprint") {
        bp.as_object().ok_or_else(|| {
            EvoError::InvalidGenome("Flat genome blueprint must be an object".to_string())
        })?
    } else {
        return Err(EvoError::InvalidGenome(
            "Flat genome missing blueprint section".to_string(),
        ));
    };

    // Build property mapping
    let property_map = build_property_map();

    // Extract cortical areas
    let cortical_areas = extract_cortical_areas(flat_blueprint)?;

    // Load visualization_voxel_granularity overrides (if present)
    let visualization_overrides: HashMap<String, Value> =
        if let Some(overrides_obj) = flat_genome.get("visualization_voxel_granularity_overrides") {
            if let Some(overrides_map) = overrides_obj.as_object() {
                overrides_map
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            } else {
                HashMap::new()
            }
        } else {
            HashMap::new()
        };

    // Build hierarchical blueprint
    let mut hierarchical_blueprint = serde_json::Map::new();

    for cortical_id in &cortical_areas {
        let mut area_data = create_area_template();

        // Process all flat keys for this cortical area
        process_area_properties(cortical_id, flat_blueprint, &property_map, &mut area_data)?;
        apply_power_area_defaults(cortical_id, flat_blueprint, &mut area_data);

        // Apply visualization_voxel_granularity override if present
        if let Some(override_value) = visualization_overrides.get(cortical_id) {
            if let Some(properties) = area_data.get_mut("properties") {
                if let Some(properties_obj) = properties.as_object_mut() {
                    properties_obj.insert(
                        "visualization_voxel_granularity".to_string(),
                        override_value.clone(),
                    );
                }
            }
        }

        hierarchical_blueprint.insert(cortical_id.clone(), Value::Object(area_data));
    }

    // Build complete hierarchical genome
    let mut hierarchical = serde_json::Map::new();
    hierarchical.insert(
        "blueprint".to_string(),
        Value::Object(hierarchical_blueprint),
    );

    // Copy other sections
    if let Some(morphologies) = flat_genome.get("neuron_morphologies") {
        hierarchical.insert("neuron_morphologies".to_string(), morphologies.clone());
    }
    if let Some(modulators) = flat_genome.get("modulators") {
        hierarchical.insert("modulators".to_string(), modulators.clone());
    }

    if let Some(physiology) = flat_genome.get("physiology") {
        hierarchical.insert("physiology".to_string(), physiology.clone());
    } else {
        hierarchical.insert("physiology".to_string(), json!({}));
    }

    if let Some(stats) = flat_genome.get("stats") {
        hierarchical.insert("stats".to_string(), stats.clone());
    }

    if let Some(signatures) = flat_genome.get("signatures") {
        hierarchical.insert("signatures".to_string(), signatures.clone());
    }

    // Copy metadata. `genome_schema_version` must survive so the chain starts at the
    // stamped version instead of re-running migrators on an already-migrated genome.
    for field in &[
        "genome_id",
        "genome_title",
        "version",
        "genome_schema_version",
        "timestamp",
    ] {
        if let Some(value) = flat_genome.get(field) {
            hierarchical.insert(field.to_string(), value.clone());
        }
    }

    // Preserve brain_regions from flat v3 exports (RuntimeGenome save). Previously this was always
    // `{}`, which dropped region IO designations and membership when loading flat blueprints.
    if let Some(br) = flat_genome.get("brain_regions") {
        hierarchical.insert("brain_regions".to_string(), br.clone());
    } else {
        hierarchical.insert("brain_regions".to_string(), json!({}));
    }

    if let Some(root) = flat_genome.get("brain_regions_root") {
        hierarchical.insert("brain_regions_root".to_string(), root.clone());
    }
    if let Some(classifiers) = flat_genome.get("classifiers") {
        hierarchical.insert("classifiers".to_string(), classifiers.clone());
    } else {
        hierarchical.insert("classifiers".to_string(), json!({}));
    }
    if let Some(history) = flat_genome.get("change_history") {
        hierarchical.insert("change_history".to_string(), history.clone());
    }

    Ok(Value::Object(hierarchical))
}

/// Extract cortical area IDs from flat keys
fn extract_cortical_areas(
    flat_blueprint: &serde_json::Map<String, Value>,
) -> EvoResult<HashSet<String>> {
    let mut areas = HashSet::new();

    for key in flat_blueprint.keys() {
        if let Some(cortical_id) = parse_cortical_id(key) {
            areas.insert(cortical_id);
        }
    }

    Ok(areas)
}

/// True for canonical and legacy Power cortical IDs used in default genomes.
fn is_power_cortical_id(cortical_id: &str) -> bool {
    matches!(cortical_id, "_power" | "___pwr" | "___power" | "___pwr__")
        || cortical_id == CoreCorticalType::Power.to_cortical_id().as_base_64()
}

/// Whether the flat blueprint already defines `suffix` for `cortical_id`.
fn area_has_flat_suffix(
    flat_blueprint: &serde_json::Map<String, Value>,
    cortical_id: &str,
    suffix: &str,
) -> bool {
    let prefix = format!("_____10c-{}-", cortical_id);
    flat_blueprint
        .keys()
        .any(|key| key.starts_with(&prefix) && key.ends_with(suffix))
}

/// Power defaults: no synapse degeneration. (An absent `pspuni-b` leaves the property absent, and
/// the area type's default applies: see `default_psp_uniform_distribution`.)
fn apply_power_area_defaults(
    cortical_id: &str,
    flat_blueprint: &serde_json::Map<String, Value>,
    area_data: &mut serde_json::Map<String, Value>,
) {
    if !is_power_cortical_id(cortical_id) {
        return;
    }
    if !area_has_flat_suffix(flat_blueprint, cortical_id, "de_gen-f") {
        area_data.insert("degeneration".to_string(), json!(0.0));
    }
}

/// Parse cortical ID from flat key: "_____10c-AREA1-cx-property-type"
fn parse_cortical_id(key: &str) -> Option<String> {
    if !key.starts_with("_____10c-") {
        return None;
    }

    let parts: Vec<&str> = key.split('-').collect();
    if parts.len() >= 2 {
        Some(parts[1].to_string())
    } else {
        None
    }
}

/// Process all properties for a cortical area
fn process_area_properties(
    cortical_id: &str,
    flat_blueprint: &serde_json::Map<String, Value>,
    property_map: &HashMap<String, String>,
    area_data: &mut serde_json::Map<String, Value>,
) -> EvoResult<()> {
    for (flat_key, flat_value) in flat_blueprint.iter() {
        // Check if this key belongs to our cortical area
        if let Some(key_area_id) = parse_cortical_id(flat_key) {
            if key_area_id != cortical_id {
                continue;
            }

            // Extract property suffix (everything after cortical_id)
            let parts: Vec<&str> = flat_key.split('-').collect();
            if parts.len() < 3 {
                continue;
            }

            // Join parts after cortical_id: "cx-__name-t" or "nx-fire_t-f"
            let exon = parts[2..].join("-");
            let exon_without_prefix = if parts.len() > 3 {
                parts[3..].join("-")
            } else {
                exon.clone()
            };

            // Try both full and without-prefix lookup
            let lookup_key = if property_map.contains_key(&exon) {
                &exon
            } else if property_map.contains_key(&exon_without_prefix) {
                &exon_without_prefix
            } else {
                continue;
            };

            let hierarchical_prop = &property_map[lookup_key];

            // Handle special cases
            match hierarchical_prop.as_str() {
                "cortical_name" => {
                    area_data.insert(hierarchical_prop.clone(), flat_value.clone());
                }

                "location_generation_type" => {
                    let value = if flat_value.as_bool().unwrap_or(false) {
                        "random"
                    } else {
                        "sequential"
                    };
                    area_data.insert(hierarchical_prop.clone(), json!(value));
                }

                "cortical_mapping_dst" => {
                    process_dstmap(flat_value, area_data)?;
                }

                "block_boundaries" | "relative_coordinate" | "2d_coordinate" => {
                    process_coordinate_property(
                        flat_key,
                        flat_value,
                        hierarchical_prop,
                        area_data,
                    )?;
                }

                _ => {
                    // Regular property - direct copy
                    area_data.insert(hierarchical_prop.clone(), flat_value.clone());
                }
            }
        }
    }

    Ok(())
}

/// Process coordinate properties (block_boundaries, relative_coordinate, 2d_coordinate)
fn process_coordinate_property(
    flat_key: &str,
    flat_value: &Value,
    prop_name: &str,
    area_data: &mut serde_json::Map<String, Value>,
) -> EvoResult<()> {
    // Deterministic coordinate "jitter" for legacy flat genomes:
    // If a 2D coordinate field is null, we assign a stable, per-cortical-id offset so
    // multiple areas don't overlap at (0,0). This is NOT random (Rust/RTOS compatible).
    const NULL_2D_JITTER_SPREAD: i32 = 30;

    // Extract axis from key (last character before type specifier)
    let axis_char = flat_key.chars().rev().nth(2).unwrap_or('x');

    let index = match axis_char {
        'x' => 0,
        'y' => 1,
        'z' => 2,
        _ => return Ok(()),
    };

    // Ensure array exists
    if !area_data.contains_key(prop_name) {
        let default_array = if prop_name == "2d_coordinate" {
            json!([0, 0])
        } else {
            json!([0, 0, 0])
        };
        area_data.insert(prop_name.to_string(), default_array);
    }

    // Legacy flat genomes sometimes encode coordinates as null.
    // For 2D coordinates, we apply deterministic jitter; otherwise, keep default 0.
    if flat_value.is_null() {
        // Try to extract cortical_id from "_____10c-<cortical_id>-..."
        let cortical_id = flat_key.split('-').nth(1).unwrap_or("<unknown>");

        if prop_name == "2d_coordinate" {
            // Stable FNV-1a 32-bit hash (no RandomState).
            let mut h: u32 = 2166136261;
            for b in cortical_id.as_bytes() {
                h ^= *b as u32;
                h = h.wrapping_mul(16777619);
            }

            // Map hash bits to [-spread, +spread]
            let spread = NULL_2D_JITTER_SPREAD.max(0);
            let jitter = if spread == 0 {
                0
            } else {
                let span = (spread * 2 + 1) as u32;
                let raw = if index == 0 { h } else { h.rotate_left(16) };
                (raw % span) as i32 - spread
            };

            // Ensure array exists then set jittered value for the axis.
            if let Some(arr) = area_data.get_mut(prop_name).and_then(|v| v.as_array_mut()) {
                if index < arr.len() {
                    arr[index] = json!(jitter);
                }
            }

            tracing::warn!(
                target: "feagi-evo",
                "⚠️ [GENOME-LOAD] Null 2D coordinate '{}' for cortical_id='{}' axis={} -> jitter={}",
                flat_key,
                cortical_id,
                axis_char,
                jitter
            );
            return Ok(());
        }

        tracing::warn!(
            target: "feagi-evo",
            "⚠️ [GENOME-LOAD] Null coordinate value for key '{}' ({} axis={}); defaulting to 0",
            flat_key,
            prop_name,
            axis_char
        );
        return Ok(());
    }

    // Update the specific index
    if let Some(arr) = area_data.get_mut(prop_name).and_then(|v| v.as_array_mut()) {
        if index < arr.len() {
            arr[index] = flat_value.clone();
        }
    }

    // Also create dict format for coordinates
    if prop_name == "block_boundaries" {
        if !area_data.contains_key("cortical_dimensions") {
            area_data.insert("cortical_dimensions".to_string(), json!({}));
        }
        if let Some(dims) = area_data
            .get_mut("cortical_dimensions")
            .and_then(|v| v.as_object_mut())
        {
            let dim_name = match index {
                0 => "width",
                1 => "height",
                2 => "depth",
                _ => return Ok(()),
            };
            dims.insert(dim_name.to_string(), flat_value.clone());
        }
    } else if prop_name == "relative_coordinate" {
        if !area_data.contains_key("coordinates_3d") {
            area_data.insert("coordinates_3d".to_string(), json!({}));
        }
        if let Some(coords) = area_data
            .get_mut("coordinates_3d")
            .and_then(|v| v.as_object_mut())
        {
            let coord_name = match index {
                0 => "x",
                1 => "y",
                2 => "z",
                _ => return Ok(()),
            };
            coords.insert(coord_name.to_string(), flat_value.clone());
        }
    }

    Ok(())
}

/// Bring one object-form dstmap rule to the canonical shape, or say why it cannot be.
///
/// Rules reach the genome from several writers. Some use the short name `psc_multiplier` for
/// `postSynapticCurrent_multiplier`, and some omit `plasticity_flag`. The burst engine reads
/// the long name and defaults a missing multiplier to 1, so such a rule works live; a loader
/// that required the long name dropped it on the next save or load. This one repairs the
/// aliases and defaults (multiplier 1, plasticity off, the values the runtime already uses)
/// and rejects only what cannot be repaired: no `morphology_id`, a conflicting pair of
/// multiplier keys, or a non-boolean `plasticity_flag`. Plasticity parameters are checked
/// separately by `require_plasticity_params`, because a mapping update may inherit them.
///
/// Returns `true` when the rule was changed.
pub fn normalize_dstmap_rule_object(
    rule: &mut serde_json::Map<String, Value>,
) -> Result<bool, String> {
    let mut changed = false;
    let morphology_ok = rule
        .get("morphology_id")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty());
    if !morphology_ok {
        return Err("morphology_id must be a non-empty string".to_string());
    }

    if let Some(short) = rule.remove("psc_multiplier") {
        changed = true;
        match rule.get("postSynapticCurrent_multiplier") {
            Some(long) if long != &short => {
                return Err(format!(
                    "psc_multiplier ({}) and postSynapticCurrent_multiplier ({}) disagree",
                    short, long
                ));
            }
            Some(_) => {}
            None => {
                rule.insert("postSynapticCurrent_multiplier".to_string(), short);
            }
        }
    }
    if !rule.contains_key("postSynapticCurrent_multiplier") {
        rule.insert("postSynapticCurrent_multiplier".to_string(), json!(1.0));
        changed = true;
    }
    match rule.get("plasticity_flag") {
        Some(v) if v.is_boolean() => {}
        Some(v) => return Err(format!("plasticity_flag must be a boolean, got {}", v)),
        None => {
            rule.insert("plasticity_flag".to_string(), json!(false));
            changed = true;
        }
    }

    if changed {
        warn!(
            target: "feagi-evo",
            "dstmap rule {:?} normalized (psc_multiplier alias or missing defaults filled)",
            rule.get("morphology_id")
        );
    }
    Ok(changed)
}

/// A plastic rule (plasticity_flag true) needs the full plasticity parameter set.
pub fn require_plasticity_params(rule: &serde_json::Map<String, Value>) -> Result<(), String> {
    if rule.get("plasticity_flag").and_then(|v| v.as_bool()) == Some(true) {
        let missing: Vec<&str> = [
            "plasticity_constant",
            "ltp_multiplier",
            "ltd_multiplier",
            "plasticity_window",
        ]
        .into_iter()
        .filter(|k| !rule.contains_key(*k))
        .collect();
        if !missing.is_empty() {
            return Err(format!("plastic rule is missing keys {:?}", missing));
        }
    }
    Ok(())
}

/// Process destination mapping (dstmap) - COMPLETE implementation
fn process_dstmap(
    dstmap_value: &Value,
    area_data: &mut serde_json::Map<String, Value>,
) -> EvoResult<()> {
    let dstmap_obj = match dstmap_value.as_object() {
        Some(obj) => obj,
        None => return Ok(()), // Skip if not an object
    };

    let mut hierarchical_dstmap = serde_json::Map::new();

    for (destination_area, rules) in dstmap_obj {
        let rules_array = rules.as_array().ok_or_else(|| {
            EvoError::InvalidGenome(format!(
                "dstmap rules for destination {} must be an array, got {}",
                destination_area, rules
            ))
        })?;

        let mut converted_rules = Vec::new();

        for rule in rules_array {
            // Support BOTH representations:
            // - Array format (legacy flat): ["projector", 1, 1.0, false, ...]
            // - Object format (already hierarchical-like): {"morphology_id": "...", ...}
            if let Some(rule_obj) = rule.as_object() {
                // Never drop a rule: repair the known aliases and defaults, or fail the
                // conversion with the destination named. A dropped rule disappears from the
                // brain on the next save or load without any other sign.
                let mut rule_obj = rule_obj.clone();
                normalize_dstmap_rule_object(&mut rule_obj)
                    .and_then(|_| require_plasticity_params(&rule_obj))
                    .map_err(|reason| {
                        EvoError::InvalidGenome(format!(
                            "dstmap rule for destination {}: {}",
                            destination_area, reason
                        ))
                    })?;
                converted_rules.push(Value::Object(rule_obj));
                continue;
            }

            let rule_array = rule.as_array().ok_or_else(|| {
                EvoError::InvalidGenome(format!(
                    "dstmap rule for destination {} must be an object or an array, got {}",
                    destination_area, rule
                ))
            })?;

            // Validate minimum required elements
            if rule_array.len() < 4 {
                return Err(EvoError::InvalidGenome(format!(
                    "dstmap rule for destination {} needs at least 4 elements, got {:?}",
                    destination_area, rule_array
                )));
            }

            // Parse rule (flat array format):
            // [morphology_id, morphology_scalar, psc_multiplier, plasticity_flag,
            //  plasticity_constant, ltp_multiplier, ltd_multiplier, plasticity_window,
            //  synaptic_delay_bursts]
            //
            // Backward compatibility: 4-element legacy format is extended with defaults
            // (plasticity_constant=0, ltp_multiplier=0, ltd_multiplier=0, plasticity_window=0,
            //  synaptic_delay_bursts=1).
            let plasticity_constant = rule_array
                .get(4)
                .cloned()
                .unwrap_or(serde_json::Value::Number(serde_json::Number::from(0)));
            let ltp_multiplier = rule_array
                .get(5)
                .cloned()
                .unwrap_or(serde_json::Value::Number(serde_json::Number::from(0)));
            let ltd_multiplier = rule_array
                .get(6)
                .cloned()
                .unwrap_or(serde_json::Value::Number(serde_json::Number::from(0)));
            let plasticity_window = rule_array
                .get(7)
                .cloned()
                .unwrap_or(serde_json::Value::Number(serde_json::Number::from(0)));
            let synaptic_delay_bursts = rule_array
                .get(8)
                .cloned()
                .unwrap_or(serde_json::Value::Number(serde_json::Number::from(1)));

            let mut rule_dict = serde_json::Map::new();

            rule_dict.insert("morphology_id".to_string(), rule_array[0].clone());
            rule_dict.insert("morphology_scalar".to_string(), rule_array[1].clone());
            rule_dict.insert(
                "postSynapticCurrent_multiplier".to_string(),
                rule_array[2].clone(),
            );
            rule_dict.insert("plasticity_flag".to_string(), rule_array[3].clone());
            rule_dict.insert("plasticity_constant".to_string(), plasticity_constant);
            rule_dict.insert("ltp_multiplier".to_string(), ltp_multiplier);
            rule_dict.insert("ltd_multiplier".to_string(), ltd_multiplier);
            rule_dict.insert("plasticity_window".to_string(), plasticity_window);
            rule_dict.insert("synaptic_delay_bursts".to_string(), synaptic_delay_bursts);

            converted_rules.push(Value::Object(rule_dict));
        }

        // Avoid populating cortical_mapping_dst with empty per-destination arrays:
        // an empty array is semantically "no mapping rules", and downstream code
        // treats presence of the destination key as "has mappings".
        if !converted_rules.is_empty() {
            hierarchical_dstmap.insert(destination_area.clone(), Value::Array(converted_rules));
        }
    }

    area_data.insert(
        "cortical_mapping_dst".to_string(),
        Value::Object(hierarchical_dstmap),
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_property_map_completeness() {
        let map = build_property_map();
        let unique_flat_keys: HashSet<&str> = PROPERTY_MAPPINGS
            .iter()
            .map(|(flat_key, _)| *flat_key)
            .collect();
        assert_eq!(
            map.len(),
            unique_flat_keys.len(),
            "lookup table size must match unique flat keys (duplicate flat keys keep last hierarchical target)"
        );
        assert!(map.contains_key("__name-t"));
        assert!(map.contains_key("dstmap-d"));
        assert!(map.contains_key("fire_t-f"));
        assert!(map.contains_key("twinrf-t"));
    }

    #[test]
    fn dstmap_rule_with_short_psc_key_is_kept_not_dropped() {
        // A rule written with `psc_multiplier` and no `plasticity_flag` used to be dropped here.
        let dstmap_flat = json!({
            "dest_area": [
                {"morphology_id": "m_a", "morphology_scalar": 1, "psc_multiplier": 0.5},
                {"morphology_id": "m_b", "morphology_scalar": [1, 1, 1],
                 "postSynapticCurrent_multiplier": 2, "plasticity_flag": false}
            ]
        });
        let mut area_data = serde_json::Map::new();
        process_dstmap(&dstmap_flat, &mut area_data).unwrap();
        let rules = area_data["cortical_mapping_dst"]["dest_area"]
            .as_array()
            .unwrap();
        assert_eq!(rules.len(), 2, "no rule may be dropped");
        assert_eq!(rules[0]["postSynapticCurrent_multiplier"], 0.5);
        assert!(rules[0].get("psc_multiplier").is_none());
        assert_eq!(rules[0]["plasticity_flag"], false);
        assert_eq!(rules[1]["postSynapticCurrent_multiplier"], 2);
    }

    #[test]
    fn dstmap_rule_that_cannot_be_repaired_fails_loudly() {
        for bad in [
            json!({"morphology_scalar": 1}),
            json!({"morphology_id": "m", "psc_multiplier": 1,
                   "postSynapticCurrent_multiplier": 2}),
            json!({"morphology_id": "m", "plasticity_flag": true}),
            json!(7),
        ] {
            let dstmap_flat = json!({"dest_area": [bad.clone()]});
            let mut area_data = serde_json::Map::new();
            let err = process_dstmap(&dstmap_flat, &mut area_data)
                .expect_err(&format!("rule {bad} must be rejected, not skipped"));
            assert!(err.to_string().contains("dest_area"), "{err}");
        }
    }

    #[test]
    fn test_dstmap_parsing() {
        let dstmap_flat = json!({
            "dest_area": [
                ["block_to_block", 1, 1.0, true, 1, 1, 1, 4, 3],
                ["projector", 2, 0.5, false, 1, 1, 1, 1, 5]
            ]
        });

        let mut area_data = serde_json::Map::new();
        process_dstmap(&dstmap_flat, &mut area_data).unwrap();

        let dstmap = area_data.get("cortical_mapping_dst").unwrap();
        let dest_rules = dstmap.get("dest_area").unwrap().as_array().unwrap();

        assert_eq!(dest_rules.len(), 2);
        assert_eq!(dest_rules[0]["morphology_id"], "block_to_block");
        assert_eq!(dest_rules[0]["plasticity_constant"], 1);
        assert_eq!(dest_rules[0]["plasticity_window"], 4);
        assert_eq!(dest_rules[0]["synaptic_delay_bursts"], 3);
        assert_eq!(dest_rules[1]["morphology_id"], "projector");
        assert_eq!(dest_rules[1]["plasticity_constant"], 1);
        assert_eq!(dest_rules[1]["plasticity_window"], 1);
        assert_eq!(dest_rules[1]["synaptic_delay_bursts"], 5);
    }

    #[test]
    fn test_dstmap_parsing_legacy_4_element_backward_compat() {
        // Legacy 4-element format: [morphology_id, morphology_scalar, psc_multiplier, plasticity_flag]
        let dstmap_flat = json!({
            "dest_area": [
                ["motor_backward", [1, 1, 1], 1, false],
                ["block_to_block", [1, 1, 1], 1, false]
            ]
        });

        let mut area_data = serde_json::Map::new();
        process_dstmap(&dstmap_flat, &mut area_data).unwrap();

        let dstmap = area_data.get("cortical_mapping_dst").unwrap();
        let dest_rules = dstmap.get("dest_area").unwrap().as_array().unwrap();

        assert_eq!(dest_rules.len(), 2);
        assert_eq!(dest_rules[0]["morphology_id"], "motor_backward");
        assert_eq!(dest_rules[0]["plasticity_flag"], false);
        assert_eq!(dest_rules[0]["plasticity_constant"], 0);
        assert_eq!(dest_rules[0]["ltp_multiplier"], 0);
        assert_eq!(dest_rules[0]["ltd_multiplier"], 0);
        assert_eq!(dest_rules[0]["plasticity_window"], 0);
        assert_eq!(dest_rules[0]["synaptic_delay_bursts"], 1);
        assert_eq!(dest_rules[1]["synaptic_delay_bursts"], 1);
    }

    #[test]
    fn test_dstmap_parsing_object_rules_passthrough() {
        let dstmap_flat = json!({
            "dest_area": [
                {
                    "morphology_id": "projector",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }
            ]
        });

        let mut area_data = serde_json::Map::new();
        process_dstmap(&dstmap_flat, &mut area_data).unwrap();

        let dstmap = area_data.get("cortical_mapping_dst").unwrap();
        let dest_rules = dstmap.get("dest_area").unwrap().as_array().unwrap();

        assert_eq!(dest_rules.len(), 1);
        assert_eq!(dest_rules[0]["morphology_id"], "projector");
        assert_eq!(dest_rules[0]["postSynapticCurrent_multiplier"], 1);
        assert_eq!(dest_rules[0]["plasticity_flag"], false);
    }

    #[test]
    fn test_null_coordinates_default_to_zero() {
        // Flat genomes may contain null for some coordinate fields.
        // Converter must treat null as missing. For 2D coordinates it applies deterministic jitter,
        // and for other coordinate types it keeps deterministic 0 defaults (not propagate null).
        let flat = json!({
            "version": "2.0",
            "blueprint": {
                "_____10c-CIStra-cx-2dcorx-i": null,
                "_____10c-CIStra-cx-2dcory-i": null,
                "_____10c-CIStra-cx-rcordx-i": 10,
                "_____10c-CIStra-cx-rcordy-i": null,
                "_____10c-CIStra-cx-rcordz-i": -20,
                "_____10c-CIStra-cx-___bbx-i": 1,
                "_____10c-CIStra-cx-___bby-i": 1,
                "_____10c-CIStra-cx-___bbz-i": 1,
                "_____10c-CIStra-cx-__name-t": "train_forward"
            },
            "brain_regions": null,
            "neuron_morphologies": {},
            "physiology": {}
        });

        let hierarchical = convert_flat_to_hierarchical_full(&flat).unwrap();
        let blueprint = hierarchical
            .get("blueprint")
            .and_then(|v| v.as_object())
            .unwrap();
        let area = blueprint.get("CIStra").and_then(|v| v.as_object()).unwrap();

        // 2D null coords are jittered deterministically (not necessarily 0,0) but must be integers.
        let coords_2d = area.get("2d_coordinate").unwrap().as_array().unwrap();
        assert_eq!(coords_2d.len(), 2);
        assert!(coords_2d[0].as_i64().is_some());
        assert!(coords_2d[1].as_i64().is_some());
        assert_eq!(
            area.get("relative_coordinate").unwrap(),
            &json!([10, 0, -20])
        );
    }

    #[test]
    fn test_power_defaults_when_flat_keys_omitted() {
        let flat = json!({
            "version": "2.0",
            "blueprint": {
                "_____10c-_power-cx-__name-t": "Brain_Power",
                "_____10c-_power-cx-___bbx-i": 1,
                "_____10c-_power-cx-___bby-i": 1,
                "_____10c-_power-cx-___bbz-i": 1
            },
            "neuron_morphologies": {},
            "physiology": {}
        });

        let hierarchical = convert_flat_to_hierarchical_full(&flat).unwrap();
        let area = hierarchical
            .get("blueprint")
            .and_then(|v| v.as_object())
            .and_then(|bp| bp.get("_power"))
            .and_then(|v| v.as_object())
            .unwrap();

        assert_eq!(area.get("degeneration").unwrap(), &json!(0.0));
        // An absent `pspuni-b` leaves the property absent; the type default (true for Power)
        // applies at runtime.
        assert!(area.get(PSP_UNIFORM_DISTRIBUTION_KEY).is_none());
        assert!(
            feagi_structures::genomic::cortical_area::default_psp_uniform_distribution(
                &feagi_structures::genomic::cortical_area::CorticalAreaType::Core(
                    CoreCorticalType::Power
                )
            )
        );
    }

    #[test]
    fn test_explicit_pspuni_values_load_for_power_and_custom_areas() {
        for (id, value) in [
            ("_power", false),
            ("_power", true),
            ("cpspexp1", false),
            ("cpspexp1", true),
        ] {
            let flat = json!({
                "version": "2.0",
                "blueprint": {
                    format!("_____10c-{id}-cx-__name-t"): "n",
                    format!("_____10c-{id}-cx-___bbx-i"): 1,
                    format!("_____10c-{id}-cx-___bby-i"): 1,
                    format!("_____10c-{id}-cx-___bbz-i"): 1,
                    format!("_____10c-{id}-cx-pspuni-b"): value
                },
                "neuron_morphologies": {},
                "physiology": {}
            });
            let hierarchical = convert_flat_to_hierarchical_full(&flat).unwrap();
            let area = hierarchical["blueprint"][id].as_object().unwrap();
            assert_eq!(
                area.get(PSP_UNIFORM_DISTRIBUTION_KEY).unwrap(),
                &json!(value),
                "{id}"
            );
        }
    }

    #[test]
    fn test_genome_schema_version_is_carried_to_hierarchical() {
        let flat = json!({
            "version": "2.0",
            "genome_schema_version": 7,
            "blueprint": {
                "_____10c-_power-cx-__name-t": "Brain_Power",
                "_____10c-_power-cx-___bbx-i": 1,
                "_____10c-_power-cx-___bby-i": 1,
                "_____10c-_power-cx-___bbz-i": 1
            },
            "neuron_morphologies": {},
            "physiology": {}
        });

        let hierarchical = convert_flat_to_hierarchical_full(&flat).unwrap();
        assert_eq!(hierarchical.get("genome_schema_version"), Some(&json!(7)));
    }
}
