// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Genome validation for FEAGI.

Validates genome structure, morphologies, parameters, and constraints.
Provides clear error messages for debugging.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::{MorphologyParameters, RuntimeGenome};
// CorticalID is used in function signatures but may appear unused in some contexts
#[allow(unused_imports)]
use feagi_structures::genomic::cortical_area::CorticalID;
use serde_json::Value;
use std::collections::HashSet;
use std::str::FromStr;

/// Validation result
#[derive(Debug, Clone)]
pub struct ValidationResult {
    /// Whether the genome is valid
    pub valid: bool,
    /// List of errors (blocking issues)
    pub errors: Vec<String>,
    /// List of warnings (non-blocking issues)
    pub warnings: Vec<String>,
}

impl ValidationResult {
    /// Create a new valid result
    pub fn new() -> Self {
        Self {
            valid: true,
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Add an error
    pub fn add_error(&mut self, error: String) {
        self.valid = false;
        self.errors.push(error);
    }

    /// Add a warning
    pub fn add_warning(&mut self, warning: String) {
        self.warnings.push(warning);
    }

    /// Merge another validation result into this one
    pub fn merge(&mut self, other: ValidationResult) {
        if !other.valid {
            self.valid = false;
        }
        self.errors.extend(other.errors);
        self.warnings.extend(other.warnings);
    }
}

impl Default for ValidationResult {
    fn default() -> Self {
        Self::new()
    }
}

/// Validate a RuntimeGenome
pub fn validate_genome(genome: &RuntimeGenome) -> ValidationResult {
    let mut result = ValidationResult::new();

    // Validate metadata
    validate_metadata(genome, &mut result);

    // Validate cortical areas
    validate_cortical_areas(genome, &mut result);

    // Validate morphologies
    validate_morphologies(genome, &mut result);

    // Validate physiology
    validate_physiology(genome, &mut result);

    // Cross-validate (e.g., check references between sections)
    cross_validate(genome, &mut result);

    // Warn about memory.capture without a replay loop
    validate_memory_capture_loops(genome, &mut result);

    // Board model: mappings that cross a region edge outside its ports (warnings only)
    lint_region_boundary_crossings(genome, &mut result);

    result
}

/// Most boundary warnings listed individually; the rest are summarised in one line.
const MAX_BOUNDARY_WARNINGS: usize = 20;

/// Warn about every mapping that crosses a brain region edge without going through that
/// region's ports (the board model). Never an error: loading a genome never fails on this.
///
/// A region's input/output ports are the areas it holds and lists in `designated_inputs` /
/// `designated_outputs`, plus ports exported by a direct child (a non-member entry that a direct
/// child has as a port on the same side). Every mapping that carries rules is classified, memory
/// twin edges included.
fn lint_region_boundary_crossings(genome: &RuntimeGenome, result: &mut ValidationResult) {
    use std::collections::{HashMap, HashSet};

    let parent_of: HashMap<&str, &str> = genome
        .brain_regions
        .iter()
        .filter_map(|(id, r)| {
            r.properties
                .get("parent_region_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|p| !p.is_empty() && genome.brain_regions.contains_key(*p))
                .map(|p| (id.as_str(), p))
        })
        .collect();
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for (child, parent) in &parent_of {
        children.entry(parent).or_default().push(child);
    }
    let mut area_region: HashMap<String, &str> = HashMap::new();
    let mut region_ids: Vec<&str> = genome.brain_regions.keys().map(String::as_str).collect();
    region_ids.sort_unstable();
    for rid in &region_ids {
        for area in &genome.brain_regions[*rid].cortical_areas {
            area_region.entry(area.as_base_64()).or_insert(rid);
        }
    }

    type Ports = (HashSet<String>, HashSet<String>);
    fn ports_of<'a>(
        rid: &'a str,
        genome: &RuntimeGenome,
        children: &HashMap<&'a str, Vec<&'a str>>,
        cache: &mut HashMap<&'a str, Ports>,
    ) {
        if cache.contains_key(rid) {
            return;
        }
        // Placeholder first: a malformed genome with a parent cycle must not recurse forever.
        cache.insert(rid, (HashSet::new(), HashSet::new()));
        let kids: Vec<&str> = children.get(rid).cloned().unwrap_or_default();
        for kid in &kids {
            ports_of(kid, genome, children, cache);
        }
        let region = &genome.brain_regions[rid];
        let list = |key: &str| -> Vec<String> {
            region
                .properties
                .get(key)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        let members: HashSet<String> = region
            .cortical_areas
            .iter()
            .map(|a| a.as_base_64())
            .collect();
        let resolve = |ids: Vec<String>, input: bool, cache: &HashMap<&str, Ports>| {
            ids.into_iter()
                .filter(|id| {
                    members.contains(id)
                        || kids.iter().any(|k| {
                            cache
                                .get(k)
                                .is_some_and(|p| if input { &p.0 } else { &p.1 }.contains(id))
                        })
                })
                .collect::<HashSet<String>>()
        };
        let entry = (
            resolve(list("designated_inputs"), true, cache),
            resolve(list("designated_outputs"), false, cache),
        );
        cache.insert(rid, entry);
    }
    let mut cache: HashMap<&str, Ports> = HashMap::new();
    for rid in &region_ids {
        ports_of(rid, genome, &children, &mut cache);
    }

    let chain_up = |start: &str| -> Vec<String> {
        let mut chain = vec![start.to_string()];
        let mut cur = start;
        while let Some(p) = parent_of.get(cur) {
            if chain.len() > genome.brain_regions.len() {
                break; // parent cycle in a malformed genome
            }
            chain.push((*p).to_string());
            cur = p;
        }
        chain
    };
    let name_of = |rid: &str| -> String {
        genome
            .brain_regions
            .get(rid)
            .map(|r| r.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| rid.to_string())
    };

    let mut found: Vec<String> = Vec::new();
    for (src_id, area) in &genome.cortical_areas {
        let Some(Value::Object(dstmap)) = area.properties.get("cortical_mapping_dst") else {
            continue;
        };
        let src_b64 = src_id.as_base_64();
        let Some(&src_region) = area_region.get(&src_b64) else {
            continue;
        };
        for (dst_b64, rules) in dstmap {
            let has_rules = match rules {
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
                _ => false,
            };
            let Some(&dst_region) = area_region.get(dst_b64) else {
                continue;
            };
            if !has_rules || src_region == dst_region {
                continue;
            }
            let src_chain = chain_up(src_region);
            let dst_chain = chain_up(dst_region);
            let src_name = area.name.clone();
            let dst_name = CorticalID::try_from_base_64(dst_b64)
                .ok()
                .and_then(|id| genome.cortical_areas.get(&id).map(|a| a.name.clone()))
                .unwrap_or_else(|| dst_b64.clone());
            for r in src_chain.iter().take_while(|r| !dst_chain.contains(r)) {
                if !cache
                    .get(r.as_str())
                    .is_some_and(|p| p.1.contains(&src_b64))
                {
                    found.push(format!(
                        "Mapping {src_name} -> {dst_name} leaves brain region {} but {src_name} is not an output port of it",
                        name_of(r)
                    ));
                }
            }
            for r in dst_chain.iter().take_while(|r| !src_chain.contains(r)) {
                if !cache.get(r.as_str()).is_some_and(|p| p.0.contains(dst_b64)) {
                    found.push(format!(
                        "Mapping {src_name} -> {dst_name} enters brain region {} but {dst_name} is not an input port of it",
                        name_of(r)
                    ));
                }
            }
        }
    }
    found.sort();
    let extra = found.len().saturating_sub(MAX_BOUNDARY_WARNINGS);
    for line in found.into_iter().take(MAX_BOUNDARY_WARNINGS) {
        result.add_warning(line);
    }
    if extra > 0 {
        result.add_warning(format!(
            "{extra} more mappings cross a brain region edge outside its ports"
        ));
    }
}

/// Warning for a memory area that records with `memory.capture` but has no
/// `sequential_memory` mapping from itself to itself.
pub const MEMORY_CAPTURE_WITHOUT_LOOP_WARNING: &str = "memory.capture on this area records episodes but cannot replay them: add a sequential_memory mapping from the area to itself.";

/// True when the area's own mapping list holds a `sequential_memory` rule to itself.
fn area_has_sequential_memory_loop(
    cortical_id: &CorticalID,
    area: &feagi_structures::genomic::cortical_area::CorticalArea,
) -> bool {
    let Some(Value::Object(dstmap)) = area.properties.get("cortical_mapping_dst") else {
        return false;
    };
    let Some(Value::Array(rules)) = dstmap.get(&cortical_id.as_base_64()) else {
        return false;
    };
    rules.iter().any(|rule| {
        let id = match rule {
            Value::Object(obj) => obj.get("morphology_id").and_then(Value::as_str),
            Value::Array(arr) => arr.first().and_then(Value::as_str),
            _ => None,
        };
        id == Some("sequential_memory")
    })
}

/// D10: a memory area subscribed to a `memory.capture` modulator without a self
/// `sequential_memory` mapping records episodes it cannot replay. Warning only.
fn validate_memory_capture_loops(genome: &RuntimeGenome, result: &mut ValidationResult) {
    use feagi_structures::genomic::cortical_area::CorticalAreaType;
    use feagi_structures::genomic::ModulatorKind;

    for (cortical_id, area) in &genome.cortical_areas {
        if !matches!(area.cortical_type, CorticalAreaType::Memory(_)) {
            continue;
        }
        let Some(Value::Array(subscribed)) = area.properties.get("modulators") else {
            continue;
        };
        let captures = subscribed.iter().filter_map(Value::as_str).any(|id| {
            genome
                .modulators
                .get(id)
                .is_some_and(|instance| instance.kind == ModulatorKind::MemoryCapture)
        });
        if captures && !area_has_sequential_memory_loop(cortical_id, area) {
            result.add_warning(MEMORY_CAPTURE_WITHOUT_LOOP_WARNING.to_string());
        }
    }
}

/// Auto-fix common genome issues (zero dimensions, zero per_voxel_neuron_cnt, missing physiology)
///
/// This function modifies the genome in-place to fix issues that can be automatically corrected.
/// Should be called before validation to prevent common user errors.
///
/// # Arguments
/// * `genome` - Mutable reference to genome to fix
///
/// # Returns
/// * Number of fixes applied
pub fn auto_fix_genome(genome: &mut RuntimeGenome) -> usize {
    use tracing::info;

    let mut fixes_applied = 0;

    // Fix missing or invalid physiology values
    if genome.physiology.simulation_timestep <= 0.0 {
        let default_timestep = crate::runtime::PhysiologyConfig::default().simulation_timestep;
        info!(
            "🔧 AUTO-FIX: Invalid simulation_timestep {} → {} (default)",
            genome.physiology.simulation_timestep, default_timestep
        );
        genome.physiology.simulation_timestep = default_timestep;
        fixes_applied += 1;
    }

    if genome.physiology.max_age == 0 {
        let default_age = crate::runtime::PhysiologyConfig::default().max_age;
        info!("🔧 AUTO-FIX: max_age 0 → {} (default)", default_age);
        genome.physiology.max_age = default_age;
        fixes_applied += 1;
    }

    // Fix missing or invalid quantization_precision
    if genome.physiology.quantization_precision.is_empty() {
        let default_precision = crate::runtime::default_quantization_precision();
        info!(
            "🔧 AUTO-FIX: Missing quantization_precision → '{}' (default)",
            default_precision
        );
        genome.physiology.quantization_precision = default_precision;
        fixes_applied += 1;
    } else {
        // Normalize to canonical format
        use feagi_npu_neural::types::Precision;
        match Precision::from_str(&genome.physiology.quantization_precision) {
            Ok(precision) => {
                let canonical = precision.as_str().to_string();
                if genome.physiology.quantization_precision != canonical {
                    info!(
                        "🔧 AUTO-FIX: Quantization precision '{}' → '{}' (normalized)",
                        genome.physiology.quantization_precision, canonical
                    );
                    genome.physiology.quantization_precision = canonical;
                    fixes_applied += 1;
                }
            }
            Err(_) => {
                // Invalid precision - will be caught by validator
                let default_precision = crate::runtime::default_quantization_precision();
                info!(
                    "🔧 AUTO-FIX: Invalid quantization_precision '{}' → '{}' (default)",
                    genome.physiology.quantization_precision, default_precision
                );
                genome.physiology.quantization_precision = default_precision;
                fixes_applied += 1;
            }
        }
    }

    for (cortical_id, area) in &mut genome.cortical_areas {
        let cortical_id_display = cortical_id.to_string();
        // Fix zero dimensions
        if area.dimensions.width == 0 {
            info!(
                "🔧 AUTO-FIX: Cortical area '{}' width 0 → 1",
                cortical_id_display
            );
            area.dimensions.width = 1;
            fixes_applied += 1;
        }
        if area.dimensions.height == 0 {
            info!(
                "🔧 AUTO-FIX: Cortical area '{}' height 0 → 1",
                cortical_id_display
            );
            area.dimensions.height = 1;
            fixes_applied += 1;
        }
        if area.dimensions.depth == 0 {
            info!(
                "🔧 AUTO-FIX: Cortical area '{}' depth 0 → 1",
                cortical_id_display
            );
            area.dimensions.depth = 1;
            fixes_applied += 1;
        }

        // Fix zero neurons_per_voxel (stored in properties)
        let neurons_per_voxel = area
            .properties
            .get("neurons_per_voxel")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if neurons_per_voxel == 0 {
            info!(
                "🔧 AUTO-FIX: Cortical area '{}' neurons_per_voxel 0 → 1",
                cortical_id_display
            );
            area.properties
                .insert("neurons_per_voxel".to_string(), serde_json::json!(1));
            fixes_applied += 1;
        }
    }

    if fixes_applied > 0 {
        info!(
            "🔧 AUTO-FIX: Applied {} automatic corrections to genome",
            fixes_applied
        );
    }

    fixes_applied
}

/// Validate genome metadata
fn validate_metadata(genome: &RuntimeGenome, result: &mut ValidationResult) {
    if genome.metadata.genome_id.is_empty() {
        result.add_error("Genome ID is empty".to_string());
    }

    if genome.metadata.version.is_empty() {
        result.add_error("Genome version is empty".to_string());
    }

    if genome.metadata.version != "2.0" {
        result.add_warning(format!(
            "Genome version '{}' may not be fully supported (expected '2.0')",
            genome.metadata.version
        ));
    }
}

/// Validate cortical areas
fn validate_cortical_areas(genome: &RuntimeGenome, result: &mut ValidationResult) {
    if genome.cortical_areas.is_empty() {
        result.add_warning("Genome has no cortical areas defined".to_string());
        return;
    }

    for (cortical_id, area) in &genome.cortical_areas {
        let cortical_id_display = cortical_id.to_string();

        // CRITICAL: Validate cortical ID format and compliance with feagi-data-processing templates
        validate_cortical_id_format(cortical_id, &cortical_id_display, result);

        // Validate dimensions - AUTO-FIX zeros to 1
        if area.dimensions.width == 0 || area.dimensions.height == 0 || area.dimensions.depth == 0 {
            result.add_warning(format!(
                "AUTO-FIX: Cortical area '{}' has zero dimension(s): {}x{}x{} - will be corrected to minimum (1,1,1)",
                cortical_id_display, area.dimensions.width, area.dimensions.height, area.dimensions.depth
            ));
            // Note: Auto-fix happens in auto_fix_genome() - this just detects the issue
        }

        // Validate neurons_per_voxel (stored in properties)
        let neurons_per_voxel = area
            .properties
            .get("neurons_per_voxel")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if neurons_per_voxel == 0 {
            result.add_warning(format!(
                "AUTO-FIX: Cortical area '{}' has neurons_per_voxel=0 - will be corrected to 1",
                cortical_id_display
            ));
        }

        // Warn about very large dimensions
        let total_voxels = area.dimensions.width * area.dimensions.height * area.dimensions.depth;
        if total_voxels > 1_000_000 {
            result.add_warning(format!(
                "Cortical area '{}' has very large dimensions: {} total voxels",
                cortical_id_display, total_voxels
            ));
        }

        // Validate name
        if area.name.is_empty() {
            result.add_warning(format!(
                "Cortical area '{}' has empty name",
                cortical_id_display
            ));
        }

        validate_memory_mp_encoding(&area.properties, &cortical_id_display, result);
        validate_neuron_fractions(&area.properties, &cortical_id_display, result);
    }
}

/// Leak and leak variability are fractions (0 to 1), not percents. Shared with the schema
/// bounds in `feagi-services` so load-time and update-time validation cannot drift.
pub const LEAK_FRACTION_MIN: f64 = 0.0;
pub const LEAK_FRACTION_MAX: f64 = 1.0;
/// Constant leak is charge per burst: finite and not negative, with no upper bound.
pub const CONSTANT_LEAK_MIN: f64 = 0.0;
/// The consecutive-fire limit is stored as a `u16` count (0 means unlimited).
pub const CONSECUTIVE_FIRE_COUNT_MAX: f64 = u16::MAX as f64;

/// Reject out-of-range leak, leak variability, constant leak and consecutive-fire limit values
/// at load.
fn validate_neuron_fractions(
    properties: &std::collections::HashMap<String, Value>,
    cortical_id_display: &str,
    result: &mut ValidationResult,
) {
    for key in ["leak_coefficient", "leak_variability"] {
        if let Some(n) = properties.get(key).and_then(|v| v.as_f64()) {
            if !n.is_finite() || !(LEAK_FRACTION_MIN..=LEAK_FRACTION_MAX).contains(&n) {
                result.add_error(format!(
                    "Cortical area '{cortical_id_display}': {key} must be >= {LEAK_FRACTION_MIN} and <= {LEAK_FRACTION_MAX} (fraction, not percent); got {n}"
                ));
            }
        }
    }
    if let Some(n) = properties
        .get("neuron_constant_leak")
        .and_then(|v| v.as_f64())
    {
        if !n.is_finite() || n < CONSTANT_LEAK_MIN {
            result.add_error(format!(
                "Cortical area '{cortical_id_display}': neuron_constant_leak must be finite and >= {CONSTANT_LEAK_MIN}; got {n}"
            ));
        }
    }
    for key in ["consecutive_fire_cnt_max", "consecutive_fire_limit"] {
        if let Some(n) = properties.get(key).and_then(|v| v.as_f64()) {
            if !n.is_finite()
                || n.fract() != 0.0
                || !(0.0..=CONSECUTIVE_FIRE_COUNT_MAX).contains(&n)
            {
                result.add_error(format!(
                    "Cortical area '{cortical_id_display}': {key} must be an integer >= 0 and <= {CONSECUTIVE_FIRE_COUNT_MAX}; got {n}"
                ));
            }
        }
    }
}

/// Validate MP encoding settings of a memory area.
///
/// Change modes need at least two frames; shallower windows are disabled at
/// registration, so they are reported here as a warning rather than an error.
fn validate_memory_mp_encoding(
    properties: &std::collections::HashMap<String, Value>,
    cortical_id_display: &str,
    result: &mut ValidationResult,
) {
    let Some(mem_props) = crate::extract_memory_properties(properties) else {
        return;
    };
    if let Err(e) = crate::validate_memory_mp_properties(properties) {
        result.add_error(format!(
            "Memory area '{}' has invalid MP encoding: {}",
            cortical_id_display, e
        ));
        return;
    }
    if mem_props.mp_change_mode != crate::MpChangeMode::None && mem_props.temporal_depth < 2 {
        result.add_warning(format!(
            "Memory area '{}' uses {}='{}' with temporal_depth={}; change encoding needs temporal_depth >= 2 and will be disabled",
            cortical_id_display,
            crate::MP_CHANGE_MODE_KEY,
            mem_props.mp_change_mode.as_str(),
            mem_props.temporal_depth
        ));
    }
}

/// Validate cortical ID format and compliance with feagi-data-processing templates
fn validate_cortical_id_format(
    _cortical_id: &CorticalID,
    display: &str,
    result: &mut ValidationResult,
) {
    // Base64 encoded 8-byte IDs are 12 characters (with padding)
    // Old format IDs are 8 characters
    // Accept both formats for backward compatibility
    if display.len() != 8 && display.len() != 12 {
        result.add_error(format!(
            "Invalid cortical ID length: '{}' is {} characters (must be 8 or 12)",
            display,
            display.len()
        ));
        return;
    }

    // Check if it's a CORE area (starts with underscore)
    if display.starts_with('_') {
        validate_core_area_id(display, result);
        return;
    }

    // Check if it's a CUSTOM/MEMORY area (starts with 'c')
    if display.starts_with('c') {
        // Custom areas: No strict validation yet, but should follow naming conventions
        // Just check that it's properly padded
        if !display.chars().all(|c| c.is_alphanumeric() || c == '_') {
            result.add_warning(format!(
                "Custom cortical ID '{}' contains non-alphanumeric characters",
                display
            ));
        }
        return;
    }

    // Check if it's an IPU/OPU area (3-char prefix + 5 chars)
    validate_io_area_id(display, result);
}

/// Validate CORE area IDs (power, death, etc.) using feagi-data-processing types
fn validate_core_area_id(display: &str, result: &mut ValidationResult) {
    use feagi_structures::genomic::cortical_area::CoreCorticalType;

    // Generate valid CORE IDs from the authoritative source (feagi-data-processing)
    let valid_core_ids: Vec<String> = vec![
        CoreCorticalType::Power.to_cortical_id().to_string(), // "___power"
        CoreCorticalType::Death.to_cortical_id().to_string(), // "___death"
        CoreCorticalType::Fatigue.to_cortical_id().to_string(), // "___fatig"
        CoreCorticalType::Pain.to_cortical_id().to_string(),  // "___pain_"
        CoreCorticalType::Pleasure.to_cortical_id().to_string(), // "___pleas"
        CoreCorticalType::Fear.to_cortical_id().to_string(),  // "___fear_"
        CoreCorticalType::Hope.to_cortical_id().to_string(),  // "___hope_"
    ];

    if !valid_core_ids.contains(&display.to_string()) {
        result.add_error(format!(
            "Invalid CORE cortical ID: '{}' - must be one of: {:?}",
            display, valid_core_ids
        ));
    }
}

/// Validate IPU/OPU area IDs (should follow template system)
fn validate_io_area_id(display: &str, result: &mut ValidationResult) {
    // IO cortical IDs have format: [i/o][3-char-unit][4-config-bytes]
    // For IPU: 'i' + 3-char prefix (e.g., "isvi____")
    // For OPU: 'o' + 3-char prefix (e.g., "omot____")
    let first_char = display.chars().next().unwrap_or('_');
    let unit_prefix = &display[1..4]; // Skip first char (i/o), get 3-char unit identifier

    // Known valid IPU prefixes from feagi-data-processing templates
    const VALID_IPU_PREFIXES: &[&str] = &[
        "svi", // SegmentedVision (9 areas: isvi____ variants)
        "aud", // Audio
        "tac", // Tactile
        "olf", // Olfactory
        "vis", // Vision (generic)
        "dpt", // DepthMap
    ];

    // Known valid OPU prefixes from feagi-data-processing templates
    const VALID_OPU_PREFIXES: &[&str] = &[
        "mot", // Motor (omot____ variants)
        "voc", // Vocal
        "gaz", // Gaze control
        "pse", // Positional Servo
        "mis", // Miscellaneous
    ];

    let is_valid_ipu = first_char == 'i' && VALID_IPU_PREFIXES.contains(&unit_prefix);
    let is_valid_opu = first_char == 'o' && VALID_OPU_PREFIXES.contains(&unit_prefix);

    if !is_valid_ipu && !is_valid_opu {
        // Check for OLD invalid formats (old format didn't have i/o prefix)
        if display.starts_with("iic") || display.starts_with("omot") || display.starts_with("ogaz")
        {
            result.add_error(format!(
                "INVALID OLD-FORMAT cortical ID: '{}' - not compliant with feagi-data-processing templates. \
                Valid IPU format: 'i' + unit_prefix (e.g., 'isvi____'). \
                Valid OPU format: 'o' + unit_prefix (e.g., 'omot____'). \
                Valid IPU units: {:?}, Valid OPU units: {:?}. \
                This genome needs migration to the new format.",
                display, VALID_IPU_PREFIXES, VALID_OPU_PREFIXES
            ));
        } else {
            result.add_warning(format!(
                "Unknown cortical ID: '{}' (first char: '{}', unit: '{}') - may not follow feagi-data-processing template system. \
                Valid IPU format: 'i' + {:?}. Valid OPU format: 'o' + {:?}",
                display, first_char, unit_prefix, VALID_IPU_PREFIXES, VALID_OPU_PREFIXES
            ));
        }
        return;
    }

    // Validate the index/suffix part (characters 4-7, skipping i/o and unit prefix)
    let suffix = &display[4..];

    // For SegmentedVision (isvi), validate index (byte 4 should be 0-8)
    if first_char == 'i' && unit_prefix == "svi" {
        if let Some(index_char) = display.chars().nth(4) {
            if index_char.is_ascii_digit() {
                let digit = index_char as u8 - b'0';
                if digit > 8 {
                    result.add_error(format!(
                        "Invalid SegmentedVision index: '{}' in '{}' - SegmentedVision has 9 areas (indices 0-8)",
                        digit, display
                    ));
                }
            }
        }
    }

    // Check that suffix is properly padded with underscores
    if !suffix.chars().all(|c| c.is_alphanumeric() || c == '_') {
        result.add_warning(format!(
            "Cortical ID '{}' has invalid characters in suffix (should be alphanumeric or underscore)",
            display
        ));
    }
}

/// Validate morphologies
fn validate_morphologies(genome: &RuntimeGenome, result: &mut ValidationResult) {
    if genome.morphologies.count() == 0 {
        result.add_warning("Genome has no morphologies defined".to_string());
        return;
    }

    // Check for required core morphologies
    let required_core = vec!["block_to_block", "projector"];
    for morph_id in required_core {
        if !genome.morphologies.contains(morph_id) {
            result.add_warning(format!(
                "Missing recommended core morphology: '{}'",
                morph_id
            ));
        }
    }

    for (morphology_id, morphology) in genome.morphologies.iter() {
        validate_single_morphology(morphology_id, morphology, result);
    }
}

/// Validate a single morphology
fn validate_single_morphology(
    morphology_id: &str,
    morphology: &crate::Morphology,
    result: &mut ValidationResult,
) {
    match &morphology.parameters {
        MorphologyParameters::Vectors { vectors } => {
            if vectors.is_empty() {
                result.add_error(format!(
                    "Morphology '{}' (vectors) has no vectors defined",
                    morphology_id
                ));
            }

            // Check for all-zero vectors (useless)
            for (i, vec) in vectors.iter().enumerate() {
                if vec[0] == 0 && vec[1] == 0 && vec[2] == 0 {
                    result.add_warning(format!(
                        "Morphology '{}' has zero vector at index {}: [{}, {}, {}]",
                        morphology_id, i, vec[0], vec[1], vec[2]
                    ));
                }
            }
        }

        MorphologyParameters::Patterns { patterns } => {
            if patterns.is_empty() {
                result.add_error(format!(
                    "Morphology '{}' (patterns) has no patterns defined",
                    morphology_id
                ));
            }

            for (i, pattern) in patterns.iter().enumerate() {
                if pattern[0].len() != 3 || pattern[1].len() != 3 {
                    result.add_error(format!(
                        "Morphology '{}' pattern {} has invalid structure (expected [src[3], dst[3]])",
                        morphology_id, i
                    ));
                }
            }
        }

        MorphologyParameters::Functions {} => {
            // Functions are built-in, no parameters to validate
        }

        MorphologyParameters::Composite {
            src_seed,
            src_pattern,
            mapper_morphology,
        } => {
            // Validate src_seed
            if src_seed[0] == 0 || src_seed[1] == 0 || src_seed[2] == 0 {
                result.add_warning(format!(
                    "Morphology '{}' has zero dimension in src_seed: [{}, {}, {}]",
                    morphology_id, src_seed[0], src_seed[1], src_seed[2]
                ));
            }

            // Validate src_pattern
            if src_pattern.is_empty() {
                result.add_error(format!(
                    "Morphology '{}' (composite) has empty src_pattern",
                    morphology_id
                ));
            }

            // Validate mapper_morphology reference
            if mapper_morphology.is_empty() {
                result.add_error(format!(
                    "Morphology '{}' (composite) has empty mapper_morphology reference",
                    morphology_id
                ));
            }
        }
    }
}

/// Validate physiology parameters
fn validate_physiology(genome: &RuntimeGenome, result: &mut ValidationResult) {
    let phys = &genome.physiology;

    if phys.simulation_timestep <= 0.0 {
        result.add_error(format!(
            "Invalid simulation_timestep: {} (must be > 0.0)",
            phys.simulation_timestep
        ));
    }

    if phys.simulation_timestep > 1.0 {
        result.add_warning(format!(
            "Very large simulation_timestep: {} seconds (typical: 0.01-0.1)",
            phys.simulation_timestep
        ));
    }

    if phys.max_age == 0 {
        result.add_warning("max_age is 0 (neurons will never age)".to_string());
    }

    if phys.plasticity_queue_depth == 0 {
        result.add_warning("plasticity_queue_depth is 0 (no plasticity history)".to_string());
    }

    // Validate quantization_precision
    validate_quantization_precision(&phys.quantization_precision, result);
}

/// Validate quantization precision value
fn validate_quantization_precision(precision: &str, result: &mut ValidationResult) {
    use feagi_npu_neural::types::Precision;

    // Try to parse the precision string
    match Precision::from_str(precision) {
        Ok(parsed_precision) => {
            // Valid - log what was selected
            if precision != parsed_precision.as_str() {
                result.add_warning(format!(
                    "Quantization precision '{}' normalized to '{}'",
                    precision,
                    parsed_precision.as_str()
                ));
            }
        }
        Err(_) => {
            result.add_error(format!(
                "Invalid quantization_precision: '{}' (must be 'fp32', 'fp16', or 'int8')",
                precision
            ));
        }
    }
}

/// Cross-validate references between genome sections
fn cross_validate(genome: &RuntimeGenome, result: &mut ValidationResult) {
    // Build morphology ID set for quick lookup
    let morphology_ids: HashSet<String> =
        genome.morphologies.morphology_ids().into_iter().collect();

    // Check if cortical areas reference morphologies in their properties
    for (cortical_id, area) in &genome.cortical_areas {
        let cortical_id_display = cortical_id.to_string();
        if let Some(Value::Object(dstmap)) = area.properties.get("dstmap") {
            for (dest_area, rules) in dstmap {
                // Check if destination area exists (convert string to CorticalID)
                if let Ok(dest_cortical_id) =
                    crate::genome::parser::string_to_cortical_id(dest_area)
                {
                    if !genome.cortical_areas.contains_key(&dest_cortical_id) {
                        result.add_error(format!(
                            "Cortical area '{}' references non-existent destination area '{}' in dstmap",
                            cortical_id_display, dest_area
                        ));
                    }
                } else {
                    result.add_error(format!(
                        "Cortical area '{}' has invalid destination area ID '{}' in dstmap",
                        cortical_id_display, dest_area
                    ));
                }

                // Check morphology references in rules
                if let Value::Array(rules_array) = rules {
                    for rule in rules_array {
                        if let Value::Array(rule_array) = rule {
                            if let Some(Value::String(morph_id)) = rule_array.first() {
                                if !morphology_ids.contains(morph_id) {
                                    result.add_error(format!(
                                        "Cortical area '{}' references undefined morphology '{}' in dstmap rule",
                                        cortical_id_display, morph_id
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Validate brain region references
    for (region_id, region) in &genome.brain_regions {
        // Check if cortical areas in region exist
        for cortical_id in &region.cortical_areas {
            if !genome.cortical_areas.contains_key(cortical_id) {
                result.add_error(format!(
                    "Brain region '{}' references non-existent cortical area '{}'",
                    region_id, cortical_id
                ));
            }
        }
    }

    for (classifier_id, classifier) in &genome.classifiers {
        if classifier.name.trim().is_empty() {
            result.add_error(format!("Classifier '{}' has an empty name", classifier_id));
        }
        if !genome
            .brain_regions
            .contains_key(&classifier.parent_region_id)
        {
            result.add_error(format!(
                "Classifier '{}' references unknown parent_region_id '{}'",
                classifier_id, classifier.parent_region_id
            ));
        }
        for area_id in classifier.owned_area_ids() {
            if crate::genome::parser::string_to_cortical_id(&area_id)
                .ok()
                .and_then(|id| genome.cortical_areas.get(&id).map(|_| ()))
                .is_none()
            {
                result.add_error(format!(
                    "Classifier '{}' references missing owned area '{}'",
                    classifier_id, area_id
                ));
            }
        }
        for area_id in classifier.input_area_ids() {
            if crate::genome::parser::string_to_cortical_id(&area_id)
                .ok()
                .and_then(|id| genome.cortical_areas.get(&id).map(|_| ()))
                .is_none()
            {
                result.add_error(format!(
                    "Classifier '{}' references missing input area '{}'",
                    classifier_id, area_id
                ));
            }
        }
        for modulator_id in &classifier.reward_modulator_ids {
            match genome.modulators.get(modulator_id) {
                None => result.add_error(format!(
                    "Classifier '{}' lists missing reward modulator '{}'",
                    classifier_id, modulator_id
                )),
                Some(instance)
                    if instance.kind != feagi_structures::genomic::ModulatorKind::Reward =>
                {
                    result.add_error(format!(
                        "Classifier '{}' lists '{}', which is not a Reward modulator",
                        classifier_id, modulator_id
                    ))
                }
                Some(_) => {}
            }
        }
    }

    // Validate composite morphology references
    for (morphology_id, morphology) in genome.morphologies.iter() {
        if let MorphologyParameters::Composite {
            mapper_morphology, ..
        } = &morphology.parameters
        {
            if !morphology_ids.contains(mapper_morphology) {
                result.add_error(format!(
                    "Composite morphology '{}' references undefined mapper morphology '{}'",
                    morphology_id, mapper_morphology
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GenomeMetadata, GenomeSignatures, GenomeStats, MorphologyRegistry, PhysiologyConfig,
    };
    use std::collections::HashMap;

    #[test]
    fn test_validate_empty_genome() {
        let genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "Test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: MorphologyRegistry::new(),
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

        let result = validate_genome(&genome);

        // Should have warnings about empty cortical areas and morphologies
        assert!(!result.warnings.is_empty());
        println!("Warnings: {:?}", result.warnings);
    }

    #[test]
    fn test_validate_valid_genome() {
        let mut genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "test_genome".to_string(),
                genome_title: "Test Genome".to_string(),
                genome_description: "Valid test genome".to_string(),
                version: "2.0".to_string(),
                timestamp: 1234567890.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: MorphologyRegistry::new(),
            modulators: crate::modulators::ModulatorRegistry::new(),
            physiology: PhysiologyConfig::default(),
            signatures: GenomeSignatures {
                genome: "abc123".to_string(),
                blueprint: "def456".to_string(),
                physiology: "ghi789".to_string(),
                morphologies: None,
            },
            stats: GenomeStats::default(),
            change_history: Vec::new(),
        };

        // Add a valid cortical area (use CoreCorticalType::Power)
        use feagi_structures::genomic::cortical_area::CustomCorticalType;
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions, CorticalAreaType,
        };
        let test_id = CoreCorticalType::Power.to_cortical_id();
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

        let result = validate_genome(&genome);

        // Should pass with only warnings (empty morphologies)
        println!("Errors: {:?}", result.errors);
        println!("Warnings: {:?}", result.warnings);

        // Genome is valid but has warnings
        assert!(result.errors.is_empty());
        assert!(!result.warnings.is_empty()); // Warning about no morphologies
    }

    #[test]
    fn test_validate_quantization_precision() {
        let mut genome = create_minimal_genome();

        // Test 1: Valid precision (fp32)
        genome.physiology.quantization_precision = "fp32".to_string();
        let result = validate_genome(&genome);
        assert!(result.errors.is_empty(), "fp32 should be valid");

        // Test 2: Valid precision (int8)
        genome.physiology.quantization_precision = "int8".to_string();
        let result = validate_genome(&genome);
        assert!(result.errors.is_empty(), "int8 should be valid");

        // Test 3: Valid but non-canonical (i8 → int8)
        genome.physiology.quantization_precision = "i8".to_string();
        let result = validate_genome(&genome);
        assert!(result.errors.is_empty(), "i8 should be valid");
        assert!(
            result.warnings.iter().any(|w| w.contains("normalized")),
            "Should warn about normalization"
        );

        // Test 4: Invalid precision
        genome.physiology.quantization_precision = "invalid".to_string();
        let result = validate_genome(&genome);
        assert!(!result.errors.is_empty(), "invalid should produce error");
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.contains("Invalid quantization_precision")),
            "Should have quantization error"
        );
    }

    #[test]
    fn test_auto_fix_quantization_precision() {
        // Test 1: Missing precision (empty string)
        let mut genome = create_minimal_genome();
        genome.physiology.quantization_precision = "".to_string();

        let fixes = auto_fix_genome(&mut genome);
        assert!(fixes > 0, "Should apply at least one fix");
        assert_eq!(
            genome.physiology.quantization_precision, "int8",
            "Should default to int8"
        );

        // Test 2: Non-canonical (i8 → int8)
        genome.physiology.quantization_precision = "i8".to_string();
        let _fixes = auto_fix_genome(&mut genome);
        assert_eq!(
            genome.physiology.quantization_precision, "int8",
            "Should normalize i8 to int8"
        );

        // Test 3: Invalid → default
        genome.physiology.quantization_precision = "invalid".to_string();
        let _fixes = auto_fix_genome(&mut genome);
        assert_eq!(
            genome.physiology.quantization_precision, "int8",
            "Invalid should default to int8"
        );
    }

    #[test]
    fn test_validate_rejects_out_of_range_leak_and_fire_count() {
        let mut result = ValidationResult::new();
        let props = std::collections::HashMap::from([
            ("leak_coefficient".to_string(), serde_json::json!(25.0)),
            ("leak_variability".to_string(), serde_json::json!(0.5)),
            (
                "consecutive_fire_cnt_max".to_string(),
                serde_json::json!(1.5),
            ),
        ]);
        validate_neuron_fractions(&props, "area", &mut result);
        assert_eq!(result.errors.len(), 2, "{:?}", result.errors);
        assert!(result.errors[0].contains("leak_coefficient"));
        assert!(result.errors[1].contains("consecutive_fire_cnt_max"));
    }

    #[test]
    fn test_validate_rejects_negative_constant_leak() {
        for bad in [serde_json::json!(-0.01), serde_json::json!(-5.0)] {
            let mut result = ValidationResult::new();
            let props =
                std::collections::HashMap::from([("neuron_constant_leak".to_string(), bad)]);
            validate_neuron_fractions(&props, "area", &mut result);
            assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
            assert!(result.errors[0].contains("neuron_constant_leak"));
        }
        for ok in [
            serde_json::json!(0.0),
            serde_json::json!(0.3),
            serde_json::json!(40.0),
        ] {
            let mut result = ValidationResult::new();
            let props = std::collections::HashMap::from([("neuron_constant_leak".to_string(), ok)]);
            validate_neuron_fractions(&props, "area", &mut result);
            assert!(result.errors.is_empty(), "{:?}", result.errors);
        }
    }

    #[test]
    fn test_validate_classifier_requires_parent_region() {
        let mut genome = create_minimal_genome();
        genome.classifiers.insert(
            "clf-1".to_string(),
            feagi_structures::genomic::classifiers::Classifier {
                classifier_id: "clf-1".to_string(),
                name: "demo".to_string(),
                parent_region_id: "missing".to_string(),
                coordinates_3d: [0, 0, 0],
                sample_area_ids: Vec::new(),
                class_bindings: vec![
                    feagi_structures::genomic::classifiers::ClassifierClassBinding {
                        class_area_id: "cclass".to_string(),
                        class_output_area_id: "cout1".to_string(),
                    },
                ],
                sample_memory_id: "msmem1".to_string(),
                class_memory_id: "mcmem1".to_string(),
                error_area_id: "cerr1".to_string(),
                reward_training: false,
                answer_feedback_area_id: None,
                correct_area_id: String::new(),
                reward_modulator_ids: vec!["gone".to_string(), "boost".to_string()],
                answer_latency_bursts: 0,
                learn_area_id: None,
                confidence_area_id: None,
                properties: HashMap::new(),
            },
        );
        genome.modulators.insert(
            "boost".to_string(),
            crate::modulators::ModulatorInstance {
                kind: feagi_structures::genomic::ModulatorKind::TransmissionGain,
                magnitude_percent: 50.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                driver_cortical_id:
                    feagi_structures::genomic::cortical_area::CorticalID::modulator_driver(0),

                recency_window_bursts: None,
            },
        );
        let result = validate_genome(&genome);
        assert!(result
            .errors
            .iter()
            .any(|error| error.contains("missing reward modulator 'gone'")));
        assert!(result
            .errors
            .iter()
            .any(|error| error.contains("'boost', which is not a Reward modulator")));
        assert!(result
            .errors
            .iter()
            .any(|error| error.contains("unknown parent_region_id")));
        assert!(result
            .errors
            .iter()
            .any(|error| error.contains("missing owned area")));
    }

    fn create_minimal_genome() -> RuntimeGenome {
        RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "Test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: MorphologyRegistry::new(),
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
        }
    }
}
