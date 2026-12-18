// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Connectome service implementation.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::traits::{ConnectomeService, LearningFrozenState};
use crate::types::*;
use async_trait::async_trait;
use feagi_brain_development::models::CorticalAreaExt;
use feagi_brain_development::ConnectomeManager;
use feagi_brain_development::Neuroembryogenesis;
use feagi_evolutionary::{get_default_neural_properties, MemoryAreaProperties};
use feagi_npu_burst_engine::BurstLoopRunner;
use feagi_npu_neural::types::{NeuronId, SynapseType, SynapticPsp, SynapticWeight};
use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
use feagi_structures::genomic::cortical_area::CoreCorticalType;
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag;
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType,
};
use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
// Note: decode_cortical_id removed - use feagi_structures::CorticalID directly
use parking_lot::RwLock;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tracing::{debug, info, trace, warn};

pub fn derive_friendly_cortical_name(cortical_id: &CorticalID) -> Option<String> {
    let bytes = cortical_id.as_bytes();
    let is_input = bytes[0] == b'i';
    let is_output = bytes[0] == b'o';
    if !is_input && !is_output {
        return None;
    }

    let unit_ref: [u8; 3] = [bytes[1], bytes[2], bytes[3]];
    let subunit_index = *cortical_id.io_cortical_sub_unit_index();
    let unit_index = *cortical_id.io_cortical_unit_index();

    if is_input {
        for unit in SensoryCorticalUnit::list_all() {
            if unit.get_cortical_id_unit_reference() == unit_ref {
                let unit_name = unit.get_friendly_name();
                let has_subunits = unit.get_number_cortical_areas() > 1;
                let name = if let Some(area_title) =
                    unit.build_sub_unit_area_name(None, subunit_index as usize, unit_index)
                {
                    area_title
                } else if has_subunits {
                    format!(
                        "{} Subunit {} Unit {}",
                        unit_name, subunit_index, unit_index
                    )
                } else {
                    format!("{} Unit {}", unit_name, unit_index)
                };
                return Some(name);
            }
        }
    } else {
        for unit in MotorCorticalUnit::list_all() {
            if unit.get_cortical_id_unit_reference() == unit_ref {
                let unit_name = unit.get_friendly_name();
                let has_subunits = unit.get_number_cortical_areas() > 1;
                let name = if matches!(unit, MotorCorticalUnit::Gaze) {
                    let subunit_name = match subunit_index {
                        0 => "Eccentricity",
                        1 => "Modulation",
                        _ => "Subunit",
                    };
                    format!("{} ({}) Unit {}", unit_name, subunit_name, unit_index)
                } else if let Some(area_title) =
                    unit.build_sub_unit_area_name(None, subunit_index as usize, unit_index)
                {
                    area_title
                } else if has_subunits {
                    format!(
                        "{} Subunit {} Unit {}",
                        unit_name, subunit_index, unit_index
                    )
                } else {
                    format!("{} Unit {}", unit_name, unit_index)
                };
                return Some(name);
            }
        }
    }

    None
}

/// True when the stored title is the raw cortical-id label, such as "iimg Unit 0".
fn is_raw_io_unit_placeholder(name: &str, cortical_id: &CorticalID) -> bool {
    let bytes = cortical_id.as_bytes();
    if bytes[0] != b'i' && bytes[0] != b'o' {
        return false;
    }
    let key = String::from_utf8_lossy(&bytes[0..4]);
    let key = key.trim_end_matches('\0');
    let unit_index = *cortical_id.io_cortical_unit_index();
    name == format!("{key} Unit {unit_index}")
}

/// Merge default template and memory properties into provided values.
/// Existing values always override defaults.
fn merge_memory_area_properties(
    base: HashMap<String, Value>,
    extra: Option<&HashMap<String, Value>>,
) -> HashMap<String, Value> {
    let mut defaults = get_default_neural_properties();
    let memory_defaults = MemoryAreaProperties::default();
    defaults.insert(
        "firing_threshold".to_string(),
        Value::from(feagi_evolutionary::DEFAULT_MEMORY_FIRING_THRESHOLD),
    );
    defaults
        .entry("cortical_group".to_string())
        .or_insert(Value::from("MEMORY"));
    defaults
        .entry("is_mem_type".to_string())
        .or_insert(Value::from(true));
    defaults
        .entry("temporal_depth".to_string())
        .or_insert(Value::from(memory_defaults.temporal_depth));
    defaults
        .entry("longterm_mem_threshold".to_string())
        .or_insert(Value::from(memory_defaults.longterm_threshold));
    defaults
        .entry("lifespan_growth_rate".to_string())
        .or_insert(Value::from(memory_defaults.lifespan_growth_rate));
    defaults
        .entry("init_lifespan".to_string())
        .or_insert(Value::from(memory_defaults.init_lifespan));
    defaults
        .entry("min_window_activity".to_string())
        .or_insert(Value::from(memory_defaults.min_window_activity));
    defaults
        .entry("scan_skip_density".to_string())
        .or_insert(Value::from(memory_defaults.scan_skip_density));
    defaults
        .entry(feagi_evolutionary::MP_CHANGE_MODE_KEY.to_string())
        .or_insert(Value::from(memory_defaults.mp_change_mode.as_str()));
    defaults
        .entry(feagi_evolutionary::MP_DELTA_QUANTIZATION_KEY.to_string())
        .or_insert(Value::from(memory_defaults.mp_delta_quantization));
    defaults
        .entry(feagi_evolutionary::MP_RATIO_QUANTIZATION_KEY.to_string())
        .or_insert(Value::from(memory_defaults.mp_ratio_quantization));
    defaults
        .entry(feagi_evolutionary::MEMORY_NEURON_CAP_KEY.to_string())
        .or_insert(Value::from(memory_defaults.memory_neuron_cap));
    defaults
        .entry(feagi_evolutionary::LTM_EVICTION_KEY.to_string())
        .or_insert(Value::from(memory_defaults.ltm_eviction.as_str()));
    defaults
        .entry(feagi_evolutionary::REPLAY_TRIGGER_KEY.to_string())
        .or_insert(Value::from(memory_defaults.replay_trigger.as_str()));
    defaults
        .entry(feagi_structures::genomic::cortical_area::PSP_UNIFORM_DISTRIBUTION_KEY.to_string())
        .or_insert(Value::from(
            feagi_structures::genomic::cortical_area::default_psp_uniform_distribution(
                &feagi_structures::genomic::cortical_area::CorticalAreaType::Memory(
                    feagi_structures::genomic::cortical_area::MemoryCorticalType::Memory,
                ),
            ),
        ));

    defaults.extend(base);
    if let Some(extra_props) = extra {
        defaults.extend(extra_props.clone());
    }
    defaults
}

/// Classifier-owned custom and memory areas stay out of root.
fn classifier_areas_allowed_in_region(
    manager: &ConnectomeManager,
    parent_region_id: &str,
    owned_area_ids: Vec<String>,
) -> Vec<CorticalID> {
    let mut accepted = Vec::new();
    for area_id in owned_area_ids {
        let Ok(cortical_id) = CorticalID::try_from_base_64(&area_id) else {
            continue;
        };
        if manager.may_place_area_in_region(parent_region_id, &cortical_id) {
            accepted.push(cortical_id);
        } else {
            warn!(
                target: "feagi-services",
                "Refusing to place classifier area {} in root; root is reserved for core, IPU, and OPU areas",
                cortical_id.as_base_64()
            );
        }
    }
    accepted
}

/// Copy the live region's `designated_inputs`, `designated_outputs` and `port_encoding` into the
/// RuntimeGenome copy of the region.
fn copy_live_designated_io(
    manager: &ConnectomeManager,
    region: &mut feagi_structures::genomic::BrainRegion,
    region_id: &str,
) {
    let Some(live) = manager.get_brain_region(region_id) else {
        return;
    };
    for key in [
        "designated_inputs",
        "designated_outputs",
        feagi_structures::genomic::brain_regions::PORT_ENCODING_KEY,
    ] {
        match live.properties.get(key) {
            Some(value) => {
                region.properties.insert(key.to_string(), value.clone());
            }
            None => {
                region.properties.remove(key);
            }
        }
    }
}

/// Copy only the live region's `port_encoding` into the RuntimeGenome copy of the region (for
/// paths whose genome write-back does not touch the designated lists).
fn copy_live_port_encoding(
    manager: &ConnectomeManager,
    region: &mut feagi_structures::genomic::BrainRegion,
    region_id: &str,
) {
    let Some(live) = manager.get_brain_region(region_id) else {
        return;
    };
    let key = feagi_structures::genomic::brain_regions::PORT_ENCODING_KEY;
    match live.properties.get(key) {
        Some(value) => {
            region.properties.insert(key.to_string(), value.clone());
        }
        None => {
            region.properties.remove(key);
        }
    }
}

/// Map a plate-model refusal onto the service error kinds.
fn io_plate_error(error: feagi_structures::genomic::io_plates::IoPlateError) -> ServiceError {
    use feagi_structures::genomic::io_plates::IoPlateError as E;
    match error {
        E::UnknownArea(id) => ServiceError::NotFound {
            resource: "CorticalArea".to_string(),
            id,
        },
        E::UnknownPlate(id) => ServiceError::NotFound {
            resource: "IoPlate".to_string(),
            id,
        },
        E::OwnedByOther { .. } => ServiceError::Conflict(error.to_string()),
        E::InvalidOwner(_) | E::NotIoArea(_) => ServiceError::InvalidInput(error.to_string()),
    }
}

fn io_plate_info(
    manager: &ConnectomeManager,
    plate_id: &str,
    plate: &feagi_structures::genomic::io_plates::IoPlate,
) -> IoPlateInfo {
    IoPlateInfo {
        plate_id: plate_id.to_string(),
        owner_agent_uuid: plate.owner_agent_uuid.clone(),
        label: plate.label.clone(),
        anchor: plate.anchor,
        reservation_scope: plate.reservation_scope.clone(),
        area_ids: manager
            .io_plate_area_ids(plate_id)
            .iter()
            .map(|id| id.as_base_64())
            .collect(),
        index_map: plate.index_map.clone(),
    }
}

impl ConnectomeServiceImpl {
    /// Copy the live plate registry and every IO area's `io_plate_id` into the RuntimeGenome.
    /// Called after a plate mutation succeeded.
    fn sync_io_plates_to_genome(&self) {
        let mut guard = self.current_genome.write();
        let Some(genome) = guard.as_mut() else {
            return;
        };
        let mut manager = self.connectome.write();
        genome.io_plates = manager.list_io_plates();
        // Mappings deleted because an IO area became Unassigned: copy the live state of each
        // pair (gone) into the RuntimeGenome so a save does not bring the wiring back.
        let unwired = manager.take_unwired_io_mappings();
        let any_unwired = !unwired.is_empty();
        for (src, dst) in unwired {
            let live_rules = manager
                .get_cortical_area(&src)
                .and_then(|a| {
                    get_cortical_mapping_dst_from_properties(&a.properties, &dst.as_base_64())
                })
                .unwrap_or_default();
            if let Some(area) = genome.cortical_areas.get_mut(&src) {
                let _ = update_cortical_mapping_dst_in_properties(
                    &mut area.properties,
                    &dst.as_base_64(),
                    &live_rules,
                );
            }
        }
        if any_unwired {
            let region_ids: Vec<String> = genome.brain_regions.keys().cloned().collect();
            for region_id in region_ids {
                if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                    copy_live_designated_io(&manager, region, &region_id);
                }
            }
        }
        for (id, area) in genome.cortical_areas.iter_mut() {
            let live = manager
                .get_cortical_area(id)
                .and_then(|a| {
                    a.properties
                        .get(feagi_structures::genomic::io_plates::IO_PLATE_ID_PROPERTY)
                })
                .cloned();
            match live {
                Some(v) => {
                    area.properties.insert(
                        feagi_structures::genomic::io_plates::IO_PLATE_ID_PROPERTY.to_string(),
                        v,
                    );
                }
                None => {
                    area.properties
                        .remove(feagi_structures::genomic::io_plates::IO_PLATE_ID_PROPERTY);
                }
            }
        }
    }

    /// Copy region membership, designated lists, observed IO, port encoding and parent links from
    /// the live regions into the RuntimeGenome, plus the `parent_region_id` of moved areas.
    /// Called only after a membership change succeeded.
    fn sync_regions_to_genome(&self, moved_areas: &[CorticalID]) {
        let mut guard = self.current_genome.write();
        let Some(genome) = guard.as_mut() else {
            warn!(
                target: "feagi-services",
                "[GENOME-UPDATE] No RuntimeGenome loaded - region membership updates will not persist to saved genome"
            );
            return;
        };
        let manager = self.connectome.read();
        for (rid, region) in genome.brain_regions.iter_mut() {
            let Some(live) = manager.get_brain_region(rid) else {
                continue;
            };
            region.cortical_areas = live.cortical_areas.clone();
            for key in [
                "designated_inputs",
                "designated_outputs",
                "inputs",
                "outputs",
            ] {
                match live.properties.get(key) {
                    Some(value) => {
                        region.properties.insert(key.to_string(), value.clone());
                    }
                    None => {
                        region.properties.remove(key);
                    }
                }
            }
            if let Some(parent) = live.properties.get("parent_region_id") {
                region
                    .properties
                    .insert("parent_region_id".to_string(), parent.clone());
            }
            copy_live_port_encoding(&manager, region, rid);
        }
        for id in moved_areas {
            let live = manager
                .get_cortical_area(id)
                .and_then(|a| a.properties.get("parent_region_id").cloned());
            if let (Some(value), Some(area)) = (live, genome.cortical_areas.get_mut(id)) {
                area.properties
                    .insert("parent_region_id".to_string(), value);
            }
        }
    }
}

fn resolve_non_overlapping_position(
    requested_position: (i32, i32, i32),
    area_width: usize,
    occupied_positions: &mut HashSet<(i32, i32, i32)>,
) -> ServiceResult<(i32, i32, i32)> {
    if !occupied_positions.contains(&requested_position) {
        occupied_positions.insert(requested_position);
        return Ok(requested_position);
    }

    let width_for_gap = area_width.max(1);
    let gap = width_for_gap.div_ceil(5).max(1); // ceil(20% of width)
    let step_usize = width_for_gap.saturating_add(gap);
    let step = i32::try_from(step_usize).map_err(|_| {
        ServiceError::InvalidInput(format!(
            "Unable to place cortical area: width {} creates horizontal step {} outside i32 range",
            area_width, step_usize
        ))
    })?;

    let mut candidate = requested_position;
    while occupied_positions.contains(&candidate) {
        candidate.0 = candidate.0.checked_add(step).ok_or_else(|| {
            ServiceError::InvalidInput(format!(
                "Unable to place cortical area: overflow while shifting x from {} by {}",
                candidate.0, step
            ))
        })?;
    }
    occupied_positions.insert(candidate);
    Ok(candidate)
}

fn io_unit_reference_from_cortical_id(cortical_id: &CorticalID) -> Option<[u8; 3]> {
    let bytes = cortical_id.as_bytes();
    if bytes[0] != b'i' && bytes[0] != b'o' {
        return None;
    }
    Some([bytes[1], bytes[2], bytes[3]])
}

fn io_coding_options_for_unit(cortical_id: &CorticalID) -> Option<IOCodingOptions> {
    let unit_ref = io_unit_reference_from_cortical_id(cortical_id)?;
    let is_input = cortical_id.as_bytes()[0] == b'i';

    let (accepted_type, allowed_frames) = if is_input {
        let unit = SensoryCorticalUnit::list_all()
            .iter()
            .find(|u| u.get_cortical_id_unit_reference() == unit_ref)?;
        (
            unit.get_accepted_wrapped_io_data_type(),
            unit.get_allowed_frame_change_handling(),
        )
    } else {
        let unit = MotorCorticalUnit::list_all()
            .iter()
            .find(|u| u.get_cortical_id_unit_reference() == unit_ref)?;
        (
            unit.get_accepted_wrapped_io_data_type(),
            unit.get_allowed_frame_change_handling(),
        )
    };

    let mut signage_options = Vec::new();
    let mut behavior_options = Vec::new();
    let mut coding_type_options = Vec::new();

    let io_flag = match cortical_id.extract_io_data_flag() {
        Ok(flag) => flag,
        Err(err) => {
            warn!(
                target: "feagi-services",
                "[IO-CODING] {} failed to extract io_flag: {} (accepted_type={})",
                cortical_id,
                err,
                accepted_type
            );
            return None;
        }
    };
    signage_options.push(io_flag.signage_label().to_string());

    let supports_frame_handling = !matches!(io_flag, IOCorticalAreaConfigurationFlag::Boolean);
    if supports_frame_handling {
        if let Some(frames) = allowed_frames {
            for frame in frames {
                behavior_options.push(frame.label().to_string());
            }
        } else {
            behavior_options.push("Absolute".to_string());
            behavior_options.push("Incremental".to_string());
        }
    } else {
        behavior_options.push("Not Applicable".to_string());
    }

    let supports_positioning = matches!(
        io_flag,
        IOCorticalAreaConfigurationFlag::Percentage(..)
            | IOCorticalAreaConfigurationFlag::Percentage2D(..)
            | IOCorticalAreaConfigurationFlag::Percentage3D(..)
            | IOCorticalAreaConfigurationFlag::Percentage4D(..)
            | IOCorticalAreaConfigurationFlag::SignedPercentage(..)
            | IOCorticalAreaConfigurationFlag::SignedPercentage2D(..)
            | IOCorticalAreaConfigurationFlag::SignedPercentage3D(..)
            | IOCorticalAreaConfigurationFlag::SignedPercentage4D(..)
    );
    if supports_positioning {
        coding_type_options.push("Linear".to_string());
        coding_type_options.push("Fractional".to_string());
    } else {
        coding_type_options.push("Not Applicable".to_string());
    }

    if signage_options.is_empty() {
        warn!(
            target: "feagi-services",
            "[IO-CODING] {} empty signage_options (accepted_type={}, io_flag={:?})",
            cortical_id,
            accepted_type,
            io_flag
        );
    }
    Some(IOCodingOptions {
        signage_options,
        behavior_options,
        coding_type_options,
    })
}

/// Update a cortical area's `cortical_mapping_dst` property in-place.
///
/// - When `mapping_data` is empty: remove the destination entry, and if the
///   container becomes empty remove `cortical_mapping_dst` entirely.
/// - When `mapping_data` is non-empty: insert/overwrite the destination entry.
fn rule_modulator_ids(rule: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    rule.get("modulators")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn update_cortical_mapping_dst_in_properties(
    properties: &mut HashMap<String, serde_json::Value>,
    dst_area_id: &str,
    mapping_data: &[serde_json::Value],
) -> ServiceResult<()> {
    if mapping_data.is_empty() {
        let Some(existing) = properties.get_mut("cortical_mapping_dst") else {
            return Ok(());
        };
        let Some(mapping_dst) = existing.as_object_mut() else {
            return Err(ServiceError::Backend(
                "cortical_mapping_dst is not a JSON object".to_string(),
            ));
        };

        mapping_dst.remove(dst_area_id);
        if mapping_dst.is_empty() {
            properties.remove("cortical_mapping_dst");
        }
        return Ok(());
    }

    let entry = properties
        .entry("cortical_mapping_dst".to_string())
        .or_insert_with(|| serde_json::json!({}));

    let Some(mapping_dst) = entry.as_object_mut() else {
        return Err(ServiceError::Backend(
            "cortical_mapping_dst is not a JSON object".to_string(),
        ));
    };

    mapping_dst.insert(dst_area_id.to_string(), serde_json::json!(mapping_data));
    Ok(())
}

fn get_cortical_mapping_dst_from_properties(
    properties: &HashMap<String, serde_json::Value>,
    dst_area_id: &str,
) -> Option<Vec<serde_json::Value>> {
    properties
        .get("cortical_mapping_dst")
        .and_then(|value| value.as_object())
        .and_then(|mapping_dst| mapping_dst.get(dst_area_id))
        .and_then(|value| value.as_array())
        .map(|rules| rules.to_vec())
}

fn mapping_rule_uses_morphology(rule: &serde_json::Value, morphology_id: &str) -> bool {
    if let Some(arr) = rule.as_array() {
        return arr.first().and_then(|v| v.as_str()) == Some(morphology_id);
    }
    if let Some(obj) = rule.as_object() {
        return obj.get("morphology_id").and_then(|v| v.as_str()) == Some(morphology_id);
    }
    false
}

fn collect_morphology_usage_pairs(
    genome: &feagi_evolutionary::RuntimeGenome,
    morphology_id: &str,
) -> Vec<(String, String)> {
    let mut usage_pairs: HashSet<(String, String)> = HashSet::new();

    for (src_id, area) in &genome.cortical_areas {
        let Some(mapping_dst) = area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|value| value.as_object())
        else {
            continue;
        };

        for (dst_id, rules_value) in mapping_dst {
            let Some(rule_array) = rules_value.as_array() else {
                continue;
            };

            if rule_array
                .iter()
                .any(|rule| mapping_rule_uses_morphology(rule, morphology_id))
            {
                usage_pairs.insert((src_id.as_base_64(), dst_id.clone()));
            }
        }
    }

    let mut ordered_pairs: Vec<(String, String)> = usage_pairs.into_iter().collect();
    ordered_pairs.sort();
    ordered_pairs
}

fn collect_morphology_usage_pairs_from_area_infos(
    area_infos: &[CorticalAreaInfo],
    morphology_id: &str,
) -> Vec<(String, String)> {
    let mut usage_pairs: HashSet<(String, String)> = HashSet::new();

    for area_info in area_infos {
        let Some(mapping_dst) = area_info
            .properties
            .get("cortical_mapping_dst")
            .and_then(|value| value.as_object())
        else {
            continue;
        };

        for (dst_id, rules_value) in mapping_dst {
            let Some(rule_array) = rules_value.as_array() else {
                continue;
            };

            if rule_array
                .iter()
                .any(|rule| mapping_rule_uses_morphology(rule, morphology_id))
            {
                usage_pairs.insert((area_info.cortical_id.clone(), dst_id.clone()));
            }
        }
    }

    let mut ordered_pairs: Vec<(String, String)> = usage_pairs.into_iter().collect();
    ordered_pairs.sort();
    ordered_pairs
}

fn parse_cortical_id_flexible(raw_id: &str) -> Result<CorticalID, String> {
    if let Ok(parsed) = CorticalID::try_from_base_64(raw_id) {
        return Ok(parsed);
    }
    if let Ok(parsed) = CorticalID::try_from_legacy_ascii(raw_id) {
        return Ok(parsed);
    }
    Err(format!(
        "Unable to parse cortical ID '{}' as base64 or legacy ASCII format",
        raw_id
    ))
}

/// Recursively replace morphology_id in JSON values.
///
/// Handles object format `{"morphology_id": "x", ...}` and array format
/// `["morphology_id", scalar, ...]` where morphology_id is the first element.
fn replace_morphology_id_in_value(
    value: &mut Value,
    old_id: &str,
    new_id: &str,
    replaced_count: &mut usize,
) {
    match value {
        Value::Object(obj) => {
            if let Some(morphology_id) = obj.get_mut("morphology_id") {
                if morphology_id.as_str() == Some(old_id) {
                    *morphology_id = Value::String(new_id.to_string());
                    *replaced_count += 1;
                }
            }
            if let Some(mapper_morphology) = obj.get_mut("mapper_morphology") {
                if mapper_morphology.as_str() == Some(old_id) {
                    *mapper_morphology = Value::String(new_id.to_string());
                    *replaced_count += 1;
                }
            }
            for child in obj.values_mut() {
                replace_morphology_id_in_value(child, old_id, new_id, replaced_count);
            }
        }
        Value::Array(arr) => {
            if let Some(first) = arr.first_mut() {
                if first.as_str() == Some(old_id) {
                    *first = Value::String(new_id.to_string());
                    *replaced_count += 1;
                }
            }
            for child in arr.iter_mut() {
                replace_morphology_id_in_value(child, old_id, new_id, replaced_count);
            }
        }
        _ => {}
    }
}

/// Default implementation of ConnectomeService
pub struct ConnectomeServiceImpl {
    connectome: Arc<RwLock<ConnectomeManager>>,
    /// Currently loaded genome (source of truth for genome persistence)
    /// Shared with GenomeServiceImpl to ensure cortical mappings are saved
    current_genome: Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    /// Shared with GenomeServiceImpl so connectome import bumps health_check `genome_num`.
    genome_load_counter: Option<Arc<RwLock<i32>>>,
    /// Shared with GenomeServiceImpl so connectome import updates `genome_timestamp`.
    genome_load_timestamp: Option<Arc<RwLock<Option<i64>>>>,
    /// Optional reference to RuntimeService for accessing NPU (for connectome I/O)
    #[cfg(feature = "connectome-io")]
    runtime_service: Arc<RwLock<Option<Arc<dyn crate::traits::RuntimeService + Send + Sync>>>>,
    /// Optional burst runner for refreshing cortical_id cache
    burst_runner: Option<Arc<RwLock<BurstLoopRunner>>>,
}

/// Longest a read of the connectome waits for a writer before answering 503.
const CONNECTOME_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

impl ConnectomeServiceImpl {
    /// Build one area's `CorticalAreaInfo` from an already locked manager and precomputed
    /// `(incoming, outgoing)` synapse counts. Shared by `get_cortical_area` (one area) and
    /// `list_cortical_areas` (all areas, counts from a single scan).
    fn build_cortical_area_info(
        manager: &ConnectomeManager,
        cortical_id: &str,
        cortical_id_typed: &CorticalID,
        (incoming_synapse_count, outgoing_synapse_count): (usize, usize),
    ) -> ServiceResult<CorticalAreaInfo> {
        let area = manager
            .get_cortical_area(cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })?;

        let cortical_idx =
            manager
                .get_cortical_idx(cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;

        let neuron_count = manager.get_neuron_count_in_area(cortical_id_typed);
        let synapse_count = outgoing_synapse_count;

        // Get cortical_group from the area (uses cortical_type_new if available)
        let cortical_group = area.get_cortical_group();

        // Note: decode_cortical_id removed - IPU/OPU metadata now in CorticalID
        let memory_props = {
            use feagi_evolutionary::extract_memory_properties;
            extract_memory_properties(&area.properties)
        };

        let cortical_bytes = cortical_id_typed.as_bytes();
        let is_io_area = cortical_bytes[0] == b'i' || cortical_bytes[0] == b'o';
        let io_flag = if is_io_area {
            cortical_id_typed
                .extract_io_data_flag()
                .ok()
                .or(match &area.cortical_type {
                    CorticalAreaType::BrainInput(flag) | CorticalAreaType::BrainOutput(flag) => {
                        Some(*flag)
                    }
                    _ => None,
                })
        } else {
            None
        };
        let cortical_subtype = if is_io_area {
            String::from_utf8(cortical_bytes[0..4].to_vec()).ok()
        } else {
            None
        };
        // CorticalSubUnitIndex in flag bits 4-7; CorticalUnitIndex as LE u16 in bytes 6-7.
        let subunit_id = if is_io_area {
            Some(*cortical_id_typed.io_cortical_sub_unit_index())
        } else {
            None
        };
        let cortical_unit_index = if is_io_area {
            Some(*cortical_id_typed.io_cortical_unit_index())
        } else {
            None
        };
        let coding_signage = io_flag
            .as_ref()
            .map(|flag| flag.signage_label().to_string());
        let coding_behavior = io_flag
            .as_ref()
            .map(|flag| flag.behavior_label().to_string());
        let coding_type = io_flag
            .as_ref()
            .map(|flag| flag.coding_type_label().to_string());
        let coding_options = if is_io_area {
            io_coding_options_for_unit(cortical_id_typed)
        } else {
            None
        };
        if is_io_area {
            if let Some(opts) = &coding_options {
                trace!(
                    target: "feagi-services",
                    "[IO-CODING] {} options signage={:?} behavior={:?} type={:?} io_flag={:?}",
                    cortical_id,
                    opts.signage_options,
                    opts.behavior_options,
                    opts.coding_type_options,
                    io_flag
                );
            } else {
                warn!(
                    target: "feagi-services",
                    "[IO-CODING] {} options missing (io_flag={:?})",
                    cortical_id,
                    io_flag
                );
            }
        }

        let name = if area.name.is_empty()
            || area.name == area.cortical_id.to_string()
            || is_raw_io_unit_placeholder(&area.name, &area.cortical_id)
        {
            derive_friendly_cortical_name(&area.cortical_id).unwrap_or_else(|| area.name.clone())
        } else {
            area.name.clone()
        };

        let mut filtered_properties = area.properties.clone();
        let duplicate_keys: HashSet<&str> = [
            "coordinates_3d",
            "cortical_dimensions",
            "cortical_dimensions_per_device",
            "cortical_group",
            "group_id",
            "sub_group_id",
            "neurons_per_voxel",
            "firing_threshold",
            "firing_threshold_increment_x",
            "firing_threshold_increment_y",
            "firing_threshold_increment_z",
            "firing_threshold_limit",
            "consecutive_fire_count",
            "refractory_period",
            "snooze_period",
            "leak_coefficient",
            "leak_variability",
            "neuron_constant_leak",
            "mp_charge_accumulation",
            "mp_driven_psp",
            "neuron_excitability",
            "postsynaptic_current",
            "postsynaptic_current_max",
            "degeneration",
            "plasticity_constant",
            "psp_uniform_distribution",
            "init_lifespan",
            "lifespan_growth_rate",
            "longterm_mem_threshold",
            "visible",
        ]
        .into_iter()
        .collect();
        filtered_properties.retain(|key, _| !duplicate_keys.contains(key.as_str()));

        Ok(CorticalAreaInfo {
            memory_neurons_removed: None,
            cortical_id: cortical_id.to_string(),
            cortical_id_s: area.cortical_id.to_string(), // Human-readable ASCII string
            cortical_idx,
            name,
            dimensions: (
                area.dimensions.width as usize,
                area.dimensions.height as usize,
                area.dimensions.depth as usize,
            ),
            position: area.position.into(), // Convert GenomeCoordinate3D to (i32, i32, i32)
            area_type: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            cortical_group: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            // Determine cortical_type based on properties
            cortical_type: {
                if memory_props.is_some() {
                    "memory".to_string()
                } else if let Some(group) = &cortical_group {
                    match group.as_str() {
                        "IPU" => "sensory".to_string(),
                        "OPU" => "motor".to_string(),
                        "CORE" => "core".to_string(),
                        "MEMORY" => "memory".to_string(),
                        _ => "custom".to_string(),
                    }
                } else {
                    "custom".to_string()
                }
            },
            neuron_count,
            synapse_count,
            incoming_synapse_count,
            outgoing_synapse_count,
            // All neural parameters come from the actual CorticalArea struct
            visible: area.visible(),
            sub_group: area.sub_group(),
            neurons_per_voxel: area.neurons_per_voxel(),
            // Use get_f64_property to avoid f32 precision loss on the API response path.
            // The f32 trait methods (firing_threshold(), leak_coefficient(), etc.) are kept
            // for the NPU burst-engine path where f32 performance matters.
            postsynaptic_current: area.get_f64_property("postsynaptic_current", 1.0),
            postsynaptic_current_max: area.get_f64_property("postsynaptic_current_max", 0.0),
            plasticity_constant: area.get_f64_property("plasticity_constant", 0.0),
            degeneration: area.get_f64_property("degeneration", 0.0),
            psp_uniform_distribution: area.psp_uniform_distribution(),
            mp_driven_psp: area.mp_driven_psp(),
            firing_threshold: area.get_f64_property("firing_threshold", 1.0),
            firing_threshold_increment: [
                area.get_f64_property("firing_threshold_increment_x", 0.0),
                area.get_f64_property("firing_threshold_increment_y", 0.0),
                area.get_f64_property("firing_threshold_increment_z", 0.0),
            ],
            firing_threshold_limit: area.get_f64_property("firing_threshold_limit", 0.0),
            consecutive_fire_count: area.consecutive_fire_count(),
            snooze_period: area.snooze_period() as u32,
            refractory_period: area.refractory_period() as u32,
            leak_coefficient: area.get_f64_property("leak_coefficient", 0.0),
            leak_variability: area.get_f64_property("leak_variability", 0.0),
            constant_leak: area.get_f64_property("neuron_constant_leak", 0.0),
            mp_charge_accumulation: area.mp_charge_accumulation(),
            neuron_excitability: area.get_f64_property("neuron_excitability", 1.0),
            burst_engine_active: area.burst_engine_active(),
            init_lifespan: memory_props
                .as_ref()
                .map(|p| p.init_lifespan)
                .unwrap_or_else(|| area.init_lifespan()),
            lifespan_growth_rate: memory_props
                .as_ref()
                .map(|p| p.lifespan_growth_rate as f64)
                .unwrap_or_else(|| area.get_f64_property("lifespan_growth_rate", 0.0)),
            longterm_mem_threshold: memory_props
                .as_ref()
                .map(|p| p.longterm_threshold)
                .unwrap_or_else(|| area.longterm_mem_threshold()),
            temporal_depth: memory_props.as_ref().map(|p| p.temporal_depth.max(1)),
            mp_learning_enabled: memory_props.as_ref().map(|p| p.mp_learning_enabled),
            mp_change_mode: memory_props
                .as_ref()
                .map(|p| p.mp_change_mode.as_str().to_string()),
            mp_delta_quantization: memory_props.as_ref().map(|p| p.mp_delta_quantization),
            mp_ratio_quantization: memory_props.as_ref().map(|p| p.mp_ratio_quantization),
            memory_neuron_cap: memory_props.as_ref().map(|p| p.memory_neuron_cap),
            ltm_eviction: memory_props
                .as_ref()
                .map(|p| p.ltm_eviction.as_str().to_string()),
            replay_trigger: memory_props
                .as_ref()
                .map(|p| p.replay_trigger.as_str().to_string()),
            capture_max_bursts: memory_props.as_ref().and_then(|p| p.capture_max_bursts),
            properties: filtered_properties,
            // IPU/OPU-specific decoded fields (only populated for IPU/OPU areas)
            cortical_subtype,
            encoding_type: coding_behavior.clone(),
            encoding_format: coding_type.clone(),
            unit_id: cortical_unit_index,
            subunit_id,
            group_id: cortical_unit_index,
            coding_signage,
            coding_behavior,
            coding_type,
            coding_options,
            parent_region_id: manager.get_parent_region_id_for_area(cortical_id_typed),
            // Extract dev_count and cortical_dimensions_per_device from properties for IPU/OPU
            dev_count: area.properties.get("dev_count").and_then(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .or_else(|| v.as_f64().map(|n| n as usize))
                    .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
            }),
            cortical_dimensions_per_device: {
                // Try to get from properties first
                let from_properties = area
                    .properties
                    .get("cortical_dimensions_per_device")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        if arr.len() == 3 {
                            Some((
                                arr[0].as_u64()? as usize,
                                arr[1].as_u64()? as usize,
                                arr[2].as_u64()? as usize,
                            ))
                        } else {
                            None
                        }
                    });

                // If not in properties, compute from dimensions and dev_count for IPU/OPU areas
                if from_properties.is_none() {
                    if let Some(dev_count) = area.properties.get("dev_count").and_then(|v| {
                        v.as_u64()
                            .map(|n| n as usize)
                            .or_else(|| v.as_f64().map(|n| n as usize))
                            .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
                    }) {
                        let total_width = area.dimensions.width as usize;
                        let height = area.dimensions.height as usize;
                        let depth = area.dimensions.depth as usize;
                        total_width
                            .checked_div(dev_count)
                            .map(|w| (w, height, depth))
                    } else {
                        from_properties
                    }
                } else {
                    from_properties
                }
            },
            sensory_hold_last_frame: crate::types::sensory_hold_last_frame_for_info(
                &area.cortical_id,
                &area.properties,
            ),
            visualization_voxel_granularity: {
                // Default is 1x1x1 if not in properties (user-driven, not stored)
                // Handle both integer and float JSON values
                area.properties
                    .get("visualization_voxel_granularity")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        if arr.len() == 3 {
                            let x_opt = arr[0]
                                .as_u64()
                                .or_else(|| arr[0].as_f64().map(|f| f as u64));
                            let y_opt = arr[1]
                                .as_u64()
                                .or_else(|| arr[1].as_f64().map(|f| f as u64));
                            let z_opt = arr[2]
                                .as_u64()
                                .or_else(|| arr[2].as_f64().map(|f| f as u64));
                            if let (Some(x), Some(y), Some(z)) = (x_opt, y_opt, z_opt) {
                                Some((x as u32, y as u32, z as u32))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .or(Some((1, 1, 1))) // Default is 1x1x1
            },
        })
    }

    /// Read-lock the connectome, waiting up to [`CONNECTOME_READ_WAIT`] for a brief writer.
    /// Times out as `ServiceError::Unavailable` (HTTP 503) instead of failing on first contention.
    fn read_connectome_bounded(
        &self,
    ) -> ServiceResult<parking_lot::RwLockReadGuard<'_, ConnectomeManager>> {
        self.connectome
            .try_read_for(CONNECTOME_READ_WAIT)
            .ok_or_else(|| {
                warn!(target: "feagi-services", "ConnectomeManager still write-locked after {:?}", CONNECTOME_READ_WAIT);
                ServiceError::Unavailable(format!(
                    "ConnectomeManager is busy (write lock held for over {} s); retry shortly",
                    CONNECTOME_READ_WAIT.as_secs()
                ))
            })
    }

    pub fn new(
        connectome: Arc<RwLock<ConnectomeManager>>,
        current_genome: Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    ) -> Self {
        Self {
            connectome,
            current_genome,
            genome_load_counter: None,
            genome_load_timestamp: None,
            #[cfg(feature = "connectome-io")]
            runtime_service: Arc::new(RwLock::new(None)),
            burst_runner: None,
        }
    }

    /// Share GenomeService load counter/timestamp so BV sees connectome import as a new genome.
    pub fn set_genome_load_signals(
        &mut self,
        counter: Arc<RwLock<i32>>,
        timestamp: Arc<RwLock<Option<i64>>>,
    ) {
        self.genome_load_counter = Some(counter);
        self.genome_load_timestamp = Some(timestamp);
    }

    /// Removes modulators whose adopted driver is `area_id`, with their subscriptions.
    fn drop_modulators_adopting(&self, area_id: &CorticalID) -> ServiceResult<()> {
        let dropped: Vec<String> = {
            let mut genome = self.current_genome.write();
            let Some(genome) = genome.as_mut() else {
                return Ok(());
            };
            let ids: Vec<String> = genome
                .modulators
                .iter()
                .filter(|(_, instance)| {
                    instance.adopts_driver() && instance.driver_cortical_id == *area_id
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                crate::impls::genome_service_impl::strip_modulator_subscriptions(genome, id);
                genome.modulators.remove(id);
            }
            ids
        };
        if dropped.is_empty() {
            return Ok(());
        }
        for id in &dropped {
            let mut manager = self.connectome.write();
            crate::impls::genome_service_impl::rewrite_runtime_classifier_sources(
                &mut manager,
                id,
                None,
            );
            crate::impls::genome_service_impl::rewrite_runtime_area_modulator_ids(
                &mut manager,
                id,
                None,
            );
        }
        // Lock order (see `feagi_services::lock_order`): genome before connectome.
        let genome = self.current_genome.read();
        let manager = self.connectome.read();
        for id in &dropped {
            manager
                .remove_modulator_from_runtime(id)
                .map_err(|err| ServiceError::Backend(err.to_string()))?;
        }
        if manager.get_npu().is_none() {
            return Ok(());
        }
        let Some(genome) = genome.as_ref() else {
            return Ok(());
        };
        manager
            .sync_modulators_from_genome(genome)
            .map_err(|e| ServiceError::Backend(format!("Failed to sync modulators: {}", e)))
    }

    /// Push the imported genome's modulator bindings, area subscriptions, spike-train areas and
    /// homeostatic leak areas into the NPU after a full snapshot apply (no-op without an NPU or genome).
    #[cfg(feature = "connectome-io")]
    fn sync_modulators_after_full_import(&self) -> ServiceResult<()> {
        // Lock order (see `feagi_services::lock_order`): genome before connectome.
        let genome = self.current_genome.read();
        let manager = self.connectome.read();
        if manager.get_npu().is_none() {
            return Ok(());
        }
        let Some(genome) = genome.as_ref() else {
            return Ok(());
        };
        manager
            .sync_modulators_from_genome(genome)
            .map_err(|e| ServiceError::Backend(format!("Failed to sync modulators: {}", e)))
    }

    /// Increment `genome_num` and stamp `genome_timestamp` after a successful connectome import.
    fn record_connectome_as_genome_load(&self) {
        let Some(counter) = &self.genome_load_counter else {
            warn!(
                target: "feagi-services",
                "Connectome import finished without a shared genome_load_counter; Brain Visualizer will not see genome_num change"
            );
            return;
        };
        let Some(timestamp) = &self.genome_load_timestamp else {
            warn!(
                target: "feagi-services",
                "Connectome import finished without a shared genome_load_timestamp; Brain Visualizer will not see genome_timestamp change"
            );
            return;
        };
        let genome_num = {
            let mut value = counter.write();
            *value += 1;
            *value
        };
        let genome_timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64);
        *timestamp.write() = genome_timestamp;
        info!(
            target: "feagi-services",
            "Connectome import recorded as genome load #{}, timestamp: {:?}",
            genome_num,
            genome_timestamp
        );
    }

    /// Set the burst runner for cache refresh
    pub fn set_burst_runner(&mut self, burst_runner: Arc<RwLock<BurstLoopRunner>>) {
        self.burst_runner = Some(burst_runner);
    }

    /// Drop published activity that still belongs to the previous brain.
    fn clear_published_activity(&self) {
        if let Some(ref burst_runner) = self.burst_runner {
            burst_runner.read().clear_cached_fire_queue();
        }
        feagi_npu_burst_engine::BurstTaps::instance().clear();
    }

    /// Set the burst engine to the simulation timestep stored in a restored genome.
    ///
    /// Genome upload already does this. Connectome restore is the path a running
    /// experiment uses, and the engine otherwise stays on the process configuration
    /// timestep. A service with no burst runner has no engine to update.
    fn apply_restored_genome_burst_frequency(
        &self,
        simulation_timestep_s: f64,
    ) -> ServiceResult<()> {
        if !simulation_timestep_s.is_finite() || simulation_timestep_s <= 0.0 {
            return Err(ServiceError::InvalidInput(format!(
                "Restored genome simulation_timestep must be finite and > 0, got {simulation_timestep_s}"
            )));
        }
        let Some(ref burst_runner) = self.burst_runner else {
            warn!(
                target: "feagi-services",
                "Connectome import restored simulation_timestep {simulation_timestep_s} s but no burst runner is connected, so the burst frequency was not updated"
            );
            return Ok(());
        };
        let frequency_hz = 1.0 / simulation_timestep_s;
        info!(
            target: "feagi-services",
            "Applying restored genome burst frequency: {frequency_hz} Hz ({simulation_timestep_s} s timestep)"
        );
        burst_runner.write().set_frequency(frequency_hz);
        Ok(())
    }

    /// Refresh cortical_id cache in burst runner
    fn refresh_burst_runner_cache(&self) {
        if let Some(ref burst_runner) = self.burst_runner {
            let manager = self.connectome.read();
            let mappings = manager.get_all_cortical_idx_to_id_mappings();
            let chunk_sizes = manager.get_all_visualization_granularities();
            let hold_areas = manager.get_sensory_hold_areas();
            let mapping_count = mappings.len();
            let burst_runner_write = burst_runner.write();
            burst_runner_write.refresh_cortical_id_mappings(mappings);
            burst_runner_write.refresh_visualization_granularities(chunk_sizes);
            burst_runner_write.refresh_sensory_hold_areas(hold_areas);
            debug!(target: "feagi-services", "Refreshed burst runner cache with {} cortical areas", mapping_count);
        }
    }

    /// Set the runtime service (required for connectome export/import)
    ///
    /// This must be called after creating ConnectomeServiceImpl to enable
    /// connectome I/O operations.
    #[cfg(feature = "connectome-io")]
    pub fn set_runtime_service(
        &self,
        runtime_service: Arc<dyn crate::traits::RuntimeService + Send + Sync>,
    ) {
        *self.runtime_service.write() = Some(runtime_service);
        info!(target: "feagi-services", "RuntimeService connected to ConnectomeService for connectome I/O");
    }

    /// Convert RegionType enum to string
    fn region_type_to_string(region_type: &RegionType) -> String {
        match region_type {
            RegionType::Undefined => "Undefined".to_string(),
        }
    }

    /// Convert string to RegionType enum
    fn string_to_region_type(s: &str) -> Result<RegionType, ServiceError> {
        match s {
            "Undefined" | "Sensory" | "Motor" | "Memory" | "Custom" => Ok(RegionType::Undefined),
            _ => Err(ServiceError::InvalidInput(format!(
                "Invalid region type: {}",
                s
            ))),
        }
    }

    /// Replace connectome metadata (areas, regions, morphologies, classifiers) from a RuntimeGenome.
    fn apply_runtime_genome_to_connectome(
        &self,
        genome: &feagi_evolutionary::RuntimeGenome,
    ) -> ServiceResult<()> {
        let mut manager = self.connectome.write();

        let genome_area_ids: HashSet<CorticalID> = genome.cortical_areas.keys().copied().collect();
        let live_ids: Vec<CorticalID> = manager
            .get_cortical_area_ids()
            .into_iter()
            .copied()
            .collect();
        for id in live_ids {
            // An area the genome does not have, or one whose index differs from the index the
            // genome stores for it, is removed and re-added with the stored index.
            let moved = genome.cortical_areas.get(&id).is_some_and(|area| {
                area.cortical_idx != 0 && manager.get_cortical_idx(&id) != Some(area.cortical_idx)
            });
            if !genome_area_ids.contains(&id) || moved {
                manager.remove_cortical_area(&id).map_err(|e| {
                    ServiceError::Backend(format!("Failed to remove stale cortical area: {}", e))
                })?;
            }
        }
        // Core areas first, then stored indices ascending, then the rest by id, so the
        // indices of areas without a stored one do not depend on map order.
        let mut ordered_areas: Vec<(&CorticalID, &CorticalArea)> =
            genome.cortical_areas.iter().collect();
        ordered_areas.sort_by_key(|(id, area)| {
            feagi_brain_development::neuroembryogenesis::registration_order_key(id, area)
        });
        manager.seed_next_cortical_idx_from_areas();
        for (id, area) in ordered_areas {
            if manager.get_cortical_area(id).is_some() {
                if let Some(existing) = manager.get_cortical_area_mut(id) {
                    *existing = area.clone();
                }
            } else {
                manager.add_cortical_area(area.clone()).map_err(|e| {
                    ServiceError::Backend(format!("Failed to add cortical area: {}", e))
                })?;
            }
        }

        let genome_morph_ids: HashSet<String> =
            genome.morphologies.morphology_ids().into_iter().collect();
        let live_morph_ids: Vec<String> = manager.get_morphologies().morphology_ids();
        for morph_id in live_morph_ids {
            if !genome_morph_ids.contains(&morph_id) {
                manager.remove_morphology(&morph_id);
            }
        }
        for (morph_id, morph) in genome.morphologies.iter() {
            manager.upsert_morphology(morph_id.clone(), morph.clone());
        }

        // Full import replaces the hierarchy. Incremental `remove_brain_region`
        // cannot delete the live root, so a saved essential-genome connectome
        // (different auto-generated root UUID) previously failed here.
        manager.clear_brain_regions();

        let mut pending: Vec<(String, feagi_structures::genomic::BrainRegion)> = genome
            .brain_regions
            .iter()
            .map(|(id, region)| (id.clone(), region.clone()))
            .collect();
        let mut safety = pending.len() + 1;
        while !pending.is_empty() {
            if safety == 0 {
                return Err(ServiceError::Backend(
                    "Brain region parent cycle during connectome import".to_string(),
                ));
            }
            safety -= 1;
            let mut next = Vec::new();
            for (id, region) in pending {
                let parent = region
                    .properties
                    .get("parent_region_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if manager.get_brain_region(&id).is_some() {
                    if let Some(existing) = manager.get_brain_region_mut(&id) {
                        *existing = region;
                    }
                    continue;
                }
                let parent_ready = match &parent {
                    None => true,
                    Some(pid) => manager.get_brain_region(pid).is_some(),
                };
                if parent_ready {
                    manager.add_brain_region(region, parent).map_err(|e| {
                        ServiceError::Backend(format!("Failed to add brain region: {}", e))
                    })?;
                } else {
                    next.push((id, region));
                }
            }
            pending = next;
        }

        // Genome load writes the classifier registry and projects it onto kernel
        // memory (`classifier_role`, field scan twins). Full connectome import
        // must do the same or the saved assembly comes back as kernel memory only.
        manager.replace_classifiers(genome.classifiers.clone());
        manager.replace_io_plates(genome.io_plates.clone());
        // A scope drop unwired the live areas; the genome being imported is not rewritten here.
        let _ = manager.take_unwired_io_mappings();
        for classifier in genome.classifiers.values() {
            let accepted = classifier_areas_allowed_in_region(
                &manager,
                &classifier.parent_region_id,
                classifier.owned_area_ids(),
            );
            if let Some(region) = manager.get_brain_region_mut(&classifier.parent_region_id) {
                for cortical_id in accepted {
                    region.add_area(cortical_id);
                }
            }
        }
        manager.apply_loaded_classifier_assemblies();

        Ok(())
    }

    /// Reset learned weights of mapping `src -> dst` (areas already known to exist).
    ///
    /// The rule/index lookup happens under the connectome read lock, which is released before
    /// the NPU mutex is taken (same discipline as `reset_cortical_area_states`).
    fn reset_mapping_weights_resolved(
        &self,
        src_id: &CorticalID,
        dst_id: &CorticalID,
    ) -> ServiceResult<MappingWeightsResetInfo> {
        let (weight, src_idx, dst_idx, npu_arc) = {
            let manager = self.connectome.read();
            let weight = manager
                .mapping_initial_weight(src_id, dst_id)
                .map_err(ServiceError::from)?
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalMapping".to_string(),
                    id: format!("{} -> {}", src_id.as_base_64(), dst_id.as_base_64()),
                })?;
            let src_idx =
                manager
                    .get_cortical_idx(src_id)
                    .ok_or_else(|| ServiceError::NotFound {
                        resource: "CorticalArea".to_string(),
                        id: src_id.as_base_64(),
                    })?;
            let dst_idx =
                manager
                    .get_cortical_idx(dst_id)
                    .ok_or_else(|| ServiceError::NotFound {
                        resource: "CorticalArea".to_string(),
                        id: dst_id.as_base_64(),
                    })?;
            let npu_arc = manager.get_npu().cloned().ok_or_else(|| {
                ServiceError::Backend("NPU not connected to ConnectomeManager".to_string())
            })?;
            (weight, src_idx, dst_idx, npu_arc)
        };
        let synapses_reset = {
            let mut npu = npu_arc
                .lock()
                .map_err(|e| ServiceError::Backend(format!("Failed to lock NPU: {e}")))?;
            npu.reset_mapping_synapse_weights(src_idx, dst_idx, weight)
        };
        info!(
            target: "feagi-services",
            "Reset weights {} -> {}: {} synapses set to {}",
            src_id.as_base_64(),
            dst_id.as_base_64(),
            synapses_reset,
            weight
        );
        Ok(MappingWeightsResetInfo {
            synapses_reset,
            weight,
        })
    }
}

#[async_trait]
impl ConnectomeService for ConnectomeServiceImpl {
    // ========================================================================
    // CORTICAL AREA OPERATIONS
    // ========================================================================

    async fn create_cortical_area(
        &self,
        params: CreateCorticalAreaParams,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services","Creating cortical area: {}", params.cortical_id);

        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(&params.cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        // Get cortical area type from the cortical ID
        let area_type = cortical_id_typed.as_cortical_type().map_err(|e| {
            ServiceError::InvalidInput(format!("Failed to determine cortical area type: {}", e))
        })?;

        let mut occupied_positions: HashSet<(i32, i32, i32)> = {
            let manager = self.connectome.read();
            manager
                .get_cortical_area_ids()
                .iter()
                .filter_map(|id| manager.get_cortical_area(id))
                .map(|area| (area.position.x, area.position.y, area.position.z))
                .collect()
        };
        let requested_position = params.position;
        let resolved_position = resolve_non_overlapping_position(
            requested_position,
            params.dimensions.0,
            &mut occupied_positions,
        )?;
        if resolved_position != requested_position {
            info!(
                target: "feagi-services",
                "Adjusted cortical area position to avoid overlap: id={} requested=({},{},{}) resolved=({},{},{}) width={} gap_rule=20pct",
                params.cortical_id,
                requested_position.0,
                requested_position.1,
                requested_position.2,
                resolved_position.0,
                resolved_position.1,
                resolved_position.2,
                params.dimensions.0
            );
        }

        // Create CorticalArea
        let mut area = CorticalArea::new(
            cortical_id_typed,
            0, // Auto-assigned by ConnectomeManager
            params.name.clone(),
            CorticalAreaDimensions::new(
                params.dimensions.0 as u32,
                params.dimensions.1 as u32,
                params.dimensions.2 as u32,
            )?,
            resolved_position.into(), // Convert (i32, i32, i32) to GenomeCoordinate3D
            area_type,
        )?;

        // Set the cortical type
        // Note: cortical_type_new field removed - type is encoded in CorticalID

        // Apply all neural parameters from params
        if let Some(visible) = params.visible {
            area.add_property_mut("visible".to_string(), serde_json::json!(visible));
        }
        if let Some(sub_group) = params.sub_group {
            area.add_property_mut("sub_group".to_string(), serde_json::json!(sub_group));
        }
        if let Some(neurons_per_voxel) = params.neurons_per_voxel {
            area.add_property_mut(
                "neurons_per_voxel".to_string(),
                serde_json::json!(neurons_per_voxel),
            );
        }
        if let Some(postsynaptic_current) = params.postsynaptic_current {
            area.add_property_mut(
                "postsynaptic_current".to_string(),
                serde_json::json!(postsynaptic_current),
            );
        }
        if let Some(plasticity_constant) = params.plasticity_constant {
            area.add_property_mut(
                "plasticity_constant".to_string(),
                serde_json::json!(plasticity_constant),
            );
        }
        if let Some(degeneration) = params.degeneration {
            area.add_property_mut("degeneration".to_string(), serde_json::json!(degeneration));
        }
        if let Some(psp_uniform_distribution) = params.psp_uniform_distribution {
            area.add_property_mut(
                "psp_uniform_distribution".to_string(),
                serde_json::json!(psp_uniform_distribution),
            );
        }
        if let Some(firing_threshold_increment) = params.firing_threshold_increment {
            // Scalar value applies uniformly to all three spatial axes.
            // Must be stored as _x/_y/_z so neuroembryogenesis can apply the gradient.
            area.add_property_mut(
                "firing_threshold_increment_x".to_string(),
                serde_json::json!(firing_threshold_increment),
            );
            area.add_property_mut(
                "firing_threshold_increment_y".to_string(),
                serde_json::json!(firing_threshold_increment),
            );
            area.add_property_mut(
                "firing_threshold_increment_z".to_string(),
                serde_json::json!(firing_threshold_increment),
            );
        }
        if let Some(firing_threshold_limit) = params.firing_threshold_limit {
            area.add_property_mut(
                "firing_threshold_limit".to_string(),
                serde_json::json!(firing_threshold_limit),
            );
        }
        if let Some(consecutive_fire_count) = params.consecutive_fire_count {
            area.add_property_mut(
                "consecutive_fire_limit".to_string(),
                serde_json::json!(consecutive_fire_count),
            );
        }
        if let Some(snooze_period) = params.snooze_period {
            area.add_property_mut(
                "snooze_period".to_string(),
                serde_json::json!(snooze_period),
            );
        }
        if let Some(refractory_period) = params.refractory_period {
            area.add_property_mut(
                "refractory_period".to_string(),
                serde_json::json!(refractory_period),
            );
        }
        if let Some(leak_coefficient) = params.leak_coefficient {
            area.add_property_mut(
                "leak_coefficient".to_string(),
                serde_json::json!(leak_coefficient),
            );
        }
        if let Some(leak_variability) = params.leak_variability {
            area.add_property_mut(
                "leak_variability".to_string(),
                serde_json::json!(leak_variability),
            );
        }
        if let Some(constant_leak) = params.neuron_constant_leak {
            area.add_property_mut(
                "neuron_constant_leak".to_string(),
                serde_json::json!(constant_leak),
            );
        }
        if let Some(burst_engine_active) = params.burst_engine_active {
            area.add_property_mut(
                "burst_engine_active".to_string(),
                serde_json::json!(burst_engine_active),
            );
        }

        // Extract parent_region_id before moving properties
        let parent_region_id = params
            .properties
            .as_ref()
            .and_then(|props| props.get("parent_region_id"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let is_memory_area = matches!(area_type, CorticalAreaType::Memory(_));
        if is_memory_area {
            let merged =
                merge_memory_area_properties(area.properties.clone(), params.properties.as_ref());
            area.properties = merged;
        } else if let Some(properties) = params.properties {
            area.properties = properties;
        }

        // Add to connectome
        self.connectome
            .write()
            .add_cortical_area(area)
            .map_err(ServiceError::from)?;

        // Refresh burst runner cache after creating area
        self.refresh_burst_runner_cache();

        // CRITICAL: If parent_region_id is specified, add this cortical area
        // to the parent brain region's cortical_areas set so it persists in genome
        if let Some(region_id) = parent_region_id {
            let mut manager = self.connectome.write();
            if let Some(region) = manager.get_brain_region_mut(&region_id) {
                region.add_area(cortical_id_typed);
                info!(target: "feagi-services",
                    "Added cortical area {} to parent region {}",
                    params.cortical_id, region_id
                );
            } else {
                warn!(target: "feagi-services",
                    "Parent region {} not found for cortical area {}",
                    region_id, params.cortical_id
                );
            }
        }

        // Return info
        self.get_cortical_area(&params.cortical_id).await
    }

    async fn delete_cortical_area(&self, cortical_id: &str) -> ServiceResult<()> {
        info!(target: "feagi-services","Deleting cortical area: {}", cortical_id);

        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;
        let deleted_id_base64 = cortical_id_typed.as_base_64();
        // Scheduled stimuli aimed at this area must never fire (or hit a reused index).
        if let Some(ref burst_runner) = self.burst_runner {
            burst_runner
                .read()
                .stimulus_schedules()
                .clear_area(&cortical_id_typed);
        }
        self.drop_modulators_adopting(&cortical_id_typed)?;
        let (sibling_owned_ids, detached_scans) = {
            // Lock order (see `feagi_services::lock_order`): genome before connectome.
            let mut genome_guard = self.current_genome.write();
            let mut manager = self.connectome.write();
            let owning = manager.classifiers_owning_area(&deleted_id_base64);
            let mut siblings = Vec::new();
            let mut detached_scans = Vec::new();
            for classifier in owning {
                if classifier.owns_assembly_core(&deleted_id_base64) {
                    manager.remove_classifier(&classifier.classifier_id);
                    siblings.extend(
                        classifier
                            .owned_area_ids()
                            .into_iter()
                            .filter(|id| id != &deleted_id_base64),
                    );
                    continue;
                }
                let mut detached = classifier.clone();
                if detached.clear_answer_area(&deleted_id_base64) {
                    manager.upsert_classifier(detached);
                    continue;
                }
                if let Some(class_area_id) = detached
                    .binding_for_output(&deleted_id_base64)
                    .map(|binding| binding.class_area_id.clone())
                {
                    let _ = manager
                        .remove_memory_twin_mapping(&detached.class_memory_id, &class_area_id);
                    detached.detach_class(&class_area_id);
                    detached_scans.push((class_area_id, detached.class_memory_id.clone()));
                    manager.upsert_classifier(detached);
                }
            }
            let classifiers = manager.list_classifiers();
            for classifier in classifiers.values() {
                if let Some(binding) = classifier.binding_for_class(&deleted_id_base64) {
                    let _ = manager.remove_memory_twin_mapping(
                        &classifier.class_memory_id,
                        &deleted_id_base64,
                    );
                    if !binding.class_output_area_id.is_empty() {
                        siblings.push(binding.class_output_area_id.clone());
                    }
                }
            }
            manager.clear_classifier_inputs_for_area(&deleted_id_base64);
            if let Some(genome) = genome_guard.as_mut() {
                genome.classifiers = manager.list_classifiers();
            }
            (siblings, detached_scans)
        };
        for (field_area_id, kernel_memory_id) in detached_scans {
            self.update_cortical_mapping(field_area_id, kernel_memory_id, Vec::new())
                .await?;
        }
        for sibling_id in sibling_owned_ids {
            Box::pin(self.delete_cortical_area(&sibling_id)).await?;
        }
        let deleted_cortical_idx = {
            let manager = self.connectome.read();
            manager.get_cortical_idx(&cortical_id_typed)
        };
        let mut owned_memory_twin_ids = {
            let manager = self.connectome.read();
            let mut twin_ids = Vec::new();
            for memory_id in manager.get_cortical_area_ids() {
                let Some(memory_area) = manager.get_cortical_area(memory_id) else {
                    continue;
                };
                let Some(twins) = memory_area
                    .properties
                    .get("memory_twin_areas")
                    .and_then(|value| value.as_object())
                else {
                    continue;
                };
                if memory_id == &cortical_id_typed {
                    twin_ids.extend(
                        twins
                            .values()
                            .filter_map(|value| value.as_str())
                            .filter_map(|value| CorticalID::try_from_base_64(value).ok()),
                    );
                } else if let Some(twin_id) = twins
                    .get(&deleted_id_base64)
                    .and_then(|value| value.as_str())
                    .and_then(|value| CorticalID::try_from_base_64(value).ok())
                {
                    twin_ids.push(twin_id);
                }
            }
            twin_ids
        };
        // Twins of this upstream area go with it, also when the owner's `memory_twin_areas`
        // index was not persisted (a reloaded genome keeps only `memory_twin_of`).
        let upstream_twin_ids = self
            .connectome
            .write()
            .teardown_memory_twins_of_upstream(&cortical_id_typed)
            .map_err(ServiceError::from)?;
        owned_memory_twin_ids.extend(upstream_twin_ids);
        // Deleting a memory area takes its owned twins with it, from the live regions and
        // connectome as well as the RuntimeGenome.
        {
            let mut manager = self.connectome.write();
            let owned_upstreams: Vec<CorticalID> = manager
                .get_cortical_area(&cortical_id_typed)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .map(|twins| {
                    twins
                        .keys()
                        .filter_map(|upstream_b64| CorticalID::try_from_base_64(upstream_b64).ok())
                        .collect()
                })
                .unwrap_or_default();
            for upstream_id in owned_upstreams {
                manager
                    .teardown_owned_memory_twin_for_mapping(&cortical_id_typed, &upstream_id)
                    .map_err(ServiceError::from)?;
            }
        }
        // A generated twin deleted directly is torn down by its owner mapping, which also
        // drops the owner's index entry and the NPU replay binding.
        let directly_deleted_twin_removed = {
            let mut manager = self.connectome.write();
            let owner_pair = manager.get_cortical_area_ids().into_iter().find_map(|id| {
                manager
                    .get_cortical_area(id)
                    .and_then(|area| area.properties.get("memory_twin_areas"))
                    .and_then(|value| value.as_object())
                    .and_then(|twins| {
                        twins
                            .iter()
                            .find(|(_, twin)| twin.as_str() == Some(deleted_id_base64.as_str()))
                            .map(|(upstream_b64, _)| upstream_b64.clone())
                    })
                    .and_then(|upstream_b64| CorticalID::try_from_base_64(&upstream_b64).ok())
                    .map(|upstream_id| (*id, upstream_id))
            });
            match owner_pair {
                Some((memory_id, upstream_id)) => manager
                    .teardown_owned_memory_twin_for_mapping(&memory_id, &upstream_id)
                    .map_err(ServiceError::from)?
                    .is_some(),
                None => false,
            }
        };
        let mut removed_mapping_count = 0usize;
        let mut removed_upstream_count = 0usize;

        // Remove from the live connectome, and also scrub from brain-region membership
        // so UI + region-based operations don't keep referencing a deleted area.
        //
        // Note: ConnectomeManager::remove_cortical_area currently does NOT remove the
        // ID from brain regions, so we do it explicitly here.
        let mut pruned_outgoing_synapses = 0usize;
        let mut pruned_incoming_synapses = 0usize;
        let region_io = {
            let mut manager = self.connectome.write();
            let region_ids: Vec<String> = manager
                .get_brain_region_ids()
                .into_iter()
                .cloned()
                .collect();
            for region_id in region_ids {
                if let Some(region) = manager.get_brain_region_mut(&region_id) {
                    region.remove_area(&cortical_id_typed);
                }
            }

            // CRITICAL: Cascade synapse cleanup BEFORE removing the cortical area itself.
            //
            // `ConnectomeManager::remove_cortical_area` is a thin dictionary delete: it removes
            // the area entry and lookup maps but does NOT prune synapses. If we let it run first,
            // every src→deleted and deleted→dst synapse becomes orphaned in the NPU, retaining
            // (potentially saturated) learned R-STDP weights and consuming compute every burst.
            //
            // The canonical pruning path is `update_cortical_mapping(src, dst, [])` followed by
            // `regenerate_synapses_for_mapping(src, dst)` — the latter requires both endpoints to
            // still be resolvable in `cortical_id_to_idx`. We therefore clear all mapping rules
            // (incoming AND outgoing relative to the doomed area) and prune their synapses first,
            // then remove the area as the final step.
            let cortical_ids: Vec<CorticalID> = manager
                .get_cortical_area_ids()
                .into_iter()
                .cloned()
                .collect();

            // 1) + 2) Clear every mapping into and out of the doomed area and prune their
            //    synapses. The helper tolerates stale entries (a side with no cortical idx has
            //    nothing to prune) and restores already-cleared rules if pruning fails, so a
            //    failed delete leaves unrelated mappings as they were.
            let (cleared, pruned_in, pruned_out) = manager
                .detach_cortical_area_mappings(&cortical_id_typed)
                .map_err(|e| {
                    ServiceError::Backend(format!(
                        "Failed to prune synapses for mappings of {}: {}",
                        cortical_id_typed, e
                    ))
                })?;
            removed_mapping_count += cleared;
            pruned_incoming_synapses = pruned_incoming_synapses.saturating_add(pruned_in);
            pruned_outgoing_synapses = pruned_outgoing_synapses.saturating_add(pruned_out);

            // 3) Upstream-cortical-areas property cleanup on every remaining area. Done while
            //    the deleted_idx is still valid (post-removal we'd have to scan numerically).
            for src_id in &cortical_ids {
                if src_id == &cortical_id_typed {
                    continue;
                }
                if let Some(deleted_idx) = deleted_cortical_idx {
                    if let Some(area) = manager.get_cortical_area_mut(src_id) {
                        if let Some(upstream) = area
                            .properties
                            .get_mut("upstream_cortical_areas")
                            .and_then(|value| value.as_array_mut())
                        {
                            let before = upstream.len();
                            upstream.retain(|value| {
                                value
                                    .as_u64()
                                    .map(|id| id != deleted_idx as u64)
                                    .unwrap_or(true)
                            });
                            if upstream.len() != before {
                                removed_upstream_count += before - upstream.len();
                            }
                        }
                    }
                }
            }

            // 4) Finally remove the cortical area itself, after all synapses involving it have
            //    been pruned. Anything that remains is purely connectome bookkeeping.
            // A directly deleted generated twin was already removed by its owner teardown.
            if !directly_deleted_twin_removed {
                manager
                    .remove_cortical_area(&cortical_id_typed)
                    .map_err(ServiceError::from)?;
            }
            // Mapping dst entries on remaining areas were stripped above. Publish
            // cortical_mappings_hash so Brain Visualizer's existing hash poll matches
            // add/update_cortical_mapping.
            manager.refresh_cortical_mappings_hash();

            Some(manager.recompute_brain_region_io_registry().map_err(|e| {
                ServiceError::Backend(format!("Failed to recompute region IO registry: {}", e))
            })?)
        };

        // CRITICAL: Persist deletion into RuntimeGenome (source of truth for save/export).
        if let Some(genome) = self.current_genome.write().as_mut() {
            let removed = genome.cortical_areas.remove(&cortical_id_typed).is_some();
            for twin_id in &owned_memory_twin_ids {
                genome.cortical_areas.remove(twin_id);
            }
            for region in genome.brain_regions.values_mut() {
                region.remove_area(&cortical_id_typed);
                for twin_id in &owned_memory_twin_ids {
                    region.remove_area(twin_id);
                }
            }
            for area in genome.cortical_areas.values_mut() {
                update_cortical_mapping_dst_in_properties(
                    &mut area.properties,
                    &deleted_id_base64,
                    &[],
                )?;
                for twin_id in &owned_memory_twin_ids {
                    update_cortical_mapping_dst_in_properties(
                        &mut area.properties,
                        &twin_id.as_base_64(),
                        &[],
                    )?;
                }
                if let Some(twins) = area
                    .properties
                    .get_mut("memory_twin_areas")
                    .and_then(|value| value.as_object_mut())
                {
                    // Drop the entry keyed by the deleted upstream and any entry whose twin
                    // is the deleted area (a twin deleted directly).
                    twins.retain(|upstream_b64, twin| {
                        upstream_b64 != &deleted_id_base64
                            && twin.as_str() != Some(deleted_id_base64.as_str())
                    });
                    if twins.is_empty() {
                        area.properties.remove("memory_twin_areas");
                    }
                }
                if let Some(deleted_idx) = deleted_cortical_idx {
                    if let Some(upstream) = area
                        .properties
                        .get_mut("upstream_cortical_areas")
                        .and_then(|value| value.as_array_mut())
                    {
                        upstream.retain(|value| {
                            value
                                .as_u64()
                                .map(|id| id != deleted_idx as u64)
                                .unwrap_or(true)
                        });
                    }
                }
            }
            if let Some(region_io) = region_io {
                for (region_id, (inputs, outputs)) in region_io {
                    if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                        if inputs.is_empty() {
                            region.properties.remove("inputs");
                        } else {
                            region
                                .properties
                                .insert("inputs".to_string(), serde_json::json!(inputs));
                        }

                        if outputs.is_empty() {
                            region.properties.remove("outputs");
                        } else {
                            region
                                .properties
                                .insert("outputs".to_string(), serde_json::json!(outputs));
                        }
                    } else {
                        warn!(
                            target: "feagi-services",
                            "Region '{}' not found in RuntimeGenome while persisting IO registry",
                            region_id
                        );
                    }
                }
            }
            {
                let manager = self.connectome.read();
                for (region_id, region) in genome.brain_regions.iter_mut() {
                    copy_live_port_encoding(&manager, region, region_id);
                }
            }

            if removed {
                info!(
                    target: "feagi-services",
                    "[GENOME-UPDATE] Removed cortical area {} from RuntimeGenome",
                    cortical_id
                );
            } else {
                warn!(
                    target: "feagi-services",
                    "[GENOME-UPDATE] Cortical area {} not found in RuntimeGenome - deletion will not persist to saved genome",
                    cortical_id
                );
            }
        } else {
            warn!(
                target: "feagi-services",
                "[GENOME-UPDATE] No RuntimeGenome loaded - deletion will not persist to saved genome"
            );
        }
        if removed_mapping_count > 0
            || removed_upstream_count > 0
            || pruned_incoming_synapses > 0
            || pruned_outgoing_synapses > 0
        {
            info!(
                target: "feagi-services",
                "Deleted area cleanup: {} mapping references removed, {} upstream references pruned, \
                 {} incoming synapses pruned, {} outgoing synapses pruned",
                removed_mapping_count,
                removed_upstream_count,
                pruned_incoming_synapses,
                pruned_outgoing_synapses
            );
        }

        // Refresh burst runner cache after deleting area
        self.refresh_burst_runner_cache();

        Ok(())
    }

    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        _params: UpdateCorticalAreaParams,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services","Updating cortical area: {}", cortical_id);

        // TODO: This should be routed through GenomeService for proper genome update
        // and change classification (PARAMETER vs STRUCTURAL vs METADATA)
        // Currently this is a stub - needs architecture alignment with Python implementation

        Err(ServiceError::NotImplemented(
            "Cortical area updates must go through GenomeService for proper genome synchronization"
                .to_string(),
        ))
    }

    async fn get_cortical_area(&self, cortical_id: &str) -> ServiceResult<CorticalAreaInfo> {
        trace!(target: "feagi-services", "Getting cortical area: {}", cortical_id);

        // Accept base64 or legacy ASCII (clients may send either form).
        let cortical_id_typed =
            parse_cortical_id_flexible(cortical_id).map_err(ServiceError::InvalidInput)?;

        let manager = self.connectome.read();
        // One synapse scan for both directions.
        let synapse_counts = manager.get_synapse_counts_in_area(&cortical_id_typed);
        Self::build_cortical_area_info(&manager, cortical_id, &cortical_id_typed, synapse_counts)
    }

    async fn list_cortical_areas(&self) -> ServiceResult<Vec<CorticalAreaInfo>> {
        trace!(target: "feagi-services", "Listing all cortical areas");

        {
            // Auto-heal legacy loaded genomes that only include the original core set.
            let mut manager = self.connectome.write();
            let has_any_core = [
                CoreCorticalType::Death,
                CoreCorticalType::Power,
                CoreCorticalType::Fatigue,
                CoreCorticalType::Pain,
                CoreCorticalType::Pleasure,
                CoreCorticalType::Fear,
                CoreCorticalType::Hope,
            ]
            .iter()
            .any(|core| manager.cortical_area_exists(&core.to_cortical_id()));
            if has_any_core {
                manager
                    .ensure_core_cortical_areas()
                    .map_err(ServiceError::from)?;
            }
        }

        // One read lock, one NPU lock and one synapse scan for the whole listing (the
        // per-area path scanned every synapse twice per area).
        let manager = self.connectome.read();
        let synapse_counts = manager.get_all_area_synapse_counts();
        let mut areas = Vec::new();
        for cortical_id_typed in manager.get_cortical_area_ids() {
            let counts = synapse_counts
                .get(cortical_id_typed)
                .copied()
                .unwrap_or((0, 0));
            if let Ok(area_info) = Self::build_cortical_area_info(
                &manager,
                &cortical_id_typed.as_base_64(),
                cortical_id_typed,
                counts,
            ) {
                areas.push(area_info);
            }
        }

        Ok(areas)
    }

    async fn get_cortical_mapping_dst_map(
        &self,
    ) -> ServiceResult<HashMap<String, serde_json::Value>> {
        // Reads `cortical_mapping_dst` straight from the areas: no area infos, no counts.
        let manager = self.read_connectome_bounded()?;
        let mut map = HashMap::new();
        for cortical_id in manager.get_cortical_area_ids() {
            let Some(area) = manager.get_cortical_area(cortical_id) else {
                continue;
            };
            if let Some(dst) = area.properties.get("cortical_mapping_dst") {
                if dst.as_object().is_some_and(|obj| !obj.is_empty()) {
                    map.insert(cortical_id.as_base_64(), dst.clone());
                }
            }
        }
        Ok(map)
    }

    async fn get_cortical_area_ids(&self) -> ServiceResult<Vec<String>> {
        debug!(target: "feagi-services","Getting cortical area IDs");

        // A writer (genome load, plasticity, region edits) holds the lock only briefly: wait a
        // bounded time for it instead of failing the request at the first contention.
        let ids: Vec<String> = {
            let manager = self.read_connectome_bounded()?;

            let area_count = manager.get_cortical_area_count();
            let ids_refs = manager.get_cortical_area_ids();
            info!(target: "feagi-services", "Found {} cortical areas in ConnectomeManager", area_count);
            info!(target: "feagi-services", "Cortical area IDs (references): {:?}", ids_refs.iter().take(10).collect::<Vec<_>>());
            ids_refs.into_iter().map(|id| id.as_base_64()).collect()
        }; // Lock dropped here
        info!(target: "feagi-services", "Returning {} cortical area IDs: {:?}", ids.len(), ids.iter().take(10).collect::<Vec<_>>());
        Ok(ids)
    }

    async fn get_cortical_id_name_map(&self) -> ServiceResult<HashMap<String, String>> {
        let manager = self.read_connectome_bounded()?;
        Ok(manager
            .get_cortical_area_ids()
            .into_iter()
            .filter_map(|id| {
                manager
                    .get_cortical_area(id)
                    .map(|area| (id.as_base_64(), area.name.clone()))
            })
            .collect())
    }

    async fn get_cortical_idx_to_id_map(&self) -> ServiceResult<HashMap<u32, String>> {
        Ok(self
            .connectome
            .read()
            .get_all_cortical_idx_to_id_mappings()
            .into_iter()
            .collect())
    }

    async fn cortical_area_exists(&self, cortical_id: &str) -> ServiceResult<bool> {
        trace!(target: "feagi-services","Checking if cortical area exists: {}", cortical_id);

        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        Ok(self.connectome.read().has_cortical_area(&cortical_id_typed))
    }

    async fn get_cortical_area_properties(
        &self,
        cortical_id: &str,
    ) -> ServiceResult<std::collections::HashMap<String, serde_json::Value>> {
        debug!(target: "feagi-services","Getting cortical area properties: {}", cortical_id);

        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        let manager = self.connectome.read();
        manager
            .get_cortical_area_properties(&cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })
    }

    async fn get_all_cortical_area_properties(
        &self,
    ) -> ServiceResult<Vec<std::collections::HashMap<String, serde_json::Value>>> {
        debug!(target: "feagi-services","Getting all cortical area properties");

        let manager = self.connectome.read();
        Ok(manager.get_all_cortical_area_properties())
    }

    async fn get_neuron_properties(
        &self,
        neuron_id: u64,
    ) -> ServiceResult<HashMap<String, serde_json::Value>> {
        let manager = self.connectome.read();
        manager
            .get_neuron_properties(neuron_id)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "Neuron".to_string(),
                id: neuron_id.to_string(),
            })
    }

    // ========================================================================
    // BRAIN REGION OPERATIONS
    // ========================================================================

    async fn create_brain_region(
        &self,
        params: CreateBrainRegionParams,
    ) -> ServiceResult<BrainRegionInfo> {
        info!(target: "feagi-services","Creating brain region: {}", params.region_id);

        // Convert string to RegionType
        let region_type = Self::string_to_region_type(&params.region_type)?;

        let (areas, child_regions, properties) = {
            let mut properties = params.properties.clone().unwrap_or_default();
            let area_values = properties
                .remove("areas")
                .or_else(|| properties.remove("cortical_areas"))
                .map(|value| {
                    value.as_array().cloned().ok_or_else(|| {
                        ServiceError::InvalidInput(
                            "areas must be an array of cortical area IDs".to_string(),
                        )
                    })
                })
                .transpose()?
                .unwrap_or_default();
            let child_values = properties
                .remove("regions")
                .or_else(|| properties.remove("child_regions"))
                .map(|value| {
                    value.as_array().cloned().ok_or_else(|| {
                        ServiceError::InvalidInput(
                            "regions must be an array of brain region IDs".to_string(),
                        )
                    })
                })
                .transpose()?
                .unwrap_or_default();

            let mut areas: Vec<String> = Vec::new();
            for value in area_values {
                let id = value.as_str().ok_or_else(|| {
                    ServiceError::InvalidInput(
                        "areas must be an array of cortical area IDs".to_string(),
                    )
                })?;
                areas.push(id.to_string());
            }

            let mut child_regions: Vec<String> = Vec::new();
            for value in child_values {
                let id = value.as_str().ok_or_else(|| {
                    ServiceError::InvalidInput(
                        "regions must be an array of brain region IDs".to_string(),
                    )
                })?;
                child_regions.push(id.to_string());
            }

            (areas, child_regions, properties)
        };

        // Create BrainRegion
        let mut region = BrainRegion::new(
            RegionID::from_string(&params.region_id)
                .map_err(|e| ServiceError::InvalidInput(format!("Invalid region ID: {}", e)))?,
            params.name.clone(),
            region_type,
        )
        .map_err(ServiceError::from)?;

        // Apply initial properties (persisted into ConnectomeManager and RuntimeGenome).
        if !properties.is_empty() {
            region = region.with_properties(properties);
        }

        // Add to connectome
        self.connectome
            .write()
            .add_brain_region(region, params.parent_id.clone())
            .map_err(ServiceError::from)?;

        // Persist into RuntimeGenome (source of truth for genome save/export).
        //
        // NOTE: GenomeServiceImpl::create_cortical_areas requires that parent_region_id exists
        // in the RuntimeGenome brain_regions map. Without this, any subsequent cortical-area
        // creation that targets this region will fail.
        if let Some(genome) = self.current_genome.write().as_mut() {
            // Fetch the canonical region instance from ConnectomeManager to ensure any internal
            // normalization is reflected in the persisted copy.
            if let Some(created) = self
                .connectome
                .read()
                .get_brain_region(&params.region_id)
                .cloned()
            {
                genome
                    .brain_regions
                    .insert(params.region_id.clone(), created);
            }
        }

        // Reassign areas and child regions (if provided) through the one membership primitive:
        // areas whose mappings cross the new region's edge are auto-designated as its ports.
        let mut notices: Vec<String> = Vec::new();
        if !areas.is_empty() || !child_regions.is_empty() {
            let mut area_ids = Vec::with_capacity(areas.len());
            for area_id in &areas {
                area_ids.push(
                    feagi_evolutionary::string_to_cortical_id(area_id).map_err(|e| {
                        ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e))
                    })?,
                );
            }
            let outcome = self.connectome.write().change_membership(
                &area_ids,
                &child_regions,
                &params.region_id,
            );
            match outcome {
                Ok(outcome) => {
                    notices = outcome.notices;
                    self.sync_regions_to_genome(&area_ids);
                }
                Err(e) => {
                    // The new region is not kept when its members cannot move in.
                    let _ = self
                        .connectome
                        .write()
                        .remove_brain_region(&params.region_id);
                    if let Some(genome) = self.current_genome.write().as_mut() {
                        genome.brain_regions.remove(&params.region_id);
                    }
                    return Err(ServiceError::from(e));
                }
            }
        }

        // Return info
        let mut info = self.get_brain_region(&params.region_id).await?;
        if !notices.is_empty() {
            // Response-only: never stored on the region.
            info.properties.insert(
                "auto_designation_notices".to_string(),
                serde_json::json!(notices),
            );
        }
        Ok(info)
    }

    async fn delete_brain_region(&self, region_id: &str) -> ServiceResult<()> {
        info!(target: "feagi-services","Deleting brain region: {}", region_id);

        let (region_ids, cortical_area_ids) = {
            let manager = self.connectome.read();
            if manager.get_brain_region(region_id).is_none() {
                return Err(ServiceError::NotFound {
                    resource: "BrainRegion".to_string(),
                    id: region_id.to_string(),
                });
            }

            let hierarchy = manager.get_brain_region_hierarchy();
            let mut region_ids: Vec<String> = hierarchy
                .get_all_descendants(region_id)
                .into_iter()
                .cloned()
                .collect();
            region_ids.push(region_id.to_string());

            let mut region_ids_with_depth: Vec<(String, usize)> = Vec::new();
            for region_id in &region_ids {
                let mut depth = 0;
                let mut current = region_id.as_str();
                while let Some(parent) = hierarchy.get_parent(current) {
                    depth += 1;
                    current = parent;
                }
                region_ids_with_depth.push((region_id.clone(), depth));
            }
            region_ids_with_depth.sort_by(|(a_id, a_depth), (b_id, b_depth)| {
                b_depth.cmp(a_depth).then_with(|| a_id.cmp(b_id))
            });
            let region_ids_sorted = region_ids_with_depth
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<String>>();

            let cortical_area_ids = hierarchy
                .get_all_areas_recursive(region_id)
                .into_iter()
                .collect::<Vec<String>>();

            (region_ids_sorted, cortical_area_ids)
        };

        for cortical_id in cortical_area_ids {
            self.delete_cortical_area(&cortical_id).await?;
        }

        {
            let mut manager = self.connectome.write();
            for region_id in &region_ids {
                manager
                    .remove_brain_region(region_id)
                    .map_err(ServiceError::from)?;
            }
        }

        if let Some(genome) = self.current_genome.write().as_mut() {
            for region_id in &region_ids {
                genome.brain_regions.remove(region_id);
            }
        } else {
            warn!(
                target: "feagi-services",
                "[GENOME-UPDATE] No RuntimeGenome loaded - brain region deletions will not persist to saved genome"
            );
        }

        Ok(())
    }

    async fn delete_brain_region_raise_members(&self, region_id: &str) -> ServiceResult<()> {
        info!(
            target: "feagi-services",
            "Deleting brain region and raising its members to the parent: {}",
            region_id
        );

        let area_ids: Vec<CorticalID> = {
            let manager = self.connectome.read();
            let hierarchy = manager.get_brain_region_hierarchy();
            let Some(region) = hierarchy.get_region(region_id) else {
                return Err(ServiceError::NotFound {
                    resource: "BrainRegion".to_string(),
                    id: region_id.to_string(),
                });
            };
            if hierarchy.get_parent(region_id).is_none() {
                return Err(ServiceError::InvalidInput(
                    "The root brain region cannot be deleted".to_string(),
                ));
            }
            region.cortical_areas.iter().copied().collect()
        };
        let (parent_id, child_ids) = {
            let manager = self.connectome.read();
            let hierarchy = manager.get_brain_region_hierarchy();
            let parent_id = hierarchy.get_parent(region_id).cloned().ok_or_else(|| {
                ServiceError::InvalidInput("The root brain region cannot be deleted".to_string())
            })?;
            let child_ids: Vec<String> = hierarchy
                .get_children(region_id)
                .into_iter()
                .cloned()
                .collect();
            (parent_id, child_ids)
        };

        {
            let mut manager = self.connectome.write();
            // Members move up through the membership primitive (ports re-marked on the parent).
            manager
                .change_membership(&area_ids, &child_ids, &parent_id)
                .map_err(ServiceError::from)?;
            manager
                .remove_brain_region(region_id)
                .map_err(ServiceError::from)?;
            manager
                .recompute_brain_region_io_registry()
                .map_err(ServiceError::from)?;
            manager.refresh_all_connectome_hashes();
        }

        self.sync_regions_to_genome(&area_ids);
        if let Some(genome) = self.current_genome.write().as_mut() {
            genome.brain_regions.remove(region_id);
        } else {
            warn!(
                target: "feagi-services",
                "[GENOME-UPDATE] No RuntimeGenome loaded - brain region deletion will not persist to saved genome"
            );
        }

        Ok(())
    }

    async fn change_region_membership(
        &self,
        areas: Vec<String>,
        regions: Vec<String>,
        to_region: &str,
    ) -> ServiceResult<MembershipReport> {
        let mut area_ids = Vec::with_capacity(areas.len());
        for area_id in &areas {
            area_ids.push(
                feagi_evolutionary::string_to_cortical_id(area_id).map_err(|e| {
                    ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e))
                })?,
            );
        }
        let (outcome, violations) = {
            let mut manager = self.connectome.write();
            let outcome = manager
                .change_membership(&area_ids, &regions, to_region)
                .map_err(ServiceError::from)?;
            let violations = outcome
                .violations
                .iter()
                .map(|v| v.to_json(&manager))
                .collect();
            (outcome, violations)
        };
        // Copied into the RuntimeGenome only after the move succeeded.
        self.sync_regions_to_genome(&area_ids);
        Ok(MembershipReport {
            notices: outcome.notices,
            violations,
        })
    }

    async fn update_brain_region(
        &self,
        region_id: &str,
        properties: std::collections::HashMap<String, serde_json::Value>,
    ) -> ServiceResult<BrainRegionInfo> {
        info!(target: "feagi-services", "Updating brain region: {}", region_id);

        let io_registry = self
            .connectome
            .write()
            .update_brain_region_properties(region_id, properties.clone())
            .map_err(ServiceError::from)?;

        if let Some(genome) = self.current_genome.write().as_mut() {
            if let Some(region) = genome.brain_regions.get_mut(region_id) {
                for (k, v) in &properties {
                    if matches!(k.as_str(), "title" | "name" | "region_title") {
                        if let Some(name) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            region.name = name.to_string();
                        }
                    }
                    // A `port_encoding` PATCH is a delta; the live region holds the merged map
                    // and is copied below.
                    if k == feagi_structures::genomic::brain_regions::PORT_ENCODING_KEY {
                        continue;
                    }
                    region.properties.insert(k.clone(), v.clone());
                }
            }
            if let Some(registry) = io_registry {
                let manager = self.connectome.read();
                for (rid, (inputs, outputs)) in registry {
                    if let Some(gr) = genome.brain_regions.get_mut(&rid) {
                        if inputs.is_empty() {
                            gr.properties.remove("inputs");
                        } else {
                            gr.properties
                                .insert("inputs".to_string(), serde_json::json!(inputs));
                        }
                        if outputs.is_empty() {
                            gr.properties.remove("outputs");
                        } else {
                            gr.properties
                                .insert("outputs".to_string(), serde_json::json!(outputs));
                        }
                        copy_live_port_encoding(&manager, gr, &rid);
                    } else {
                        warn!(
                            target: "feagi-services",
                            "Region '{}' not found in RuntimeGenome while persisting IO registry after designated IO update",
                            rid
                        );
                    }
                }
            }
        }

        // Return updated info
        self.get_brain_region(region_id).await
    }

    async fn get_brain_region(&self, region_id: &str) -> ServiceResult<BrainRegionInfo> {
        trace!(target: "feagi-services", "Getting brain region: {}", region_id);

        {
            // Auto-heal legacy loaded genomes that only include the original core set.
            let mut manager = self.connectome.write();
            let has_any_core = [
                CoreCorticalType::Death,
                CoreCorticalType::Power,
                CoreCorticalType::Fatigue,
                CoreCorticalType::Pain,
                CoreCorticalType::Pleasure,
                CoreCorticalType::Fear,
                CoreCorticalType::Hope,
            ]
            .iter()
            .any(|core| manager.cortical_area_exists(&core.to_cortical_id()));
            if has_any_core {
                manager
                    .ensure_core_cortical_areas()
                    .map_err(ServiceError::from)?;
            }
        }

        let manager = self.connectome.read();

        let region = manager
            .get_brain_region(region_id)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "BrainRegion".to_string(),
                id: region_id.to_string(),
            })?;

        let hierarchy = manager.get_brain_region_hierarchy();
        let parent_id = hierarchy.get_parent(region_id).map(|s| s.to_string());
        let mut child_regions: Vec<String> = hierarchy
            .get_children(region_id)
            .into_iter()
            .cloned()
            .collect();
        child_regions.retain(|child_id| child_id != region_id);

        let mut cortical_areas: Vec<String> = region
            .cortical_areas
            .iter()
            .map(|id| id.as_base_64())
            .collect();

        // Ensure root region always includes invariant core areas if they exist (fixes BV disappearing)
        if parent_id.is_none() {
            for core in [
                CoreCorticalType::Death,
                CoreCorticalType::Power,
                CoreCorticalType::Fatigue,
                CoreCorticalType::Pain,
                CoreCorticalType::Pleasure,
                CoreCorticalType::Fear,
                CoreCorticalType::Hope,
            ] {
                let core_id = core.to_cortical_id();
                let core_id_b64 = core_id.as_base_64();
                if manager.cortical_area_exists(&core_id) && !cortical_areas.contains(&core_id_b64)
                {
                    cortical_areas.push(core_id_b64);
                }
            }
        }

        Ok(BrainRegionInfo {
            region_id: region_id.to_string(),
            name: region.name.clone(),
            region_type: Self::region_type_to_string(&region.region_type),
            parent_id,
            cortical_areas,
            child_regions,
            properties: region.properties.clone(),
        })
    }

    async fn list_brain_regions(&self) -> ServiceResult<Vec<BrainRegionInfo>> {
        trace!(target: "feagi-services", "Listing all brain regions");

        let region_ids: Vec<String> = {
            let manager = self.connectome.read();
            let ids = manager.get_brain_region_ids();
            trace!(target: "feagi-services", "Found {} brain region IDs from ConnectomeManager", ids.len());
            ids.into_iter().map(|s| s.to_string()).collect()
        };

        trace!(target: "feagi-services", "Processing {} regions...", region_ids.len());
        let mut regions = Vec::new();
        for region_id in region_ids {
            trace!(target: "feagi-services", "Getting region: {}", region_id);
            match self.get_brain_region(&region_id).await {
                Ok(region_info) => {
                    trace!(
                        target: "feagi-services",
                        "Got region: {} with {} areas",
                        region_info.name,
                        region_info.cortical_areas.len()
                    );
                    regions.push(region_info);
                }
                Err(e) => {
                    warn!(target: "feagi-services", "Failed to get region {}: {}", region_id, e);
                }
            }
        }

        trace!(target: "feagi-services", "Returning {} brain regions", regions.len());
        Ok(regions)
    }

    async fn get_brain_region_ids(&self) -> ServiceResult<Vec<String>> {
        debug!(target: "feagi-services","Getting brain region IDs");
        Ok(self
            .connectome
            .read()
            .get_brain_region_ids()
            .into_iter()
            .map(|s| s.to_string())
            .collect())
    }

    async fn brain_region_exists(&self, region_id: &str) -> ServiceResult<bool> {
        debug!(target: "feagi-services","Checking if brain region exists: {}", region_id);
        Ok(self.connectome.read().get_brain_region(region_id).is_some())
    }

    async fn get_root_region_id(&self) -> ServiceResult<Option<String>> {
        Ok(self.connectome.read().get_root_region_id())
    }

    async fn get_morphologies(&self) -> ServiceResult<HashMap<String, MorphologyInfo>> {
        let manager = self.connectome.read();
        let registry = manager.get_morphologies();

        let mut result = HashMap::new();
        for (id, morphology) in registry.iter() {
            result.insert(
                id.clone(),
                MorphologyInfo {
                    morphology_type: format!("{:?}", morphology.morphology_type).to_lowercase(),
                    class: morphology.class.clone(),
                    parameters: serde_json::to_value(&morphology.parameters)
                        .unwrap_or(serde_json::json!({})),
                },
            );
        }

        trace!(target: "feagi-services", "Retrieved {} morphologies", result.len());
        Ok(result)
    }

    async fn create_morphology(
        &self,
        morphology_id: String,
        morphology: feagi_evolutionary::Morphology,
    ) -> ServiceResult<()> {
        if morphology_id.trim().is_empty() {
            return Err(ServiceError::InvalidInput(
                "morphology_id must be non-empty".to_string(),
            ));
        }

        // Require a loaded RuntimeGenome for persistence (source of truth).
        let mut genome_guard = self.current_genome.write();
        let Some(genome) = genome_guard.as_mut() else {
            return Err(ServiceError::InvalidState(
                "No RuntimeGenome loaded - cannot create morphology".to_string(),
            ));
        };

        if genome.morphologies.contains(&morphology_id) {
            return Err(ServiceError::AlreadyExists {
                resource: "morphology".to_string(),
                id: morphology_id,
            });
        }

        genome
            .morphologies
            .add_morphology(morphology_id.clone(), morphology.clone());

        // Keep ConnectomeManager registry in sync (used by mapping/synapse generation).
        self.connectome
            .write()
            .upsert_morphology(morphology_id, morphology);

        Ok(())
    }

    async fn update_morphology(
        &self,
        morphology_id: String,
        morphology: feagi_evolutionary::Morphology,
    ) -> ServiceResult<()> {
        if morphology_id.trim().is_empty() {
            return Err(ServiceError::InvalidInput(
                "morphology_id must be non-empty".to_string(),
            ));
        }

        tracing::info!(
            target: "feagi-services",
            "[MORPH-AUDIT][SERVICE] update_morphology start name={} type={:?}",
            morphology_id,
            morphology.morphology_type
        );

        let mut usage_pairs = {
            let mut genome_guard = self.current_genome.write();
            let Some(genome) = genome_guard.as_mut() else {
                return Err(ServiceError::InvalidState(
                    "No RuntimeGenome loaded - cannot update morphology".to_string(),
                ));
            };

            if !genome.morphologies.contains(&morphology_id) {
                return Err(ServiceError::NotFound {
                    resource: "morphology".to_string(),
                    id: morphology_id,
                });
            }

            let usage_pairs = collect_morphology_usage_pairs(genome, &morphology_id);
            tracing::info!(
                target: "feagi-services",
                "[MORPH-AUDIT][SERVICE] RuntimeGenome usage pairs for {}: {}",
                morphology_id,
                usage_pairs.len()
            );
            if !usage_pairs.is_empty() && !self.connectome.read().has_npu() {
                return Err(ServiceError::InvalidState(
                    "Cannot rebuild synapses for morphology update because NPU is not connected"
                        .to_string(),
                ));
            }

            genome
                .morphologies
                .add_morphology(morphology_id.clone(), morphology.clone());

            usage_pairs
        };

        if usage_pairs.is_empty() {
            let area_infos = self.list_cortical_areas().await?;
            let fallback_pairs =
                collect_morphology_usage_pairs_from_area_infos(&area_infos, &morphology_id);
            if !fallback_pairs.is_empty() {
                warn!(
                    target: "feagi-services",
                    "RuntimeGenome had no usage pairs for morphology '{}'; recovered {} pairs from ConnectomeManager snapshot",
                    morphology_id,
                    fallback_pairs.len()
                );
                usage_pairs = fallback_pairs;
            }
            tracing::info!(
                target: "feagi-services",
                "[MORPH-AUDIT][SERVICE] Connectome fallback usage pairs for {}: {}",
                morphology_id,
                usage_pairs.len()
            );
        }

        if !usage_pairs.is_empty() && !self.connectome.read().has_npu() {
            return Err(ServiceError::InvalidState(
                "Cannot rebuild synapses for morphology update because NPU is not connected"
                    .to_string(),
            ));
        }

        let mut manager = self.connectome.write();
        manager.upsert_morphology(morphology_id.clone(), morphology);

        let mut regenerated_pairs = 0usize;
        let mut total_synapses = 0usize;
        let mut skipped_pairs = 0usize;

        for (raw_src_id, raw_dst_id) in usage_pairs {
            tracing::debug!(
                target: "feagi-services",
                "[MORPH-AUDIT][SERVICE] Rebuilding mapping {} -> {} for morphology {}",
                raw_src_id,
                raw_dst_id,
                morphology_id
            );
            let src_id = match parse_cortical_id_flexible(&raw_src_id) {
                Ok(id) => id,
                Err(error) => {
                    warn!(
                        target: "feagi-services",
                        "Skipping morphology regeneration for invalid source cortical ID {}: {}",
                        raw_src_id,
                        error
                    );
                    skipped_pairs += 1;
                    continue;
                }
            };
            let dst_id = match parse_cortical_id_flexible(&raw_dst_id) {
                Ok(id) => id,
                Err(error) => {
                    warn!(
                        target: "feagi-services",
                        "Skipping morphology regeneration for invalid destination cortical ID {}: {}",
                        raw_dst_id,
                        error
                    );
                    skipped_pairs += 1;
                    continue;
                }
            };

            let synapses = manager
                .regenerate_synapses_for_mapping(&src_id, &dst_id)
                .map_err(|e| {
                    ServiceError::Backend(format!(
                        "Failed to regenerate synapses for morphology update ({} -> {}): {}",
                        src_id, dst_id, e
                    ))
                })?;
            regenerated_pairs += 1;
            total_synapses += synapses;
        }

        info!(
            target: "feagi-services",
            "Updated morphology '{}' and regenerated {} mapping pairs (synapses_created={}, skipped_pairs={})",
            morphology_id,
            regenerated_pairs,
            total_synapses,
            skipped_pairs
        );

        Ok(())
    }

    async fn delete_morphology(&self, morphology_id: &str) -> ServiceResult<()> {
        if morphology_id.trim().is_empty() {
            return Err(ServiceError::InvalidInput(
                "morphology_id must be non-empty".to_string(),
            ));
        }

        let mut genome_guard = self.current_genome.write();
        let Some(genome) = genome_guard.as_mut() else {
            return Err(ServiceError::InvalidState(
                "No RuntimeGenome loaded - cannot delete morphology".to_string(),
            ));
        };

        if !genome.morphologies.remove_morphology(morphology_id) {
            return Err(ServiceError::NotFound {
                resource: "morphology".to_string(),
                id: morphology_id.to_string(),
            });
        }

        // Mirror deletion into the ConnectomeManager registry.
        self.connectome.write().remove_morphology(morphology_id);

        Ok(())
    }

    async fn rename_morphology(&self, old_id: &str, new_id: &str) -> ServiceResult<()> {
        let old_id = old_id.trim();
        let new_id = new_id.trim();

        if old_id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "old_id must be non-empty".to_string(),
            ));
        }
        if new_id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "new_id must be non-empty".to_string(),
            ));
        }
        if old_id == new_id {
            return Err(ServiceError::InvalidInput(
                "old_id and new_id must differ".to_string(),
            ));
        }

        let mut genome_guard = self.current_genome.write();
        let Some(genome) = genome_guard.as_mut() else {
            return Err(ServiceError::InvalidState(
                "No RuntimeGenome loaded - cannot rename morphology".to_string(),
            ));
        };

        let morphology =
            genome
                .morphologies
                .get(old_id)
                .cloned()
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "morphology".to_string(),
                    id: old_id.to_string(),
                })?;

        if morphology.class == "core" {
            return Err(ServiceError::InvalidInput(format!(
                "Core morphologies cannot be renamed: '{}'",
                old_id
            )));
        }

        if genome.morphologies.contains(new_id) {
            return Err(ServiceError::AlreadyExists {
                resource: "morphology".to_string(),
                id: new_id.to_string(),
            });
        }

        genome.morphologies.remove_morphology(old_id);
        genome
            .morphologies
            .add_morphology(new_id.to_string(), morphology.clone());

        let mut replaced_count: usize = 0;
        for area in genome.cortical_areas.values_mut() {
            for prop_value in area.properties.values_mut() {
                replace_morphology_id_in_value(prop_value, old_id, new_id, &mut replaced_count);
            }
        }

        for region in genome.brain_regions.values_mut() {
            for prop_value in region.properties.values_mut() {
                replace_morphology_id_in_value(prop_value, old_id, new_id, &mut replaced_count);
            }
        }

        drop(genome_guard);

        let mut manager = self.connectome.write();
        manager.remove_morphology(old_id);
        manager.upsert_morphology(new_id.to_string(), morphology);

        // Update morphology references in ConnectomeManager's cortical area properties so
        // that API endpoints reading from the ConnectomeManager (e.g. cortical_map_detailed)
        // immediately reflect the new name without requiring a genome reload.
        let cortical_ids: Vec<feagi_structures::genomic::cortical_area::CorticalID> = manager
            .get_cortical_area_ids()
            .into_iter()
            .cloned()
            .collect();
        let mut connectome_replaced_count: usize = 0;
        for cortical_id in &cortical_ids {
            if let Some(area) = manager.get_cortical_area_mut(cortical_id) {
                for prop_value in area.properties.values_mut() {
                    replace_morphology_id_in_value(
                        prop_value,
                        old_id,
                        new_id,
                        &mut connectome_replaced_count,
                    );
                }
            }
        }
        manager.refresh_cortical_mappings_hash();

        info!(
            target: "feagi-services",
            "Renamed morphology '{}' to '{}' ({} genome refs + {} connectome refs updated)",
            old_id,
            new_id,
            replaced_count,
            connectome_replaced_count
        );

        Ok(())
    }

    async fn set_mapping_plasticity_frozen(
        &self,
        src_area_id: &str,
        dst_area_id: &str,
        frozen: bool,
    ) -> ServiceResult<()> {
        let src_id = CorticalID::try_from_base_64(src_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid source cortical ID: {}", e))
        })?;
        let dst_id = CorticalID::try_from_base_64(dst_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid destination cortical ID: {}", e))
        })?;
        // Brain-instance runtime state only: nothing is written to the genome.
        self.connectome
            .write()
            .set_mapping_plasticity_frozen(&src_id, &dst_id, frozen)
            .map_err(|e| match e {
                feagi_brain_development::types::BduError::InvalidArea(msg)
                | feagi_brain_development::types::BduError::InvalidMorphology(msg) => {
                    ServiceError::InvalidInput(msg)
                }
                other => ServiceError::Backend(format!("Failed to set learning freeze: {}", other)),
            })?;
        Ok(())
    }

    async fn set_memory_area_learning_frozen(
        &self,
        area_id: &str,
        frozen: bool,
    ) -> ServiceResult<()> {
        let id = CorticalID::try_from_base_64(area_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;
        self.connectome
            .write()
            .set_memory_area_learning_frozen(&id, frozen)
            .map_err(|e| match e {
                feagi_brain_development::types::BduError::InvalidArea(msg) => {
                    ServiceError::InvalidInput(msg)
                }
                other => ServiceError::Backend(format!("Failed to set learning freeze: {}", other)),
            })
    }

    async fn learning_frozen_state(&self) -> ServiceResult<LearningFrozenState> {
        let (areas, mappings) = self.connectome.read().learning_frozen_switches();
        Ok(LearningFrozenState {
            memory_areas: areas.iter().map(|id| id.as_base_64()).collect(),
            mappings: mappings
                .iter()
                .map(|(s, d)| (s.as_base_64(), d.as_base_64()))
                .collect(),
        })
    }

    async fn designate_ports_for_mapping(
        &self,
        src_area_id: &str,
        dst_area_id: &str,
    ) -> ServiceResult<Vec<String>> {
        use feagi_brain_development::region_io_designation::{
            area_label, region_name, PortSide, DESIGNATED_INPUTS_KEY, DESIGNATED_OUTPUTS_KEY,
        };
        let src = CorticalID::try_from_base_64(src_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid source cortical ID: {}", e))
        })?;
        let dst = CorticalID::try_from_base_64(dst_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid destination cortical ID: {}", e))
        })?;
        let mut notices = Vec::new();
        {
            let mut manager = self.connectome.write();
            // Violations are ordered from the area's own region upward, so a child lists a port
            // before its parent exports it.
            for v in manager.crossing_violations(&src, &dst) {
                let (area, key, word) = match v.side {
                    PortSide::Output => (src, DESIGNATED_OUTPUTS_KEY, "output"),
                    PortSide::Input => (dst, DESIGNATED_INPUTS_KEY, "input"),
                };
                let b64 = area.as_base_64();
                let mut list: Vec<serde_json::Value> = manager
                    .get_brain_region(&v.region_id)
                    .and_then(|r| r.properties.get(key))
                    .and_then(|x| x.as_array().cloned())
                    .unwrap_or_default();
                if list.iter().any(|x| x.as_str() == Some(b64.as_str())) {
                    continue;
                }
                list.push(serde_json::json!(b64));
                notices.push(format!(
                    "{} was designated as an {} port of {} because the wiring crosses that region's edge",
                    area_label(&manager, &area),
                    word,
                    region_name(&manager, &v.region_id)
                ));
                manager
                    .update_brain_region_properties(
                        &v.region_id,
                        HashMap::from([(key.to_string(), serde_json::Value::Array(list))]),
                    )
                    .map_err(ServiceError::from)?;
            }
        }
        if !notices.is_empty() {
            self.sync_regions_to_genome(&[]);
        }
        Ok(notices)
    }

    async fn update_cortical_mapping_for_import(
        &self,
        src_area_id: String,
        dst_area_id: String,
        mapping_data: Vec<serde_json::Value>,
    ) -> ServiceResult<usize> {
        let previous = self.connectome.write().set_board_rule_suspended(true);
        let result = self
            .update_cortical_mapping_with_mode(src_area_id, dst_area_id, mapping_data)
            .await;
        self.connectome.write().set_board_rule_suspended(previous);
        Ok(result?.synapse_count)
    }

    async fn update_cortical_mapping_with_mode(
        &self,
        src_area_id: String,
        dst_area_id: String,
        mapping_data: Vec<serde_json::Value>,
    ) -> ServiceResult<MappingUpdateOutcome> {
        debug!(target: "feagi-services", "Updating cortical mapping: {} -> {} with {} connections",
              src_area_id, dst_area_id, mapping_data.len());

        // Convert String to CorticalID
        use feagi_structures::genomic::cortical_area::CorticalID;
        let src_id = CorticalID::try_from_base_64(&src_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid source cortical ID: {}", e))
        })?;
        let dst_id = CorticalID::try_from_base_64(&dst_area_id).map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid destination cortical ID: {}", e))
        })?;

        let existing_mapping = {
            let manager = self.connectome.read();
            manager.get_cortical_area(&src_id).and_then(|area| {
                get_cortical_mapping_dst_from_properties(&area.properties, &dst_area_id)
            })
        };
        let removed_owned_twin_id = if mapping_data.is_empty() {
            let manager = self.connectome.read();
            let twin_id = manager
                .get_cortical_area(&dst_id)
                .and_then(|memory_area| memory_area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .and_then(|twins| twins.get(&src_area_id))
                .and_then(|value| value.as_str())
                .map(CorticalID::try_from_base_64)
                .transpose()
                .map_err(|error| {
                    ServiceError::Backend(format!(
                        "Invalid owned memory twin ID for {} -> {}: {}",
                        src_area_id, dst_area_id, error
                    ))
                })?;
            match twin_id {
                Some(twin_id)
                    if manager
                        .classifiers_owning_area(&twin_id.as_base_64())
                        .is_empty() =>
                {
                    Some(twin_id)
                }
                _ => None,
            }
        } else {
            None
        };

        let mut existing_plasticity_by_morphology: HashMap<
            String,
            serde_json::Map<String, serde_json::Value>,
        > = HashMap::new();
        if let Some(existing_rules) = existing_mapping.as_ref() {
            for rule in existing_rules {
                if let Some(obj) = rule.as_object() {
                    if let Some(morphology_id) = obj.get("morphology_id").and_then(|v| v.as_str()) {
                        existing_plasticity_by_morphology
                            .insert(morphology_id.to_string(), obj.clone());
                    }
                }
            }
        }

        let mut normalized_mapping_data = Vec::with_capacity(mapping_data.len());
        for rule in &mapping_data {
            if let Some(obj) = rule.as_object() {
                let mut normalized = obj.clone();
                // Store the canonical key names. The burst engine reads
                // `postSynapticCurrent_multiplier` and defaults a missing one to 1, so a rule
                // stored under the alias `psc_multiplier` worked live, then was dropped by the
                // genome export on the next save.
                feagi_evolutionary::converter_flat_full::normalize_dstmap_rule_object(
                    &mut normalized,
                )
                .map_err(|reason| {
                    ServiceError::InvalidInput(format!(
                        "mapping rule {} -> {}: {}",
                        src_area_id, dst_area_id, reason
                    ))
                })?;
                let morphology_id = normalized
                    .get("morphology_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let is_associative = morphology_id == "associative_memory";
                let mut plasticity_flag = normalized
                    .get("plasticity_flag")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if is_associative {
                    normalized.insert("plasticity_flag".to_string(), serde_json::json!(true));
                    plasticity_flag = true;
                }
                if let Some(existing) = existing_plasticity_by_morphology.get(&morphology_id) {
                    // Carry over per-rule state a caller is unlikely to resend: the delay.
                    // The learning freeze is brain-instance state keyed by the area pair and
                    // is not part of the rule.
                    let key = "synaptic_delay_bursts";
                    if !normalized.contains_key(key) {
                        if let Some(value) = existing.get(key) {
                            normalized.insert(key.to_string(), value.clone());
                        }
                    }
                }
                if morphology_id == feagi_evolutionary::RANDOMIZER_MORPHOLOGY_ID {
                    // The seed belongs to the rule: an update that does not resend it keeps
                    // the stored one (same draw), and a new rule gets a fresh one, once.
                    if feagi_evolutionary::rule_seed(&normalized).is_none() {
                        if let Some(existing) = existing_plasticity_by_morphology
                            .get(&morphology_id)
                            .and_then(|existing| existing.get(feagi_evolutionary::RULE_SEED_KEY))
                        {
                            normalized.insert(
                                feagi_evolutionary::RULE_SEED_KEY.to_string(),
                                existing.clone(),
                            );
                        }
                    }
                    feagi_evolutionary::ensure_randomizer_seed(&mut normalized);
                }
                // Runtime reward comes from `synaptic.reward` modulator instances listed in
                // the rule's `modulators`. The pre-v4 `reward_source_area` /
                // `punishment_source_area` fields are stored but never read by the burst
                // engine, so accepting them would silently produce a mapping that never learns.
                let legacy_reward_fields: Vec<&str> =
                    ["reward_source_area", "punishment_source_area"]
                        .into_iter()
                        .filter(|key| normalized.get(*key).is_some_and(|v| !v.is_null()))
                        .collect();
                if !legacy_reward_fields.is_empty() {
                    return Err(ServiceError::InvalidInput(format!(
                        "{} on mapping {} -> {} is not applied at runtime (genome schema v4 \
                         removed it). Create a `synaptic.reward` modulator whose driver area is \
                         fed by that source and list its id in the rule's `modulators` array.",
                        legacy_reward_fields.join(" / "),
                        src_area_id,
                        dst_area_id
                    )));
                }
                // Gating comes from `synaptic.gate` modulator instances. The pre-v7
                // `gate_source_area` field is not read by the burst engine any more.
                if normalized
                    .get("gate_source_area")
                    .is_some_and(|v| !v.is_null())
                {
                    return Err(ServiceError::InvalidInput(format!(
                        "gate_source_area on mapping {} -> {} is not applied at runtime (genome \
                         schema v7 removed it). Create a `synaptic.gate` modulator whose driver \
                         area is fed by that source and list its id in the rule's `modulators` \
                         array.",
                        src_area_id, dst_area_id
                    )));
                }
                {
                    // Every listed id must be a defined synaptic.* modulator; unknown ids and
                    // neuro.* ids would otherwise be dropped silently when groups are built.
                    let genome = self.current_genome.read();
                    for id in rule_modulator_ids(&normalized) {
                        let kind = genome
                            .as_ref()
                            .and_then(|genome| genome.modulators.get(&id))
                            .map(|instance| instance.kind);
                        match kind {
                            None => {
                                return Err(ServiceError::InvalidInput(format!(
                                    "modulator '{}' on mapping {} -> {} is not defined in \
                                     genome.modulators.",
                                    id, src_area_id, dst_area_id
                                )));
                            }
                            Some(kind) if !kind.is_synaptic() => {
                                return Err(ServiceError::InvalidInput(format!(
                                    "modulator '{}' ({}) on mapping {} -> {} is a neuromodulator; \
                                     mapping rules take `synaptic.*` modulators only. Subscribe \
                                     the area to it instead.",
                                    id,
                                    kind.as_str(),
                                    src_area_id,
                                    dst_area_id
                                )));
                            }
                            Some(_) => {}
                        }
                    }
                }
                let plasticity_mode = normalized
                    .get("plasticity_mode")
                    .and_then(|v| v.as_str())
                    .map(|mode| mode.to_ascii_lowercase());
                if matches!(plasticity_mode.as_deref(), Some("rstdp") | Some("r-stdp")) {
                    let has_reward_modulator = {
                        let genome = self.current_genome.read();
                        let ids = rule_modulator_ids(&normalized);
                        genome.as_ref().is_some_and(|genome| {
                            ids.iter().any(|id| {
                                genome.modulators.get(id).is_some_and(|instance| {
                                    instance.kind
                                        == feagi_structures::genomic::ModulatorKind::Reward
                                })
                            })
                        })
                    };
                    if !has_reward_modulator {
                        return Err(ServiceError::InvalidInput(format!(
                            "plasticity_mode 'rstdp' on mapping {} -> {} needs at least one \
                             `synaptic.reward` modulator id in the rule's `modulators` array; \
                             without one R(t) is always 0 and no weight ever changes.",
                            src_area_id, dst_area_id
                        )));
                    }
                }
                if plasticity_flag || is_associative {
                    // Refuse bad plasticity options now, before the genome or the connectome
                    // stores anything; the synapse build would reject them later, after the
                    // rule was already persisted.
                    feagi_brain_development::ConnectomeManager::validate_plastic_rule_options(
                        &normalized,
                        &src_area_id,
                        &dst_area_id,
                    )
                    .map_err(ServiceError::InvalidInput)?;
                    let required = [
                        "plasticity_constant",
                        "ltp_multiplier",
                        "ltd_multiplier",
                        "plasticity_window",
                    ];
                    if let Some(existing) = existing_plasticity_by_morphology.get(&morphology_id) {
                        for key in required {
                            if !normalized.contains_key(key) && existing.contains_key(key) {
                                if let Some(value) = existing.get(key) {
                                    normalized.insert(key.to_string(), value.clone());
                                }
                            }
                        }
                    }
                    let missing: Vec<&str> = required
                        .iter()
                        .copied()
                        .filter(|key| !normalized.contains_key(*key))
                        .collect();
                    if !missing.is_empty() {
                        return Err(ServiceError::InvalidInput(format!(
                            "Associative memory mapping for {} is missing required plasticity keys {:?}",
                            morphology_id, missing
                        )));
                    }
                }
                normalized_mapping_data.push(serde_json::Value::Object(normalized));
            } else {
                normalized_mapping_data.push(rule.clone());
            }
        }

        // Reject invalid memory-outbound morphologies before mutating RuntimeGenome.
        // ConnectomeManager repeats this validation for direct callers.
        self.connectome
            .read()
            .validate_memory_outbound_mapping_contract(&src_id, &dst_id, &normalized_mapping_data)
            .map_err(|error| ServiceError::InvalidInput(error.to_string()))?;
        self.connectome
            .read()
            .validate_sequential_memory_mapping(&src_id, &dst_id, &normalized_mapping_data)
            .map_err(|error| ServiceError::InvalidInput(error.to_string()))?;

        debug!(
            target: "feagi-services",
            "Mapping update request: {} -> {} (existing_rules={}, new_rules={})",
            src_area_id,
            dst_area_id,
            existing_mapping.as_ref().map(|rules| rules.len()).unwrap_or(0),
            normalized_mapping_data.len()
        );

        if existing_mapping
            .as_ref()
            .is_some_and(|rules| rules == &normalized_mapping_data)
        {
            info!(
                target: "feagi-services",
                "Mapping unchanged for {} -> {}; skipping regeneration",
                src_area_id,
                dst_area_id
            );
            return Ok(MappingUpdateOutcome {
                synapse_count: self
                    .connectome
                    .read()
                    .count_mapping_synapses(&src_id, &dst_id),
                apply_mode: MappingApplyMode::InPlace,
            });
        }

        // Decision point: rules that differ from the stored ones only in plasticity settings
        // (see `ConnectomeManager::mapping_rules_differ_only_in_plasticity`) are applied in place;
        // anything that changes which synapses exist rebuilds the mapping.
        let plasticity_params_only = existing_mapping.as_ref().is_some_and(|old_rules| {
            feagi_brain_development::ConnectomeManager::mapping_rules_differ_only_in_plasticity(
                old_rules,
                &normalized_mapping_data,
            )
        });

        // Board rule first: a rejected edit must not reach the RuntimeGenome.
        {
            let manager = self.connectome.read();
            if !manager.board_rule_is_suspended() {
                feagi_brain_development::region_io_designation::validate_cross_region_mapping_proposal(
                    &manager,
                    &src_id,
                    &dst_id,
                    &normalized_mapping_data,
                )
                .map_err(ServiceError::from)?;
            }
        }

        // Update RuntimeGenome if available (CRITICAL for save/load persistence!)
        if let Some(genome) = self.current_genome.write().as_mut() {
            if let Some(src_area) = genome.cortical_areas.get_mut(&src_id) {
                update_cortical_mapping_dst_in_properties(
                    &mut src_area.properties,
                    &dst_area_id,
                    &normalized_mapping_data,
                )?;
                debug!(
                    target: "feagi-services",
                    "[GENOME-UPDATE] Updated cortical_mapping_dst for {} -> {} (connections={})",
                    src_area_id,
                    dst_area_id,
                    normalized_mapping_data.len()
                );
            } else {
                warn!(target: "feagi-services", "[GENOME-UPDATE] Source area {} not found in RuntimeGenome", src_area_id);
            }
        } else {
            warn!(target: "feagi-services", "[GENOME-UPDATE] No RuntimeGenome loaded - mapping will not persist");
        }

        // Update the cortical_mapping_dst property in ConnectomeManager
        let region_io = {
            let mut manager = self.connectome.write();
            manager
                .update_cortical_mapping(&src_id, &dst_id, normalized_mapping_data.clone())
                .map_err(|e| ServiceError::Backend(format!("Failed to update mapping: {}", e)))?;
            if plasticity_params_only {
                // Plasticity flag / parameters changed on otherwise identical rules: the set of
                // synapses and their learned weights stay as they are; only the plasticity
                // registration is refreshed (unregistered when plasticity is off).
                manager
                    .apply_mapping_plasticity_in_place(&src_id, &dst_id)
                    .map_err(|e| {
                        ServiceError::Backend(format!(
                            "Failed to apply plasticity update in place: {}",
                            e
                        ))
                    })?;
                info!(
                    target: "feagi-services",
                    "Mapping {} -> {}: plasticity-only update applied in place; synapses and weights kept",
                    src_area_id,
                    dst_area_id
                );
                return Ok(MappingUpdateOutcome {
                    synapse_count: manager.count_mapping_synapses(&src_id, &dst_id),
                    apply_mode: MappingApplyMode::InPlace,
                });
            }
            let previous_morphology = existing_mapping
                .as_ref()
                .and_then(|rules| rules.first())
                .and_then(|rule| rule.get("morphology_id"))
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string();
            let mapping_morphology = normalized_mapping_data
                .first()
                .and_then(|rule| rule.get("morphology_id"))
                .and_then(|value| value.as_str())
                .unwrap_or(previous_morphology.as_str())
                .to_string();
            let removed_class_outputs = manager.apply_classifier_mapping_change(
                &src_id.as_base_64(),
                &dst_id.as_base_64(),
                &mapping_morphology,
                normalized_mapping_data.is_empty(),
            );

            // Regenerate synapses for this mapping
            let synapse_count = manager
                .regenerate_synapses_for_mapping(&src_id, &dst_id)
                .map_err(|e| {
                    ServiceError::Backend(format!("Failed to regenerate synapses: {}", e))
                })?;

            // Recompute region IO registries after mapping change (critical for BV region boundary behavior)
            let region_io = manager.recompute_brain_region_io_registry().map_err(|e| {
                ServiceError::Backend(format!("Failed to recompute region IO registry: {}", e))
            })?;

            info!(
                target: "feagi-services",
                "Cortical mapping updated: {} synapses created",
                synapse_count
            );

            (synapse_count, region_io, removed_class_outputs)
        };

        // Refresh burst-runner caches so newly created twin areas are visualized immediately.
        // IMPORTANT: Call this after releasing the connectome write lock to avoid deadlocks.
        self.refresh_burst_runner_cache();

        // Persist updated region IO into RuntimeGenome so genome save/export stays consistent.
        if let Some(genome) = self.current_genome.write().as_mut() {
            genome.classifiers = self.connectome.read().list_classifiers();
            for output_id in &region_io.2 {
                if let Ok(cortical_id) = CorticalID::try_from_base_64(output_id) {
                    genome.cortical_areas.remove(&cortical_id);
                    for region in genome.brain_regions.values_mut() {
                        region.remove_area(&cortical_id);
                    }
                }
            }
            if let Some(twin_id) = removed_owned_twin_id {
                genome.cortical_areas.remove(&twin_id);
                for region in genome.brain_regions.values_mut() {
                    region.remove_area(&twin_id);
                }
                if let Some(memory_area) = genome.cortical_areas.get_mut(&dst_id) {
                    update_cortical_mapping_dst_in_properties(
                        &mut memory_area.properties,
                        &twin_id.as_base_64(),
                        &[],
                    )?;
                    if let Some(twins) = memory_area
                        .properties
                        .get_mut("memory_twin_areas")
                        .and_then(|value| value.as_object_mut())
                    {
                        twins.remove(&src_area_id);
                        if twins.is_empty() {
                            memory_area.properties.remove("memory_twin_areas");
                        }
                    }
                }
            }
            for (region_id, (inputs, outputs)) in region_io.1 {
                if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                    if inputs.is_empty() {
                        region.properties.remove("inputs");
                    } else {
                        region
                            .properties
                            .insert("inputs".to_string(), serde_json::json!(inputs));
                    }

                    if outputs.is_empty() {
                        region.properties.remove("outputs");
                    } else {
                        region
                            .properties
                            .insert("outputs".to_string(), serde_json::json!(outputs));
                    }
                } else {
                    warn!(
                        target: "feagi-services",
                        "Region '{}' not found in RuntimeGenome while persisting IO registry",
                        region_id
                    );
                }
            }
            {
                let manager = self.connectome.read();
                let region_ids: Vec<String> = genome.brain_regions.keys().cloned().collect();
                for region_id in region_ids {
                    if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                        copy_live_designated_io(&manager, region, &region_id);
                    }
                }
            }

            let manager = self.connectome.read();
            if let Some(memory_area) = manager.get_cortical_area(&dst_id) {
                if let Some(twin_map) = memory_area
                    .properties
                    .get("memory_twin_areas")
                    .and_then(|v| v.as_object())
                {
                    if let Some(genome_area) = genome.cortical_areas.get_mut(&dst_id) {
                        genome_area
                            .properties
                            .insert("memory_twin_areas".to_string(), serde_json::json!(twin_map));
                        if let Some(mapping) = memory_area.properties.get("cortical_mapping_dst") {
                            genome_area
                                .properties
                                .insert("cortical_mapping_dst".to_string(), mapping.clone());
                        }
                    }
                    let root_region_id = manager.get_root_region_id();
                    for twin_id_str in twin_map.values().filter_map(|v| v.as_str()) {
                        let Ok(twin_id) = CorticalID::try_from_base_64(twin_id_str) else {
                            continue;
                        };
                        if let Some(twin_area) = manager.get_cortical_area(&twin_id) {
                            genome.cortical_areas.insert(twin_id, twin_area.clone());
                        }
                        let Some(parent_region_id) =
                            manager.get_parent_region_id_for_area(&twin_id)
                        else {
                            continue;
                        };
                        if root_region_id.as_deref() == Some(parent_region_id.as_str()) {
                            warn!(
                                target: "feagi-services",
                                "Refusing to record twin {} in root; root is reserved for core, IPU, and OPU areas",
                                twin_id.as_base_64()
                            );
                            if let Some(root_id) = root_region_id.as_ref() {
                                if let Some(root_region) = genome.brain_regions.get_mut(root_id) {
                                    root_region.remove_area(&twin_id);
                                }
                            }
                            continue;
                        }
                        if let Some(region) = genome.brain_regions.get_mut(&parent_region_id) {
                            region.add_area(twin_id);
                        }
                        if let Some(root_id) = root_region_id.as_ref() {
                            if let Some(root_region) = genome.brain_regions.get_mut(root_id) {
                                root_region.remove_area(&twin_id);
                            }
                        }
                    }
                }
            }
        }

        Ok(MappingUpdateOutcome {
            synapse_count: region_io.0,
            apply_mode: MappingApplyMode::Rebuilt,
        })
    }

    // Note: unit tests for mapping persistence behavior are below in this module.

    async fn upsert_classifier(
        &self,
        classifier: feagi_structures::genomic::classifiers::Classifier,
    ) -> ServiceResult<()> {
        let (region_io, accepted_area_ids) = {
            let mut manager = self.connectome.write();
            if let Some(existing) = manager.get_classifier(&classifier.classifier_id).cloned() {
                if existing.parent_region_id != classifier.parent_region_id {
                    if let Some(old_region) =
                        manager.get_brain_region_mut(&existing.parent_region_id)
                    {
                        for area_id in existing.owned_area_ids() {
                            if let Ok(cortical_id) = CorticalID::try_from_base_64(&area_id) {
                                old_region.remove_area(&cortical_id);
                            }
                        }
                    }
                }
            }
            let accepted_area_ids = classifier_areas_allowed_in_region(
                &manager,
                &classifier.parent_region_id,
                classifier.owned_area_ids(),
            );
            if let Some(region) = manager.get_brain_region_mut(&classifier.parent_region_id) {
                for cortical_id in &accepted_area_ids {
                    region.add_area(*cortical_id);
                }
            }
            manager.upsert_classifier(classifier.clone());
            manager.reconfigure_classifier_scan(&classifier.sample_memory_id);
            let region_io = manager.recompute_brain_region_io_registry().map_err(|e| {
                ServiceError::Backend(format!(
                    "Failed to recompute region IO after classifier upsert: {}",
                    e
                ))
            })?;
            (region_io, accepted_area_ids)
        };
        if let Some(genome) = self.current_genome.write().as_mut() {
            if let Some(existing) = genome.classifiers.get(&classifier.classifier_id) {
                if existing.parent_region_id != classifier.parent_region_id {
                    if let Some(old_region) =
                        genome.brain_regions.get_mut(&existing.parent_region_id)
                    {
                        for area_id in existing.owned_area_ids() {
                            if let Ok(cortical_id) = CorticalID::try_from_base_64(&area_id) {
                                old_region.remove_area(&cortical_id);
                            }
                        }
                    }
                }
            }
            if let Some(region) = genome.brain_regions.get_mut(&classifier.parent_region_id) {
                for cortical_id in &accepted_area_ids {
                    region.add_area(*cortical_id);
                }
            }
            for (region_id, (inputs, outputs)) in region_io {
                if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                    if inputs.is_empty() {
                        region.properties.remove("inputs");
                    } else {
                        region
                            .properties
                            .insert("inputs".to_string(), serde_json::json!(inputs));
                    }
                    if outputs.is_empty() {
                        region.properties.remove("outputs");
                    } else {
                        region
                            .properties
                            .insert("outputs".to_string(), serde_json::json!(outputs));
                    }
                }
            }
            {
                let manager = self.connectome.read();
                let region_ids: Vec<String> = genome.brain_regions.keys().cloned().collect();
                for region_id in region_ids {
                    if let Some(region) = genome.brain_regions.get_mut(&region_id) {
                        copy_live_designated_io(&manager, region, &region_id);
                    }
                }
            }
            genome
                .classifiers
                .insert(classifier.classifier_id.clone(), classifier);
        }
        Ok(())
    }

    async fn import_region_port_encoding(
        &self,
        region_id: &str,
        entries: serde_json::Map<String, serde_json::Value>,
    ) -> ServiceResult<()> {
        let registry = self
            .connectome
            .write()
            .import_brain_region_port_encoding(region_id, &entries)
            .map_err(ServiceError::from)?;
        if let Some(genome) = self.current_genome.write().as_mut() {
            let manager = self.connectome.read();
            for rid in registry.keys() {
                if let Some(region) = genome.brain_regions.get_mut(rid) {
                    copy_live_port_encoding(&manager, region, rid);
                }
            }
        }
        Ok(())
    }

    async fn list_classifiers(&self) -> ServiceResult<Vec<ClassifierInfo>> {
        Ok(self
            .connectome
            .read()
            .list_classifiers()
            .into_values()
            .map(ClassifierInfo::from)
            .collect())
    }

    async fn assign_io_areas(
        &self,
        owner_agent_uuid: &str,
        label: &str,
        area_ids: Vec<String>,
    ) -> ServiceResult<String> {
        let ids = area_ids
            .iter()
            .map(|id| {
                CorticalID::try_from_base_64(id).map_err(|_| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: id.clone(),
                })
            })
            .collect::<ServiceResult<Vec<_>>>()?;
        let outcome = self
            .connectome
            .write()
            .assign_io_areas(owner_agent_uuid, label, &ids)
            .map_err(io_plate_error)?;
        self.sync_io_plates_to_genome();
        Ok(outcome.plate_id)
    }

    async fn unlock_io_plate(&self, plate_id: &str) -> ServiceResult<IoPlateUnlockResult> {
        let (cleared, removed) = self
            .connectome
            .write()
            .unlock_io_plate(plate_id)
            .map_err(io_plate_error)?;
        self.sync_io_plates_to_genome();
        let mut unlocked_area_ids: Vec<String> = cleared.iter().map(|c| c.as_base_64()).collect();
        unlocked_area_ids.sort();
        Ok(IoPlateUnlockResult {
            unlocked_area_ids,
            removed_mapping_count: removed,
        })
    }

    async fn set_io_plate_index_map(
        &self,
        owner_agent_uuid: &str,
        entries: std::collections::BTreeMap<String, u16>,
    ) -> ServiceResult<()> {
        {
            let mut manager = self.connectome.write();
            let plates = manager.list_io_plates();
            let plate_id =
                feagi_structures::genomic::io_plates::plate_for_owner(&plates, owner_agent_uuid)
                    .map(|(id, _)| id.clone())
                    .ok_or_else(|| ServiceError::NotFound {
                        resource: "IoPlate".to_string(),
                        id: owner_agent_uuid.to_string(),
                    })?;
            manager
                .set_io_plate_index_map(&plate_id, entries)
                .map_err(io_plate_error)?;
        }
        self.sync_io_plates_to_genome();
        Ok(())
    }

    async fn move_io_plate(&self, plate_id: &str, anchor: [i32; 3]) -> ServiceResult<()> {
        self.connectome
            .write()
            .move_io_plate(plate_id, anchor)
            .map_err(io_plate_error)?;
        self.sync_io_plates_to_genome();
        Ok(())
    }

    async fn set_io_plate_label(&self, plate_id: &str, label: &str) -> ServiceResult<()> {
        self.connectome
            .write()
            .set_io_plate_label(plate_id, label)
            .map_err(io_plate_error)?;
        self.sync_io_plates_to_genome();
        Ok(())
    }

    async fn set_io_plate_reservation_scope(
        &self,
        scope: Option<String>,
    ) -> ServiceResult<Vec<String>> {
        let dropped = self.connectome.write().set_io_plate_scope(scope);
        if !dropped.is_empty() {
            self.sync_io_plates_to_genome();
        }
        Ok(dropped)
    }

    async fn get_io_plate_reservation_scope(&self) -> ServiceResult<Option<String>> {
        Ok(self.connectome.read().io_plate_scope())
    }

    async fn list_io_plates(&self) -> ServiceResult<Vec<IoPlateInfo>> {
        let manager = self.connectome.read();
        let plates = manager.list_io_plates();
        Ok(feagi_structures::genomic::io_plates::sorted_plates(&plates)
            .into_iter()
            .map(|(id, plate)| io_plate_info(&manager, id, plate))
            .collect())
    }

    async fn get_io_plate_for_owner(
        &self,
        owner_agent_uuid: &str,
    ) -> ServiceResult<Option<IoPlateInfo>> {
        let manager = self.connectome.read();
        let plates = manager.list_io_plates();
        Ok(
            feagi_structures::genomic::io_plates::plate_for_owner(&plates, owner_agent_uuid)
                .map(|(id, plate)| io_plate_info(&manager, id, plate)),
        )
    }

    async fn get_io_plate_for_area(&self, area_id: &str) -> ServiceResult<Option<IoPlateInfo>> {
        let cortical_id =
            CorticalID::try_from_base_64(area_id).map_err(|_| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: area_id.to_string(),
            })?;
        let manager = self.connectome.read();
        let Some(area) = manager.get_cortical_area(&cortical_id) else {
            return Err(ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: area_id.to_string(),
            });
        };
        let plates = manager.list_io_plates();
        Ok(
            feagi_structures::genomic::io_plates::assigned_plate_id(&plates, area)
                .and_then(|id| plates.get_key_value(id))
                .map(|(id, plate)| io_plate_info(&manager, id, plate)),
        )
    }

    async fn reset_mapping_weights(
        &self,
        src_area_id: &str,
        dst_area_id: &str,
    ) -> ServiceResult<MappingWeightsResetInfo> {
        let (src_id, dst_id) = {
            let not_found = |id: &str| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: id.to_string(),
            };
            let src_id =
                CorticalID::try_from_base_64(src_area_id).map_err(|_| not_found(src_area_id))?;
            let dst_id =
                CorticalID::try_from_base_64(dst_area_id).map_err(|_| not_found(dst_area_id))?;
            let manager = self.connectome.read();
            if manager.get_cortical_area(&src_id).is_none() {
                return Err(not_found(src_area_id));
            }
            if manager.get_cortical_area(&dst_id).is_none() {
                return Err(not_found(dst_area_id));
            }
            (src_id, dst_id)
        };
        self.reset_mapping_weights_resolved(&src_id, &dst_id)
    }

    async fn reset_area_incoming_weights(
        &self,
        dst_area_id: &str,
    ) -> ServiceResult<AreaIncomingWeightsResetInfo> {
        let dst_id =
            CorticalID::try_from_base_64(dst_area_id).map_err(|_| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: dst_area_id.to_string(),
            })?;
        let sources = {
            let manager = self.connectome.read();
            if manager.get_cortical_area(&dst_id).is_none() {
                return Err(ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: dst_area_id.to_string(),
                });
            }
            manager.incoming_mapping_sources(&dst_id)
        };
        let mut out = AreaIncomingWeightsResetInfo {
            mappings_reset: 0,
            synapses_reset: 0,
        };
        for src_id in sources {
            let info = self.reset_mapping_weights_resolved(&src_id, &dst_id)?;
            out.mappings_reset += 1;
            out.synapses_reset += info.synapses_reset;
        }
        Ok(out)
    }

    async fn rekey_memory_twin_source(
        &self,
        memory_area_id: &str,
        old_src_area_id: &str,
        new_src_area_id: &str,
    ) -> ServiceResult<()> {
        {
            let mut manager = self.connectome.write();
            manager
                .rekey_memory_twin_source(memory_area_id, old_src_area_id, new_src_area_id)
                .map_err(|e| {
                    ServiceError::Backend(format!("Failed to rekey memory twin source: {}", e))
                })?;
        }
        if let Some(genome) = self.current_genome.write().as_mut() {
            if let Ok(memory_id) = CorticalID::try_from_base_64(memory_area_id) {
                let mut moved_twin_id: Option<String> = None;
                if let Some(area) = genome.cortical_areas.get_mut(&memory_id) {
                    if let Some(twins) = area
                        .properties
                        .get_mut("memory_twin_areas")
                        .and_then(|value| value.as_object_mut())
                    {
                        if let Some(twin_id) = twins.remove(old_src_area_id) {
                            moved_twin_id = twin_id.as_str().map(|value| value.to_string());
                            twins.insert(new_src_area_id.to_string(), twin_id);
                        }
                    }
                }
                if let Some(twin_b64) = moved_twin_id {
                    if let Ok(twin_id) = CorticalID::try_from_base_64(&twin_b64) {
                        if let Some(twin) = genome.cortical_areas.get_mut(&twin_id) {
                            twin.properties.insert(
                                "memory_twin_of".to_string(),
                                serde_json::json!(new_src_area_id),
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    async fn get_classifier(&self, classifier_id: &str) -> ServiceResult<ClassifierInfo> {
        self.connectome
            .read()
            .get_classifier(classifier_id)
            .cloned()
            .map(ClassifierInfo::from)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "classifier".to_string(),
                id: classifier_id.to_string(),
            })
    }

    async fn delete_classifier(&self, classifier_id: &str) -> ServiceResult<()> {
        let classifier = {
            let mut manager = self.connectome.write();
            manager
                .remove_classifier(classifier_id)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "classifier".to_string(),
                    id: classifier_id.to_string(),
                })?
        };
        if let Some(genome) = self.current_genome.write().as_mut() {
            genome.classifiers.remove(classifier_id);
        }
        let circuit_region_id = classifier.parent_region_id.clone();
        let delete_circuit = {
            let manager = self.connectome.read();
            manager
                .get_brain_region(&circuit_region_id)
                .and_then(|region| region.properties.get("classifier_circuit"))
                .and_then(|value| value.as_bool())
                == Some(true)
        };
        for area_id in classifier.owned_area_ids() {
            self.delete_cortical_area(&area_id).await?;
        }
        if delete_circuit {
            self.delete_brain_region(&circuit_region_id).await?;
        }
        Ok(())
    }

    // ========================================================================
    // CONNECTOME I/O OPERATIONS
    // ========================================================================

    #[cfg(feature = "connectome-io")]
    async fn export_connectome(
        &self,
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> ServiceResult<feagi_npu_neural::types::connectome::ConnectomeSnapshot> {
        info!(target: "feagi-services", "Exporting connectome via service layer");

        // Get NPU from ConnectomeManager (which has reference to NPU)
        // Note: get_npu() returns Option<&Arc<...>>, so we need to clone the Arc
        // to use it outside the lock scope
        let npu_arc = {
            let connectome = self.connectome.read();
            let npu_opt = connectome.get_npu();
            npu_opt
                .ok_or_else(|| {
                    ServiceError::Backend("NPU not connected to ConnectomeManager".to_string())
                })?
                .clone()
        };

        // Export connectome from NPU
        // Note: export_connectome() is on RustNPU, but we have DynamicNPU
        // We need to handle both F32 and INT8 variants
        use tracing::debug;
        let lock_start = std::time::Instant::now();
        let thread_id = std::thread::current().id();
        debug!(
            "[NPU-LOCK] CONNECTOME-SERVICE: Thread {:?} attempting NPU lock for export_connectome at {:?}",
            thread_id, lock_start
        );
        let snapshot = {
            let npu_lock = npu_arc.lock().unwrap();
            let lock_acquired = std::time::Instant::now();
            let lock_wait = lock_acquired.duration_since(lock_start);
            debug!(
                "[NPU-LOCK] CONNECTOME-SERVICE: Thread {:?} acquired lock after {:.2}ms wait for export_connectome",
                thread_id,
                lock_wait.as_secs_f64() * 1000.0
            );
            match &*npu_lock {
                feagi_npu_burst_engine::DynamicNPU::F32(npu_f32) => npu_f32.export_connectome(),
                feagi_npu_burst_engine::DynamicNPU::INT8(npu_int8) => npu_int8.export_connectome(),
            }
        };
        let lock_released = std::time::Instant::now();
        let total_duration = lock_released.duration_since(lock_start);
        debug!(
            "[NPU-LOCK] CONNECTOME-SERVICE: Thread {:?} RELEASED NPU lock after export_connectome (total: {:.2}ms)",
            thread_id,
            total_duration.as_secs_f64() * 1000.0
        );

        info!(target: "feagi-services", "✅ Connectome exported: {} neurons, {} synapses",
            snapshot.neurons.count, snapshot.synapses.count);

        let mut snapshot = snapshot;
        {
            // Brain-instance runtime state: saved here, never in the genome.
            let (areas, mappings) = self.connectome.read().learning_frozen_switches();
            snapshot.learning_frozen_memory_areas =
                areas.iter().map(|id| id.as_base_64()).collect();
            snapshot.learning_frozen_mappings = mappings
                .iter()
                .map(|(s, d)| (s.as_base_64(), d.as_base_64()))
                .collect();
        }
        if let Some(mut genome) = self.current_genome.read().clone() {
            {
                let manager = self.connectome.read();
                crate::impls::genome_service_impl::sync_runtime_genome_from_connectome(
                    &mut genome,
                    &manager,
                );
            }
            let (memory_ids, plastic, region_ids) =
                crate::impls::genome_service_impl::architecture_indexes_from_genome(&genome);
            snapshot.set_architecture_indexes(memory_ids, plastic, region_ids);
            if mode == feagi_npu_neural::types::connectome::ConnectomePersistMode::Lite {
                // Rebuilding the brain does not need the change log, and it can be far
                // larger than the genome it describes.
                genome.change_history.clear();
            }
            match feagi_evolutionary::save_genome_to_json(&genome) {
                Ok(json) => snapshot.genome_json = Some(json),
                Err(e) => {
                    return Err(ServiceError::Internal(format!(
                        "Failed to attach genome to connectome snapshot: {}",
                        e
                    )));
                }
            }
        }

        #[cfg(feature = "plasticity")]
        attach_long_term_memory_to_snapshot(&self.connectome, &mut snapshot)?;
        #[cfg(not(feature = "plasticity"))]
        snapshot.retain_regular_and_long_term_memory_synapses(&HashSet::new());

        #[cfg(feature = "plasticity")]
        validate_exported_long_term_memory(
            &self.connectome,
            &snapshot,
            mode == feagi_npu_neural::types::connectome::ConnectomePersistMode::Lite,
        )?;

        if mode == feagi_npu_neural::types::connectome::ConnectomePersistMode::Lite {
            snapshot = build_lite_snapshot(snapshot)?;
        } else {
            snapshot.persist_mode =
                feagi_npu_neural::types::connectome::ConnectomePersistMode::Full;
        }

        Ok(snapshot)
    }

    #[cfg(feature = "connectome-io")]
    async fn import_connectome(
        &self,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ) -> ServiceResult<ConnectomeImportOutcome> {
        // A connectome snapshot ends with a running genome just like a genome JSON
        // load does, so it must leave the same `genome_state` behind for health_check.
        let (result, restored_state) = self.import_connectome_transactional(snapshot).await;
        match restored_state {
            // The previous brain is live again, so its state stands. The error says so, so a
            // caller that tracks state around this call can put its own back.
            Some(state) => {
                feagi_state_manager::StateManager::instance()
                    .read()
                    .set_genome_state(state);
                result.map_err(|error| ServiceError::RolledBack(Box::new(error)))
            }
            None => {
                crate::impls::genome_service_impl::record_genome_transition_outcome(&result);
                result
            }
        }
    }
}

/// The live brain as it was before an import began replacing it.
#[cfg(feature = "connectome-io")]
struct LiveBrainCapture {
    /// Full export: neurons, synapses, memory, and the embedded genome.
    snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    /// The stored RuntimeGenome exactly as held (the export carries it only as JSON).
    genome: Option<feagi_evolutionary::RuntimeGenome>,
    genome_state: feagi_state_manager::GenomeState,
    genome_validity: Option<bool>,
}

impl ConnectomeServiceImpl {
    /// Import a snapshot, or leave the previous brain in place.
    ///
    /// The live brain is captured with the regular full export before anything is replaced.
    /// An error after replacement began restores that capture through the regular import and
    /// returns the original error. The second value is the genome state to publish when the
    /// previous brain was restored; `None` when nothing was replaced or the restore failed.
    #[cfg(feature = "connectome-io")]
    async fn import_connectome_transactional(
        &self,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ) -> (
        ServiceResult<ConnectomeImportOutcome>,
        Option<feagi_state_manager::GenomeState>,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};

        let prior = match self.capture_live_brain().await {
            Ok(prior) => prior,
            Err(e) => {
                return (
                    Err(ServiceError::Backend(format!(
                        "Cannot import connectome: the live brain could not be captured for rollback: {e}"
                    ))),
                    None,
                )
            }
        };
        let replaced = AtomicBool::new(false);
        let error = match self.import_connectome_inner(snapshot, &replaced).await {
            Ok(outcome) => return (Ok(outcome), None),
            Err(error) => error,
        };
        if !replaced.load(Ordering::SeqCst) {
            return (Err(error), None);
        }
        warn!(target: "feagi-services", "Connectome import failed after replacing the brain; restoring the previous brain: {error}");
        let genome_state = prior.genome_state;
        match self.restore_live_brain(prior).await {
            Ok(()) => (Err(error), Some(genome_state)),
            Err(rollback_error) => {
                warn!(target: "feagi-services", "Rollback of the previous brain failed: {rollback_error}");
                (Err(error), None)
            }
        }
    }

    /// Capture the live brain with the regular export, plus the stored genome and state flags.
    #[cfg(feature = "connectome-io")]
    async fn capture_live_brain(&self) -> ServiceResult<LiveBrainCapture> {
        let snapshot = self
            .export_connectome(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full)
            .await?;
        let state = feagi_state_manager::StateManager::instance();
        let state = state.read();
        Ok(LiveBrainCapture {
            snapshot,
            genome: self.current_genome.read().clone(),
            genome_state: state.get_genome_state(),
            genome_validity: state.get_core_state().get_genome_validity(),
        })
    }

    /// Put a captured brain back with the regular full import, then its stored genome and flags.
    #[cfg(feature = "connectome-io")]
    async fn restore_live_brain(&self, prior: LiveBrainCapture) -> ServiceResult<()> {
        let unused = std::sync::atomic::AtomicBool::new(false);
        self.import_connectome_inner(prior.snapshot, &unused)
            .await?;
        let timestep_s = prior
            .genome
            .as_ref()
            .map(|genome| genome.physiology.simulation_timestep);
        *self.current_genome.write() = prior.genome;
        feagi_state_manager::StateManager::instance()
            .read()
            .get_core_state()
            .set_genome_validity(prior.genome_validity);
        if let Some(timestep_s) = timestep_s {
            self.apply_restored_genome_burst_frequency(timestep_s)?;
        }
        self.refresh_burst_runner_cache();
        Ok(())
    }

    /// Replace the brain from `snapshot`. `replaced` is set once the live brain is touched, so
    /// the caller knows whether an error needs a rollback.
    #[cfg(feature = "connectome-io")]
    async fn import_connectome_inner(
        &self,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
        replaced: &std::sync::atomic::AtomicBool,
    ) -> ServiceResult<ConnectomeImportOutcome> {
        info!(target: "feagi-services", "Importing connectome via service layer: {} neurons, {} synapses",
            snapshot.neurons.count, snapshot.synapses.count);

        snapshot.validate().map_err(|e| {
            ServiceError::InvalidInput(format!("Invalid connectome snapshot: {}", e))
        })?;

        // Validator chain verdict for the embedded genome, surfaced as `genome_validity`
        // in health_check. A snapshot without genome_json has nothing to validate
        // beyond `snapshot.validate()` above, which already passed.
        let mut genome_validity = Some(true);
        let parse_embedded_genome = |genome_json: &str| {
            feagi_evolutionary::load_genome_with_report(genome_json).map_err(|e| {
                ServiceError::InvalidInput(format!(
                    "Connectome snapshot genome_json is invalid: {}",
                    e
                ))
            })
        };

        let mut snapshot = snapshot;
        #[allow(unused_mut)]
        let mut outcome = ConnectomeImportOutcome::default();
        let mut lite_overlay_needed = false;
        let mut restored_simulation_timestep_s: Option<f64> = None;
        if snapshot.is_lite_mode() {
            let genome_json = snapshot.genome_json.clone().ok_or_else(|| {
                ServiceError::InvalidInput(
                    "Lite connectome snapshot requires embedded genome_json".to_string(),
                )
            })?;
            let (genome, report) = parse_embedded_genome(&genome_json)?;
            replaced.store(true, std::sync::atomic::Ordering::SeqCst);
            genome_validity = Some(report.is_blocking_clean());
            restored_simulation_timestep_s = Some(genome.physiology.simulation_timestep);
            rebuild_connectome_from_genome(&self.connectome, &genome)?;
            *self.current_genome.write() = Some(genome);
            {
                let manager = self.connectome.read();
                remap_snapshot_cortical_indexes(&manager, &mut snapshot)?;
            }
            // A row whose replay frames no longer fit its area's pattern shape is left out
            // (with its frames and synapses) instead of aborting the whole load.
            #[cfg(feature = "plasticity")]
            {
                outcome.memory_neurons_skipped =
                    skip_incompatible_long_term_memory_rows(&self.connectome, &mut snapshot);
            }
            #[cfg(feature = "plasticity")]
            {
                outcome.memory_neurons_without_change_record =
                    rehash_lite_long_term_memory_patterns(&self.connectome, &mut snapshot)?;
            }
            lite_overlay_needed = true;
        } else {
            if let Some(ref genome_json) = snapshot.genome_json {
                let (mut genome, report) = parse_embedded_genome(genome_json)?;
                replaced.store(true, std::sync::atomic::Ordering::SeqCst);
                stamp_snapshot_cortical_indexes(&mut genome, &snapshot)?;
                genome_validity = Some(report.is_blocking_clean());
                restored_simulation_timestep_s = Some(genome.physiology.simulation_timestep);
                self.apply_runtime_genome_to_connectome(&genome)?;
                *self.current_genome.write() = Some(genome);
            } else {
                // A full snapshot without an embedded genome leaves the loaded genome alone, but
                // when none was ever stored (fresh start, connectome-only load) save/export would
                // fail with "No RuntimeGenome stored" while the brain is live. Seed an empty one;
                // the sync below fills areas, regions and morphologies from the live connectome.
                replaced.store(true, std::sync::atomic::Ordering::SeqCst);
                let mut slot = self.current_genome.write();
                if slot.is_none() {
                    *slot = Some(empty_runtime_genome("connectome-import"));
                }
            }

            {
                let manager = self.connectome.read();
                remap_snapshot_cortical_indexes(&manager, &mut snapshot)?;
            }

            let npu_arc = {
                let connectome = self.connectome.read();
                connectome.get_npu().cloned()
            };
            if let Some(npu_arc) = npu_arc {
                let mut npu_lock = npu_arc.lock().unwrap();
                npu_lock.apply_connectome_snapshot(&snapshot).map_err(|e| {
                    ServiceError::Backend(format!("Failed to apply connectome: {}", e))
                })?;
            }
            // The snapshot apply replaces neuron storage and the propagation engine, which drops
            // every per-area flag (PSP uniformity, MP-driven PSP, baseline PSC, degeneration):
            // push them again from the restored areas, then rebuild the homeostat registry.
            self.connectome
                .read()
                .sync_cortical_area_flags_to_npu()
                .map_err(ServiceError::from)?;
            self.connectome
                .read()
                .reregister_rate_modulated_leak_for_all_areas();
            self.sync_modulators_after_full_import()?;
        }

        // Records come back in id form for both modes, so the next save still has them. Rows
        // whose record no longer resolves load without one and join the legacy count.
        #[cfg(feature = "plasticity")]
        {
            let unresolved = restore_long_term_memory_from_snapshot(&self.connectome, &snapshot)?;
            merge_rows_without_change_record(
                &mut outcome.memory_neurons_without_change_record,
                unresolved,
            );
        }

        if lite_overlay_needed {
            apply_lite_synapse_overlay(&self.connectome, &snapshot)?;
        }

        {
            // Learning-freeze switches come back exactly as saved (empty when the snapshot
            // carries none), after the areas and mappings they name exist.
            let parse = |id: &String| CorticalID::try_from_base_64(id).ok();
            let areas: Vec<CorticalID> = snapshot
                .learning_frozen_memory_areas
                .iter()
                .filter_map(parse)
                .collect();
            let mappings: Vec<(CorticalID, CorticalID)> = snapshot
                .learning_frozen_mappings
                .iter()
                .filter_map(|(s, d)| Some((parse(s)?, parse(d)?)))
                .collect();
            self.connectome
                .read()
                .restore_learning_frozen_switches(&areas, &mappings);
        }

        restore_episodic_runtime_from_snapshot(&self.connectome, &snapshot)?;

        // Episode links (memory.capture) come back with their edge flag but, in lite rows,
        // without a modulation group. This runs after the long-term neurons are mapped to
        // their areas (a link is matched to its loop by its source neuron's area). It
        // registers each memory area's sequential_memory loop again (a full load reset the
        // NPU's loop table) and stamps the loop's group and PSP on the links.
        let restamped = self.connectome.read().refresh_sequential_loops();
        if restamped > 0 {
            info!(target: "feagi-services", "Connectome import re-stamped {} episode link(s)", restamped);
        }

        // The snapshot apply, memory restore and overlay changed neurons and synapses without
        // the build-time bookkeeping, so set the health-facing totals from what is held.
        self.connectome
            .read()
            .sync_totals_from_runtime()
            .map_err(ServiceError::from)?;

        if let Some(genome) = self.current_genome.write().as_mut() {
            let manager = self.connectome.read();
            crate::impls::genome_service_impl::sync_runtime_genome_from_connectome(
                genome, &manager,
            );
        }

        {
            let manager = self.connectome.read();
            manager.refresh_all_connectome_hashes();
        }
        feagi_state_manager::StateManager::instance()
            .read()
            .get_core_state()
            .set_genome_validity(genome_validity);
        self.record_connectome_as_genome_load();
        if let Some(timestep_s) = restored_simulation_timestep_s {
            self.apply_restored_genome_burst_frequency(timestep_s)?;
        }
        self.refresh_burst_runner_cache();
        self.clear_published_activity();

        if let Some(summary) = outcome.skipped_summary() {
            warn!(target: "feagi-services", "Connectome import skipped memory neurons: {}", summary);
        }
        Ok(outcome)
    }
}

/// Empty genome shell for a brain that was loaded without genome data; callers fill its
/// structure from the live connectome via `sync_runtime_genome_from_connectome`.
fn empty_runtime_genome(id: &str) -> feagi_evolutionary::RuntimeGenome {
    feagi_evolutionary::RuntimeGenome {
        metadata: feagi_evolutionary::GenomeMetadata {
            genome_id: id.to_string(),
            genome_title: id.to_string(),
            genome_description: String::new(),
            version: "3.0".to_string(),
            timestamp: 0.0,
            brain_regions_root: None,
        },
        cortical_areas: HashMap::new(),
        brain_regions: HashMap::new(),
        classifiers: HashMap::new(),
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
    }
}

#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn attach_long_term_memory_to_snapshot(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    use feagi_npu_neural::types::connectome::SerializableLongTermMemoryNeuron;

    let ltm = collect_long_term_memory_neurons(connectome)?;
    let ltm_ids: HashSet<u32> = ltm.iter().map(|n| n.neuron_id).collect();
    // Creation keeps change steps by upstream neuron id. They are resolved to voxel position
    // below, before any validator or skip looks at the rows.
    let id_records: HashMap<u32, feagi_npu_plasticity::MemoryChangeRecord> = ltm
        .iter()
        .filter_map(|detail| Some((detail.neuron_id, detail.change_record.clone()?)))
        .collect();
    snapshot.long_term_memory_neurons = ltm
        .into_iter()
        .map(|detail| SerializableLongTermMemoryNeuron {
            neuron_id: detail.neuron_id,
            cortical_area_idx: detail.cortical_area_idx,
            cortical_id: connectome
                .read()
                .get_cortical_id(detail.cortical_area_idx)
                .map(|id| id.as_base_64()),
            pattern_hash: detail.pattern_hash,
            is_longterm_memory: detail.is_longterm_memory,
            is_active: detail.is_active,
            lifespan_current: detail.lifespan_current,
            lifespan_initial: detail.lifespan_initial,
            lifespan_growth_rate: detail.lifespan_growth_rate,
            creation_burst: detail.creation_burst,
            last_activation_burst: detail.last_activation_burst,
            activation_count: detail.activation_count,
            spatial_signature: detail.spatial_signature,
            class_channels: detail.class_channels,
            class_channel_weights: detail.class_channel_weights,
            change_record: None,
            episode_members: detail.episode_members,
        })
        .collect();
    resolve_change_records_for_export(connectome, snapshot, &id_records);
    snapshot.retain_regular_and_long_term_memory_synapses(&ltm_ids);
    attach_long_term_memory_replay_frames(connectome, snapshot, &ltm_ids)?;
    // Rows that no longer fit their area are left out of the artifact, so a save never writes
    // what the loader would skip.
    let skipped = skip_incompatible_long_term_memory_rows(connectome, snapshot);
    if !skipped.is_empty() {
        warn!(
            target: "feagi-services",
            "Connectome export left out memory neurons that no longer fit their area: {:?}",
            skipped
        );
    }
    Ok(())
}

/// What a lite row needs in the artifact so import can rebuild its pattern hash.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiteRowNeeds {
    /// The stored pattern hash is the record, and import keeps it.
    Nothing,
    /// Fired-set modes: the pattern is rebuilt from replay frames.
    ReplayFrames,
    /// Change modes: the pattern is rebuilt from the row's id-independent change steps.
    ChangeSteps,
}

/// The one predicate for what a lite row needs. Export validation, the incompatible-row
/// skip and the import rehash all use it, so save and load never disagree.
///
/// A memory area fed only by other memory areas does not form a twin, so it needs nothing:
/// its stored pattern hash is the record. Otherwise the area's current effective MP mode
/// decides: change modes need change steps, fired-set modes need replay frames. A row that
/// carries a change record inside an area that is no longer change-encoded is a leftover of
/// a mode switch (the switch only purges rows that have replay frames); its hash can no
/// longer be matched or rebuilt, so it needs nothing and is kept as stored.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn lite_row_needs(
    manager: &ConnectomeManager,
    memory_id: &CorticalID,
    row_has_change_record: bool,
) -> LiteRowNeeds {
    use feagi_structures::genomic::cortical_area::CorticalAreaType;

    let fed_by_non_memory_area = manager
        .get_episodic_memory_upstream_cortical_areas(memory_id)
        .iter()
        .any(|idx| {
            match manager
                .get_cortical_id(*idx)
                .and_then(|id| manager.get_cortical_area(id))
            {
                Some(area) => !matches!(area.cortical_type, CorticalAreaType::Memory(_)),
                None => true,
            }
        });
    if !fed_by_non_memory_area {
        return LiteRowNeeds::Nothing;
    }
    let area_is_change_encoded = live_memory_area_shape(manager, memory_id)
        .is_some_and(|shape| shape.mp_mode().change_encoding().is_some());
    if area_is_change_encoded {
        LiteRowNeeds::ChangeSteps
    } else if row_has_change_record {
        LiteRowNeeds::Nothing
    } else {
        LiteRowNeeds::ReplayFrames
    }
}

#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
type VoxelCoordinate = (u32, u32, u32);
/// Neuron ids of one area at each voxel, ascending. The position of an id in its voxel's list
/// is its in-voxel ordinal: the one rule lite synapse references and change records share.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
type NeuronsByVoxel = HashMap<VoxelCoordinate, Vec<u32>>;
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
type VoxelIndexes = HashMap<u32, NeuronsByVoxel>;

/// Every neuron of one area grouped by voxel, ids ascending. `Err` names a neuron that has no
/// coordinates.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn neurons_by_voxel(
    npu: &feagi_npu_burst_engine::DynamicNPU,
    area_idx: u32,
) -> Result<NeuronsByVoxel, u32> {
    let mut by_voxel = NeuronsByVoxel::new();
    for neuron_id in npu.get_neurons_in_cortical_area(area_idx) {
        let coordinates = npu.get_neuron_coordinates(neuron_id).ok_or(neuron_id)?;
        by_voxel.entry(coordinates).or_default().push(neuron_id);
    }
    for ids in by_voxel.values_mut() {
        ids.sort_unstable();
    }
    Ok(by_voxel)
}

/// Voxel index of each requested area, one pass per area. An area with a coordinate-less
/// neuron is left out, so records that need it do not resolve.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn voxel_indexes_for_areas(
    npu: &feagi_npu_burst_engine::DynamicNPU,
    areas: &HashSet<u32>,
) -> VoxelIndexes {
    areas
        .iter()
        .filter_map(|area_idx| Some((*area_idx, neurons_by_voxel(npu, *area_idx).ok()?)))
        .collect()
}

/// The neuron at a voxel and in-voxel ordinal, or `None` when the area has no such neuron.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn neuron_at_voxel_ordinal(
    by_voxel: &NeuronsByVoxel,
    voxel: VoxelCoordinate,
    ordinal: u32,
) -> Option<u32> {
    by_voxel.get(&voxel)?.get(ordinal as usize).copied()
}

/// Voxel and in-voxel ordinal of every neuron in a voxel index: the inverse of
/// [`neuron_at_voxel_ordinal`].
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn voxel_ordinals(by_voxel: &NeuronsByVoxel) -> HashMap<u32, (VoxelCoordinate, u32)> {
    by_voxel
        .iter()
        .flat_map(|(voxel, ids)| {
            ids.iter()
                .enumerate()
                .map(move |(ordinal, id)| (*id, (*voxel, ordinal as u32)))
        })
        .collect()
}

/// Id form of a saved voxel-keyed change record, resolved against the live voxel index. The
/// record's upstream cortical ids become live indexes, the per-step columns follow ascending
/// live index (the order the detector hashes in) and each step's pairs are ordered by id.
/// `None` when an upstream area is not live, repeats, or a voxel ordinal has no neuron.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn change_record_to_ids(
    record: &feagi_npu_neural::types::connectome::SerializableChangeRecord,
    live_indexes: &HashMap<String, u32>,
    voxel_indexes: &VoxelIndexes,
) -> Option<feagi_npu_plasticity::MemoryChangeRecord> {
    let mut order: Vec<(u32, usize)> = record
        .upstream_cortical_ids
        .iter()
        .enumerate()
        .map(|(position, id)| live_indexes.get(id).map(|idx| (*idx, position)))
        .collect::<Option<_>>()?;
    order.sort_unstable();
    if order.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    let steps = record
        .steps
        .iter()
        .map(|step| {
            order
                .iter()
                .map(|(live_idx, position)| {
                    let entries = step.get(*position)?;
                    if entries.is_empty() {
                        return Some(Vec::new());
                    }
                    let by_voxel = voxel_indexes.get(live_idx)?;
                    let mut pairs = entries
                        .iter()
                        .map(|&(x, y, z, ordinal, bucket)| {
                            Some((
                                neuron_at_voxel_ordinal(by_voxel, (x, y, z), ordinal)?,
                                bucket,
                            ))
                        })
                        .collect::<Option<Vec<_>>>()?;
                    pairs.sort_unstable_by_key(|(id, _)| *id);
                    Some(pairs)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    Some(feagi_npu_plasticity::MemoryChangeRecord {
        upstream_areas: order.iter().map(|(idx, _)| *idx).collect(),
        steps,
    })
}

/// Voxel form of a change record kept by neuron id: ids become `(voxel, in-voxel ordinal)` and
/// upstream indexes become cortical ids. `None` when an upstream area has no name, or an id no
/// longer resolves (deleted neuron, or an id outside the area).
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn change_record_to_voxels(
    record: &feagi_npu_plasticity::MemoryChangeRecord,
    located: &HashMap<u32, HashMap<u32, (VoxelCoordinate, u32)>>,
    cortical_area_names: &ahash::AHashMap<u32, String>,
) -> Option<feagi_npu_neural::types::connectome::SerializableChangeRecord> {
    let upstream_cortical_ids = record
        .upstream_areas
        .iter()
        .map(|idx| cortical_area_names.get(idx).cloned())
        .collect::<Option<Vec<String>>>()?;
    let steps = record
        .steps
        .iter()
        .map(|step| {
            if step.len() != record.upstream_areas.len() {
                return None;
            }
            step.iter()
                .zip(&record.upstream_areas)
                .map(|(entries, area_idx)| {
                    let mut resolved = entries
                        .iter()
                        .map(|&(neuron_id, bucket)| {
                            let ((x, y, z), ordinal) = *located.get(area_idx)?.get(&neuron_id)?;
                            Some((x, y, z, ordinal, bucket))
                        })
                        .collect::<Option<Vec<_>>>()?;
                    resolved.sort_unstable();
                    Some(resolved)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    Some(
        feagi_npu_neural::types::connectome::SerializableChangeRecord {
            upstream_cortical_ids,
            steps,
        },
    )
}

/// Resolve the id-form change records of exported long-term rows to voxel position. One pass
/// per upstream area, shared by all rows, under one NPU lock. A row whose record cannot be
/// resolved (no NPU, an area with a coordinate-less neuron, an id that no longer exists) is
/// left without a record: a legacy row that keeps its stored hash.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn resolve_change_records_for_export(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    id_records: &HashMap<u32, feagi_npu_plasticity::MemoryChangeRecord>,
) {
    let areas: HashSet<u32> = snapshot
        .long_term_memory_neurons
        .iter()
        .filter_map(|neuron| id_records.get(&neuron.neuron_id))
        .flat_map(|record| record.upstream_areas.iter().copied())
        .collect();
    if areas.is_empty() {
        return;
    }
    let npu_arc = connectome.read().get_npu().cloned();
    let guard = npu_arc.as_ref().and_then(|npu_arc| npu_arc.lock().ok());
    let located: HashMap<u32, HashMap<u32, (VoxelCoordinate, u32)>> = match &guard {
        Some(npu) => voxel_indexes_for_areas(npu, &areas)
            .into_iter()
            .map(|(area_idx, by_voxel)| (area_idx, voxel_ordinals(&by_voxel)))
            .collect(),
        None => HashMap::new(),
    };
    drop(guard);
    let names = snapshot.cortical_area_names.clone();
    for neuron in &mut snapshot.long_term_memory_neurons {
        neuron.change_record = id_records
            .get(&neuron.neuron_id)
            .and_then(|record| change_record_to_voxels(record, &located, &names));
    }
}

/// Reject snapshots whose long-term memory rows can never be imported again.
///
/// Import resolves each long-term memory neuron back to a memory cortical area and, for
/// lite artifacts, rebuilds its pattern hash from replay frames when a non-memory source
/// feeds it. A row that points at a non-memory area, or a lite row with a voxel source and
/// no replay frames, produces an artifact that FEAGI will always refuse. A memory-to-memory
/// row has no twin and is stored from its pattern hash.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn validate_exported_long_term_memory(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    require_replay_frames: bool,
) -> ServiceResult<()> {
    if snapshot.long_term_memory_neurons.is_empty() {
        return Ok(());
    }
    let manager = connectome.read();
    if let Some(row) = incompatible_long_term_memory_rows(&manager, snapshot).first() {
        return Err(ServiceError::InvalidState(format!(
            "Cannot export LTM neuron {} in memory area '{}': {}",
            row.neuron_id, row.memory_cortical_id, row.mismatch
        )));
    }
    let mut legacy_change_rows: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    for neuron in &snapshot.long_term_memory_neurons {
        if !neuron.is_longterm_memory || !neuron.is_active {
            continue;
        }
        // An episode neuron's hash is its ordered member ids, and memory neuron ids survive a
        // lite rebuild: it needs no replay frames and no rehash.
        if !neuron.episode_members.is_empty() {
            continue;
        }
        let memory_id = manager
            .get_cortical_id(neuron.cortical_area_idx)
            .copied()
            .ok_or_else(|| {
                ServiceError::InvalidState(format!(
                    "Cannot export LTM neuron {}: cortical idx {} is not registered",
                    neuron.neuron_id, neuron.cortical_area_idx
                ))
            })?;
        let memory_area = manager.get_cortical_area(&memory_id).ok_or_else(|| {
            ServiceError::InvalidState(format!(
                "Cannot export LTM neuron {}: cortical area '{}' is unavailable",
                neuron.neuron_id,
                memory_id.as_base_64()
            ))
        })?;
        if feagi_evolutionary::extract_memory_properties(&memory_area.properties).is_none() {
            return Err(ServiceError::InvalidState(format!(
                "Cannot export LTM neuron {}: cortical area '{}' is not a memory area",
                neuron.neuron_id,
                memory_id.as_base_64()
            )));
        }
        if !require_replay_frames {
            continue;
        }
        match lite_row_needs(&manager, &memory_id, neuron.change_record.is_some()) {
            LiteRowNeeds::Nothing => continue,
            LiteRowNeeds::ChangeSteps => {
                // A row without a usable record keeps its stored hash.
                if neuron.change_record.is_none() {
                    *legacy_change_rows
                        .entry(memory_id.as_base_64())
                        .or_default() += 1;
                }
                continue;
            }
            LiteRowNeeds::ReplayFrames => {}
        }
        let has_frames = snapshot
            .long_term_memory_replay_frames
            .iter()
            .any(|(neuron_id, frames)| *neuron_id == neuron.neuron_id && !frames.is_empty());
        if !has_frames {
            return Err(ServiceError::InvalidState(format!(
                "Cannot export lite LTM neuron {} in memory area '{}': no replay frames are available to rebuild its pattern",
                neuron.neuron_id,
                memory_id.as_base_64()
            )));
        }
    }
    for (area, count) in &legacy_change_rows {
        warn!(
            target: "feagi-services",
            "Lite export keeps {} change-encoded long-term memory neuron(s) in area {} with their stored hash: they have no usable change record (none was stored, or its upstream neurons no longer resolve), so a lite load cannot rebuild their pattern",
            count,
            area
        );
    }
    Ok(())
}

/// One long-term memory row whose replay frames no longer fit its area's pattern shape.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
struct IncompatibleLtmRow {
    neuron_id: u32,
    memory_cortical_id: String,
    mismatch: feagi_npu_plasticity::MemoryShapeMismatch,
}

/// Pattern shape (temporal depth, episodic upstream set, MP mode) of a live memory area.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn live_memory_area_shape(
    manager: &ConnectomeManager,
    memory_id: &CorticalID,
) -> Option<feagi_npu_plasticity::MemoryAreaShape> {
    let area = manager.get_cortical_area(memory_id)?;
    let props = feagi_evolutionary::extract_memory_properties(&area.properties)?;
    let mode = feagi_brain_development::memory_mp_mode(&area.properties, &props).ok()?;
    Some(feagi_npu_plasticity::MemoryAreaShape::new(
        props.temporal_depth,
        manager.get_episodic_memory_upstream_cortical_areas(memory_id),
        mode,
    ))
}

/// Live cortical index for every area name and replay-frame upstream id the snapshot mentions.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn live_idx_by_cortical_id(
    manager: &ConnectomeManager,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let ids = snapshot
        .cortical_area_names
        .values()
        .chain(
            snapshot
                .long_term_memory_replay_frames
                .iter()
                .flat_map(|(_, frames)| frames.iter())
                .filter_map(|frame| frame.upstream_cortical_id.as_ref()),
        )
        .chain(
            snapshot
                .long_term_memory_neurons
                .iter()
                .filter_map(|neuron| neuron.change_record.as_ref())
                .flat_map(|record| record.upstream_cortical_ids.iter()),
        );
    for name in ids {
        if let Ok(id) = CorticalID::try_from_base_64(name) {
            if let Some(idx) = manager.get_cortical_idx(&id) {
                map.insert(name.clone(), idx);
            }
        }
    }
    map
}

/// First reason a change record does not fit the area's live pattern shape, or `None`.
///
/// The record must hold one step per window transition and name exactly the area's live
/// upstream set. Upstream ids resolve through `live_idx`, since indexes are reassigned by a
/// lite rebuild.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn change_record_mismatch(
    record: &feagi_npu_neural::types::connectome::SerializableChangeRecord,
    shape: &feagi_npu_plasticity::MemoryAreaShape,
    live_idx: &HashMap<String, u32>,
) -> Option<feagi_npu_plasticity::MemoryShapeMismatch> {
    use feagi_npu_plasticity::MemoryShapeMismatch;

    let expected_steps = shape.temporal_depth().saturating_sub(1);
    if record.steps.len() as u32 != expected_steps {
        return Some(MemoryShapeMismatch::ChangeStepsMismatch {
            steps: record.steps.len() as u32,
            expected: expected_steps,
        });
    }
    let mut resolved: Vec<u32> = Vec::with_capacity(record.upstream_cortical_ids.len());
    for id in &record.upstream_cortical_ids {
        match live_idx.get(id) {
            Some(idx) => resolved.push(*idx),
            None => return Some(MemoryShapeMismatch::ChangeUpstreamMismatch),
        }
    }
    resolved.sort_unstable();
    let same_set = resolved == shape.upstream_areas();
    let well_shaped = record
        .steps
        .iter()
        .all(|step| step.len() == record.upstream_cortical_ids.len());
    (!same_set || !well_shaped).then_some(MemoryShapeMismatch::ChangeUpstreamMismatch)
}

/// Active long-term memory rows that do not fit their area's current pattern shape: replay
/// frames for fired-set rows, change records for change-encoded rows. This is the one
/// predicate behind the save validator, the save-side exclusion and the loader skip, so save
/// and load never disagree.
///
/// Only rows the lite loader would rebuild are judged (`lite_row_needs`): the area has
/// episodic upstream areas and at least one of them is not a memory area. Rows without
/// frames or a record are left to the existing presence checks and the legacy-row path.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn incompatible_long_term_memory_rows(
    manager: &ConnectomeManager,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> Vec<IncompatibleLtmRow> {
    use feagi_npu_plasticity::{MemoryShapeMismatch, ReplayFrameShape};

    let frames_by_neuron: HashMap<u32, &Vec<_>> = snapshot
        .long_term_memory_replay_frames
        .iter()
        .map(|(neuron_id, frames)| (*neuron_id, frames))
        .collect();
    let live_idx = live_idx_by_cortical_id(manager, snapshot);
    type Judged = Option<(LiteRowNeeds, feagi_npu_plasticity::MemoryAreaShape)>;
    let mut judged_by_area: HashMap<(u32, bool), Judged> = HashMap::new();
    let mut rows = Vec::new();
    for neuron in &snapshot.long_term_memory_neurons {
        if !neuron.is_longterm_memory || !neuron.is_active {
            continue;
        }
        // An episode neuron's hash is its ordered member ids, and memory neuron ids survive a
        // lite rebuild: it needs no replay frames and no rehash.
        if !neuron.episode_members.is_empty() {
            continue;
        }
        let Some(memory_id) = manager.get_cortical_id(neuron.cortical_area_idx).copied() else {
            continue;
        };
        let has_record = neuron.change_record.is_some();
        let judged = judged_by_area
            .entry((neuron.cortical_area_idx, has_record))
            .or_insert_with(|| {
                let shape = live_memory_area_shape(manager, &memory_id)?;
                if shape.upstream_areas().is_empty() {
                    return None;
                }
                match lite_row_needs(manager, &memory_id, has_record) {
                    LiteRowNeeds::Nothing => None,
                    needs => Some((needs, shape)),
                }
            })
            .as_ref();
        let Some((needs, shape)) = judged else {
            continue;
        };
        let mismatch = match (needs, neuron.change_record.as_ref()) {
            (LiteRowNeeds::ChangeSteps, Some(record)) => {
                change_record_mismatch(record, shape, &live_idx)
            }
            // Replay frames judge fired-set rows, and rows a change area inherited from a
            // fired-set era (they have frames and no record).
            _ => {
                let Some(frames) = frames_by_neuron.get(&neuron.neuron_id) else {
                    continue;
                };
                let mut shaped = Vec::with_capacity(frames.len());
                let mut unresolved = None;
                for frame in frames.iter() {
                    let saved_idx = frame.upstream_area_idx;
                    match resolve_replay_upstream_index(
                        saved_idx,
                        frame.upstream_cortical_id.as_deref(),
                        snapshot
                            .cortical_area_names
                            .get(&saved_idx)
                            .map(String::as_str),
                        &live_idx,
                        shape.upstream_areas(),
                    ) {
                        Ok(upstream_area_idx) => shaped.push(ReplayFrameShape {
                            offset: frame.offset,
                            upstream_area_idx,
                            has_membrane_potentials: frame.membrane_potentials.is_some(),
                        }),
                        Err(_) => {
                            unresolved = Some(MemoryShapeMismatch::UpstreamNotConfigured {
                                upstream_area_idx: saved_idx,
                            });
                            break;
                        }
                    }
                }
                unresolved.or_else(|| shape.mismatch(&shaped))
            }
        };
        if let Some(mismatch) = mismatch {
            rows.push(IncompatibleLtmRow {
                neuron_id: neuron.neuron_id,
                memory_cortical_id: memory_id.as_base_64(),
                mismatch,
            });
        }
    }
    rows
}

/// Remove incompatible long-term memory rows from a snapshot: the rows, their replay frames and
/// every synapse that touches them. Returns the skipped count per memory area with reasons.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn skip_incompatible_long_term_memory_rows(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> Vec<MemoryNeuronsSkipped> {
    use feagi_npu_neural::types::connectome::SerializableNeuronReference;

    let bad = {
        let manager = connectome.read();
        incompatible_long_term_memory_rows(&manager, snapshot)
    };
    if bad.is_empty() {
        return Vec::new();
    }
    let bad_ids: HashSet<u32> = bad.iter().map(|row| row.neuron_id).collect();
    snapshot
        .long_term_memory_neurons
        .retain(|neuron| !bad_ids.contains(&neuron.neuron_id));
    snapshot
        .long_term_memory_replay_frames
        .retain(|(neuron_id, _)| !bad_ids.contains(neuron_id));
    snapshot.lite_synapses.retain(|synapse| {
        let touches_skipped = |reference: &SerializableNeuronReference| {
            matches!(
                reference,
                SerializableNeuronReference::LongTermMemory { snapshot_neuron_id, .. }
                    if bad_ids.contains(snapshot_neuron_id)
            )
        };
        !touches_skipped(&synapse.source) && !touches_skipped(&synapse.target)
    });
    if snapshot.synapses.count > 0 {
        let remaining = snapshot.long_term_memory_id_set();
        snapshot.retain_regular_and_long_term_memory_synapses(&remaining);
    }

    let mut per_area: std::collections::BTreeMap<String, MemoryNeuronsSkipped> =
        std::collections::BTreeMap::new();
    for row in &bad {
        let entry = per_area
            .entry(row.memory_cortical_id.clone())
            .or_insert_with(|| MemoryNeuronsSkipped {
                cortical_id: row.memory_cortical_id.clone(),
                count: 0,
                reasons: Default::default(),
            });
        entry.count += 1;
        *entry
            .reasons
            .entry(row.mismatch.key().to_string())
            .or_default() += 1;
    }
    per_area.into_values().collect()
}

// The production caller is plasticity-gated. The connectome-io test calls this directly.
#[cfg(all(feature = "connectome-io", any(test, feature = "plasticity")))]
fn attach_long_term_memory_replay_frames(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ltm_ids: &HashSet<u32>,
) -> ServiceResult<()> {
    use feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame;

    let npu_arc = {
        let manager = connectome.read();
        manager.get_npu().cloned()
    };
    let Some(npu_arc) = npu_arc else {
        snapshot.long_term_memory_replay_frames = Vec::new();
        return Ok(());
    };
    let npu = npu_arc.lock().map_err(|_| {
        ServiceError::Backend("Failed to lock NPU for replay-frame export".to_string())
    })?;
    snapshot.long_term_memory_replay_frames = npu
        .export_memory_replay_frames()
        .into_iter()
        .filter(|(neuron_id, _)| ltm_ids.contains(neuron_id))
        .map(|(neuron_id, frames)| {
            (
                neuron_id,
                frames
                    .into_iter()
                    .map(|frame| SerializableMemoryReplayFrame {
                        offset: frame.offset,
                        upstream_area_idx: frame.upstream_area_idx,
                        upstream_cortical_id: snapshot
                            .cortical_area_names
                            .get(&frame.upstream_area_idx)
                            .cloned(),
                        coords: frame.coords,
                        membrane_potentials: frame.membrane_potentials,
                    })
                    .collect(),
            )
        })
        .collect();
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn build_lite_snapshot(
    mut snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<feagi_npu_neural::types::connectome::ConnectomeSnapshot> {
    use feagi_npu_neural::types::connectome::{
        ConnectomePersistMode, SerializableNeuronReference, SerializableSemanticSynapse,
        SerializableSynapseArray,
    };

    if snapshot.genome_json.is_none() {
        return Err(ServiceError::InvalidState(
            "Lite connectome export requires a loaded runtime genome".to_string(),
        ));
    }

    let plastic_pairs: HashSet<(String, String)> =
        snapshot.plastic_mappings.iter().cloned().collect();
    let memory_ids: HashSet<String> = snapshot.memory_area_ids.iter().cloned().collect();
    let mut endpoint_by_neuron_id: HashMap<u32, SerializableNeuronReference> = HashMap::new();
    let mut coordinate_ordinals: HashMap<(u32, u32, u32, u32), u32> = HashMap::new();

    for neuron_id in 0..snapshot.neurons.count {
        if !snapshot
            .neurons
            .valid_mask
            .get(neuron_id)
            .copied()
            .unwrap_or(false)
        {
            continue;
        }
        let cortical_idx = *snapshot
            .neurons
            .cortical_areas
            .get(neuron_id)
            .ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Neuron {} has no cortical area in full snapshot",
                    neuron_id
                ))
            })?;
        let cortical_id = snapshot
            .cortical_area_names
            .get(&cortical_idx)
            .cloned()
            .ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Neuron {} references unregistered cortical idx {}",
                    neuron_id, cortical_idx
                ))
            })?;
        let coordinate_offset = neuron_id.saturating_mul(3);
        let x = *snapshot
            .neurons
            .coordinates
            .get(coordinate_offset)
            .ok_or_else(|| ServiceError::InvalidInput("Missing neuron X coordinate".to_string()))?;
        let y = *snapshot
            .neurons
            .coordinates
            .get(coordinate_offset + 1)
            .ok_or_else(|| ServiceError::InvalidInput("Missing neuron Y coordinate".to_string()))?;
        let z = *snapshot
            .neurons
            .coordinates
            .get(coordinate_offset + 2)
            .ok_or_else(|| ServiceError::InvalidInput("Missing neuron Z coordinate".to_string()))?;
        let ordinal = coordinate_ordinals
            .entry((cortical_idx, x, y, z))
            .or_insert(0);
        endpoint_by_neuron_id.insert(
            neuron_id as u32,
            SerializableNeuronReference::Regular {
                cortical_id,
                x,
                y,
                z,
                neuron_index: *ordinal,
            },
        );
        *ordinal += 1;
    }

    for neuron in &snapshot.long_term_memory_neurons {
        if neuron.is_longterm_memory && neuron.is_active {
            let cortical_id = neuron
                .cortical_id
                .clone()
                .or_else(|| {
                    snapshot
                        .cortical_area_names
                        .get(&neuron.cortical_area_idx)
                        .cloned()
                })
                .ok_or_else(|| {
                    ServiceError::InvalidInput(format!(
                        "LTM neuron {} has no stable cortical identity",
                        neuron.neuron_id
                    ))
                })?;
            endpoint_by_neuron_id.insert(
                neuron.neuron_id,
                SerializableNeuronReference::LongTermMemory {
                    snapshot_neuron_id: neuron.neuron_id,
                    cortical_id,
                },
            );
        }
    }

    let mut lite_synapses: Vec<SerializableSemanticSynapse> = Vec::new();
    let mut stale_synapse_count = 0usize;
    let mut first_stale_synapse: Option<(usize, u32, u32)> = None;
    for i in 0..snapshot.synapses.count {
        if i < snapshot.synapses.valid_mask.len() && !snapshot.synapses.valid_mask[i] {
            continue;
        }
        let source_id = snapshot.synapses.source_neurons[i];
        let target_id = snapshot.synapses.target_neurons[i];
        // A synapse can be marked valid while one of its endpoint neurons was pruned/
        // deactivated in the same tick (neuron and synapse validity are tracked
        // independently). Rather than aborting the entire lite snapshot over a single
        // stale edge, skip that synapse and keep the rest of the connectome save intact.
        let (Some(source), Some(target)) = (
            endpoint_by_neuron_id.get(&source_id).cloned(),
            endpoint_by_neuron_id.get(&target_id).cloned(),
        ) else {
            stale_synapse_count += 1;
            first_stale_synapse.get_or_insert((i, source_id, target_id));
            continue;
        };
        let source_cortical_id = semantic_reference_cortical_id(&source);
        let target_cortical_id = semantic_reference_cortical_id(&target);
        let touches_ltm = matches!(source, SerializableNeuronReference::LongTermMemory { .. })
            || matches!(target, SerializableNeuronReference::LongTermMemory { .. });
        let touches_memory_area =
            memory_ids.contains(source_cortical_id) || memory_ids.contains(target_cortical_id);
        let in_plastic_mapping = plastic_pairs.contains(&(
            source_cortical_id.to_string(),
            target_cortical_id.to_string(),
        ));
        if touches_ltm || touches_memory_area || in_plastic_mapping {
            lite_synapses.push(SerializableSemanticSynapse {
                source,
                target,
                weight: snapshot.synapses.weights[i],
                postsynaptic_potential: snapshot.synapses.postsynaptic_potentials[i],
                synapse_type: snapshot.synapses.types[i],
                delay_bursts: snapshot
                    .synapses
                    .delay_bursts
                    .get(i)
                    .copied()
                    .unwrap_or(1)
                    .max(1),
                edge_flags: snapshot.synapses.edge_flags.get(i).copied().unwrap_or(0),
                eligibility_trace: snapshot
                    .synapses
                    .eligibility_traces
                    .get(i)
                    .copied()
                    .unwrap_or(0.0),
            });
        }
    }
    if let Some((first_index, first_source, first_target)) = first_stale_synapse {
        tracing::warn!(
            "Skipped {} stale synapses in lite snapshot; first stale edge index={} source={} target={}. Valid synapses must not reference deleted neurons",
            stale_synapse_count,
            first_index,
            first_source,
            first_target
        );
    }

    snapshot.lite_synapses = lite_synapses;
    snapshot.synapses = SerializableSynapseArray::default();
    snapshot.persist_mode = ConnectomePersistMode::Lite;
    snapshot = snapshot.to_lite_snapshot();
    Ok(snapshot)
}

#[cfg(feature = "connectome-io")]
fn semantic_reference_cortical_id(
    reference: &feagi_npu_neural::types::connectome::SerializableNeuronReference,
) -> &str {
    use feagi_npu_neural::types::connectome::SerializableNeuronReference;

    match reference {
        SerializableNeuronReference::Regular { cortical_id, .. }
        | SerializableNeuronReference::LongTermMemory { cortical_id, .. } => cortical_id,
    }
}

#[cfg(feature = "connectome-io")]
fn rebuild_connectome_from_genome(
    connectome: &Arc<RwLock<ConnectomeManager>>,
    genome: &feagi_evolutionary::RuntimeGenome,
) -> ServiceResult<()> {
    {
        let mut manager = connectome.write();
        manager
            .prepare_for_new_genome()
            .map_err(ServiceError::from)?;
        manager
            .resize_for_genome(genome)
            .map_err(ServiceError::from)?;
    }
    let mut neuro = Neuroembryogenesis::new(connectome.clone());
    neuro
        .develop_from_genome(genome)
        .map_err(|e| ServiceError::Backend(format!("Neuroembryogenesis failed: {}", e)))?;
    {
        let mut manager = connectome.write();
        manager
            .ensure_core_cortical_areas()
            .map_err(|e| ServiceError::Backend(format!("Failed to ensure core areas: {}", e)))?;
    }
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn apply_lite_synapse_overlay(
    connectome: &Arc<RwLock<ConnectomeManager>>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    use feagi_npu_neural::types::connectome::SerializableNeuronReference;

    if snapshot.lite_synapses.is_empty()
        && snapshot.plastic_mappings.is_empty()
        && snapshot.memory_area_ids.is_empty()
    {
        return Ok(());
    }

    let mut replaced_mappings: HashSet<(String, String)> =
        snapshot.plastic_mappings.iter().cloned().collect();
    let memory_ids: HashSet<&str> = snapshot
        .memory_area_ids
        .iter()
        .map(String::as_str)
        .collect();
    let genome_json = snapshot.genome_json.as_deref().ok_or_else(|| {
        ServiceError::InvalidInput(
            "Lite connectome snapshot requires embedded genome_json".to_string(),
        )
    })?;
    let genome = feagi_evolutionary::load_genome_from_json(genome_json).map_err(|e| {
        ServiceError::InvalidInput(format!("Connectome snapshot genome_json is invalid: {}", e))
    })?;
    for (source_id, area) in &genome.cortical_areas {
        let source_id_b64 = source_id.as_base_64();
        let Some(destinations) = area
            .properties
            .get("cortical_mapping_dst")
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        for target_id_b64 in destinations.keys() {
            if memory_ids.contains(source_id_b64.as_str())
                || memory_ids.contains(target_id_b64.as_str())
            {
                replaced_mappings.insert((source_id_b64.clone(), target_id_b64.clone()));
            }
        }
    }

    let mapping_neurons: Vec<(Vec<NeuronId>, Vec<NeuronId>)> = {
        let manager = connectome.read();
        let mut result = Vec::new();
        for (src_id, dst_id) in replaced_mappings {
            let src = CorticalID::try_from_base_64(&src_id).map_err(|e| {
                ServiceError::InvalidInput(format!(
                    "Invalid plastic mapping source '{}': {}",
                    src_id, e
                ))
            })?;
            let dst = CorticalID::try_from_base_64(&dst_id).map_err(|e| {
                ServiceError::InvalidInput(format!(
                    "Invalid plastic mapping destination '{}': {}",
                    dst_id, e
                ))
            })?;
            let src_neurons: Vec<NeuronId> = manager
                .get_neurons_in_area(&src)
                .into_iter()
                .map(|n| NeuronId(n as u32))
                .collect();
            let dst_neurons: Vec<NeuronId> = manager
                .get_neurons_in_area(&dst)
                .into_iter()
                .map(|n| NeuronId(n as u32))
                .collect();
            if !src_neurons.is_empty() && !dst_neurons.is_empty() {
                result.push((src_neurons, dst_neurons));
            }
        }
        result
    };

    type NeuronsByCoordinate = HashMap<(u32, u32, u32), Vec<u32>>;
    let area_neurons_by_coordinate: std::cell::RefCell<HashMap<String, NeuronsByCoordinate>> =
        std::cell::RefCell::new(HashMap::new());
    let resolve_reference = |reference: &SerializableNeuronReference| -> ServiceResult<NeuronId> {
        match reference {
            SerializableNeuronReference::LongTermMemory {
                snapshot_neuron_id,
                cortical_id,
            } => {
                let cortical_id_parsed =
                    CorticalID::try_from_base_64(cortical_id).map_err(|e| {
                        ServiceError::InvalidInput(format!(
                            "Invalid LTM cortical id '{}': {}",
                            cortical_id, e
                        ))
                    })?;
                let manager = connectome.read();
                if manager.get_cortical_idx(&cortical_id_parsed).is_none() {
                    return Err(ServiceError::InvalidInput(format!(
                        "LTM cortical area '{}' is not registered after genome rebuild",
                        cortical_id
                    )));
                }
                Ok(NeuronId(*snapshot_neuron_id))
            }
            SerializableNeuronReference::Regular {
                cortical_id,
                x,
                y,
                z,
                neuron_index,
            } => {
                let cortical_id_parsed =
                    CorticalID::try_from_base_64(cortical_id).map_err(|e| {
                        ServiceError::InvalidInput(format!(
                            "Invalid regular cortical id '{}': {}",
                            cortical_id, e
                        ))
                    })?;
                // One pass per area (coordinate -> ascending ids), not one scan per reference.
                let mut cache = area_neurons_by_coordinate.borrow_mut();
                let by_coordinate = cache.entry(cortical_id.clone()).or_insert_with(|| {
                    let manager = connectome.read();
                    let mut map: NeuronsByCoordinate = HashMap::new();
                    for neuron_id in manager.get_neurons_in_area(&cortical_id_parsed) {
                        map.entry(manager.get_neuron_coordinates(neuron_id))
                            .or_default()
                            .push(neuron_id as u32);
                    }
                    for ids in map.values_mut() {
                        ids.sort_unstable();
                    }
                    map
                });
                let matches: &[u32] = by_coordinate
                    .get(&(*x, *y, *z))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                matches
                    .get(*neuron_index as usize)
                    .copied()
                    .map(NeuronId)
                    .ok_or_else(|| {
                        ServiceError::InvalidInput(format!(
                            "Cannot resolve neuron {} at ({},{},{}) index {} after genome rebuild",
                            cortical_id, x, y, z, neuron_index
                        ))
                    })
            }
        }
    };

    let mut resolved_synapses = Vec::with_capacity(snapshot.lite_synapses.len());
    for semantic_synapse in &snapshot.lite_synapses {
        let source = resolve_reference(&semantic_synapse.source)?;
        let target = resolve_reference(&semantic_synapse.target)?;
        resolved_synapses.push((source, target, semantic_synapse));
    }

    let npu_arc = {
        let manager = connectome.read();
        manager.get_npu().cloned().ok_or_else(|| {
            ServiceError::Backend("NPU not connected to ConnectomeManager".to_string())
        })?
    };
    let mut npu = npu_arc
        .lock()
        .map_err(|_| ServiceError::Backend("Failed to lock NPU for lite overlay".to_string()))?;

    for (sources, targets) in mapping_neurons {
        npu.remove_synapses_from_sources_to_targets(sources, targets);
    }

    // The mapping prune above cleared every genome-built edge of the replaced pairs, and
    // memory-neuron edges do not exist after a genome rebuild, so the saved edges are added as
    // one batch (no per-edge lookup). A repeated (source, target) pair keeps its last row, as
    // the previous remove-then-add per edge did.
    let mut last_row: HashMap<(u32, u32), usize> = HashMap::with_capacity(resolved_synapses.len());
    for (row, (source, target, _)) in resolved_synapses.iter().enumerate() {
        last_row.insert((source.0, target.0), row);
    }
    let kept = resolved_synapses
        .iter()
        .enumerate()
        .filter(|(row, (source, target, _))| last_row.get(&(source.0, target.0)) == Some(row))
        .map(|(_, entry)| entry);
    let capacity = last_row.len();
    let mut sources = Vec::with_capacity(capacity);
    let mut targets = Vec::with_capacity(capacity);
    let mut weights = Vec::with_capacity(capacity);
    let mut psps = Vec::with_capacity(capacity);
    let mut types = Vec::with_capacity(capacity);
    let mut flags = Vec::with_capacity(capacity);
    let mut delays = Vec::with_capacity(capacity);
    let mut traces = Vec::with_capacity(capacity);
    for (source, target, semantic_synapse) in kept {
        sources.push(*source);
        targets.push(*target);
        weights.push(SynapticWeight(semantic_synapse.weight));
        psps.push(SynapticPsp(semantic_synapse.postsynaptic_potential));
        types.push(match semantic_synapse.synapse_type {
            1 => SynapseType::Inhibitory,
            _ => SynapseType::Excitatory,
        });
        flags.push(semantic_synapse.edge_flags);
        delays.push(semantic_synapse.delay_bursts);
        traces.push(semantic_synapse.eligibility_trace);
    }
    let first_new_index = npu.synapse_count();
    npu.add_synapses_batch(sources, targets, weights, psps, types, Some(flags), delays)
        .map_err(|e| {
            ServiceError::Backend(format!("Failed to apply lite synapse overlay: {}", e))
        })?;
    if traces.iter().any(|trace| *trace != 0.0)
        && !npu.set_synapse_eligibility_traces_from(first_new_index, &traces)
    {
        return Err(ServiceError::Backend(format!(
            "Failed to apply eligibility traces from synapse index {}",
            first_new_index
        )));
    }
    npu.rebuild_synapse_index();
    Ok(())
}

#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn collect_long_term_memory_neurons(
    connectome: &RwLock<ConnectomeManager>,
) -> ServiceResult<Vec<feagi_npu_plasticity::MemoryNeuronDetail>> {
    let executor = {
        let manager = connectome.read();
        manager.get_plasticity_executor().cloned()
    };
    let Some(executor) = executor else {
        return Ok(Vec::new());
    };
    let exec = executor
        .lock()
        .map_err(|_| ServiceError::Backend("Failed to lock plasticity executor".to_string()))?;
    exec.export_long_term_memory_neurons()
        .map_err(ServiceError::Backend)
}

/// Map a saved replay-frame area onto one of the memory area's live episodic sources.
///
/// Lite import rebuilds the genome, so numeric cortical indexes from the file are not
/// the live indexes. A frame is accepted when its index is already a configured source,
/// or when its cortical id (or the snapshot name for that index) resolves to one.
/// A memory area with a single episodic source accepts a stale index against that source:
/// the coordinates are rehashed there instead of failing the upload.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn resolve_replay_upstream_index(
    frame_upstream_idx: u32,
    upstream_cortical_id: Option<&str>,
    snapshot_area_name: Option<&str>,
    cortical_id_to_live_idx: &HashMap<String, u32>,
    configured_upstream: &[u32],
) -> ServiceResult<u32> {
    if configured_upstream
        .binary_search(&frame_upstream_idx)
        .is_ok()
    {
        return Ok(frame_upstream_idx);
    }
    for candidate in [upstream_cortical_id, snapshot_area_name]
        .into_iter()
        .flatten()
    {
        if let Some(&live_idx) = cortical_id_to_live_idx.get(candidate) {
            if configured_upstream.binary_search(&live_idx).is_ok() {
                return Ok(live_idx);
            }
        }
    }
    if let [only_upstream] = configured_upstream {
        warn!(
            "Replay upstream area {} is not an episodic source; rehashing against the only configured source {}",
            frame_upstream_idx, only_upstream
        );
        return Ok(*only_upstream);
    }
    Err(ServiceError::InvalidInput(format!(
        "replay upstream area {frame_upstream_idx} is not configured"
    )))
}

#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn rehash_lite_long_term_memory_patterns(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<Vec<MemoryNeuronsWithoutChangeRecord>> {
    use feagi_npu_plasticity::{MpChangeEncoding, PatternConfig, PatternDetector};

    struct RehashPlan {
        neuron_id: u32,
        memory_area_idx: u32,
        temporal_depth: u32,
        upstream_areas: Vec<u32>,
    }
    /// A change-encoded row, rebuilt from the change record the row carries.
    struct ChangeRehashPlan {
        neuron_pos: usize,
        memory_cortical_id: String,
        encoding: MpChangeEncoding,
        upstream_areas: Vec<u32>,
    }

    let (plans, change_plans, mut legacy_change_rows, cortical_id_to_live_idx) = {
        let manager = connectome.read();
        let cortical_id_to_live_idx = live_idx_by_cortical_id(&manager, snapshot);
        let mut plans = Vec::new();
        let mut change_plans = Vec::new();
        let mut legacy_change_rows: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for (neuron_pos, neuron) in snapshot.long_term_memory_neurons.iter().enumerate() {
            if !neuron.is_longterm_memory || !neuron.is_active {
                continue;
            }
            // An episode neuron's hash is its ordered member ids, and memory neuron ids survive a
            // lite rebuild: it needs no replay frames and no rehash.
            if !neuron.episode_members.is_empty() {
                continue;
            }
            let memory_id = manager
                .get_cortical_id(neuron.cortical_area_idx)
                .copied()
                .ok_or_else(|| {
                    ServiceError::InvalidInput(format!(
                        "Cannot rehash LTM neuron {}: memory cortical idx {} is not registered",
                        neuron.neuron_id, neuron.cortical_area_idx
                    ))
                })?;
            let memory_area = manager.get_cortical_area(&memory_id).ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: memory area '{}' is unavailable",
                    neuron.neuron_id,
                    memory_id.as_base_64()
                ))
            })?;
            let memory_properties = feagi_evolutionary::extract_memory_properties(
                &memory_area.properties,
            )
            .ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: cortical area '{}' is not a memory area",
                    neuron.neuron_id,
                    memory_id.as_base_64()
                ))
            })?;
            let mut upstream_areas =
                manager.get_episodic_memory_upstream_cortical_areas(&memory_id);
            upstream_areas.sort_unstable();
            if upstream_areas.is_empty() {
                continue;
            }
            match lite_row_needs(&manager, &memory_id, neuron.change_record.is_some()) {
                LiteRowNeeds::Nothing => continue,
                LiteRowNeeds::ReplayFrames => plans.push(RehashPlan {
                    neuron_id: neuron.neuron_id,
                    memory_area_idx: neuron.cortical_area_idx,
                    temporal_depth: memory_properties.temporal_depth,
                    upstream_areas,
                }),
                LiteRowNeeds::ChangeSteps => {
                    // A row without a usable record keeps its stored hash.
                    if neuron.change_record.is_none() {
                        *legacy_change_rows
                            .entry(memory_id.as_base_64())
                            .or_default() += 1;
                        continue;
                    }
                    let encoding = live_memory_area_shape(&manager, &memory_id)
                        .and_then(|shape| shape.mp_mode().change_encoding())
                        .ok_or_else(|| {
                            ServiceError::InvalidInput(format!(
                                "Cannot rehash LTM neuron {}: area '{}' has no change encoding",
                                neuron.neuron_id,
                                memory_id.as_base_64()
                            ))
                        })?;
                    change_plans.push(ChangeRehashPlan {
                        neuron_pos,
                        memory_cortical_id: memory_id.as_base_64(),
                        encoding,
                        upstream_areas,
                    });
                }
            }
        }
        (
            plans,
            change_plans,
            legacy_change_rows,
            cortical_id_to_live_idx,
        )
    };
    if plans.is_empty() && change_plans.is_empty() {
        return Ok(rows_without_change_record(legacy_change_rows, "Lite load"));
    }
    let npu_arc = connectome
        .read()
        .get_npu()
        .cloned()
        .ok_or_else(|| ServiceError::Backend("NPU is not connected".to_string()))?;

    let detector = PatternDetector::new(PatternConfig::default());
    let npu = npu_arc
        .lock()
        .map_err(|_| ServiceError::Backend("Failed to lock NPU for LTM rehash".to_string()))?;
    let mut rebuilt_hashes = HashMap::new();
    let mut neurons_by_area_and_voxel = VoxelIndexes::new();
    for upstream_area_idx in plans
        .iter()
        .flat_map(|plan| plan.upstream_areas.iter().copied())
        .chain(
            change_plans
                .iter()
                .flat_map(|plan| plan.upstream_areas.iter().copied()),
        )
        .collect::<HashSet<_>>()
    {
        let neurons_by_voxel = neurons_by_voxel(&npu, upstream_area_idx).map_err(|neuron_id| {
            ServiceError::InvalidState(format!(
                "Cannot rehash lite LTM patterns: rebuilt neuron {} has no coordinates",
                neuron_id
            ))
        })?;
        neurons_by_area_and_voxel.insert(upstream_area_idx, neurons_by_voxel);
    }

    let snapshot_area_names = snapshot.cortical_area_names.clone();
    for plan in plans {
        let frames = snapshot
            .long_term_memory_replay_frames
            .iter_mut()
            .find_map(|(neuron_id, frames)| (*neuron_id == plan.neuron_id).then_some(frames))
            .ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: lite snapshot has no replay frames",
                    plan.neuron_id
                ))
            })?;
        let upstream_count = plan.upstream_areas.len();
        let mut timestep_bitmaps =
            vec![HashSet::new(); plan.temporal_depth as usize * upstream_count];

        for frame in frames.iter_mut() {
            let saved_upstream_idx = frame.upstream_area_idx;
            let snapshot_area_name = snapshot_area_names
                .get(&saved_upstream_idx)
                .map(String::as_str);
            let resolved_upstream = resolve_replay_upstream_index(
                saved_upstream_idx,
                frame.upstream_cortical_id.as_deref(),
                snapshot_area_name,
                &cortical_id_to_live_idx,
                &plan.upstream_areas,
            )
            .map_err(|error| {
                ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: {error}",
                    plan.neuron_id
                ))
            })?;
            frame.upstream_area_idx = resolved_upstream;
            let upstream_position = plan
                .upstream_areas
                .binary_search(&frame.upstream_area_idx)
                .map_err(|_| {
                    ServiceError::InvalidInput(format!(
                        "Cannot rehash LTM neuron {}: replay upstream area {} is not configured",
                        plan.neuron_id, frame.upstream_area_idx
                    ))
                })?;
            if frame.offset >= plan.temporal_depth {
                return Err(ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: replay offset {} exceeds temporal depth {}",
                    plan.neuron_id, frame.offset, plan.temporal_depth
                )));
            }
            let unique_coords: HashSet<(u32, u32, u32)> = frame.coords.iter().copied().collect();
            if unique_coords.len() != frame.coords.len() {
                return Err(ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: replay frame contains multiple neurons at one voxel",
                    plan.neuron_id
                )));
            }
            let bitmap_index = frame.offset as usize * upstream_count + upstream_position;
            for &(x, y, z) in &frame.coords {
                let matches = neurons_by_area_and_voxel
                    .get(&frame.upstream_area_idx)
                    .and_then(|neurons_by_voxel| neurons_by_voxel.get(&(x, y, z)))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if matches.len() != 1 {
                    return Err(ServiceError::InvalidInput(format!(
                        "Cannot rehash LTM neuron {}: expected one rebuilt neuron at area {} voxel ({},{},{}), found {}",
                        plan.neuron_id,
                        frame.upstream_area_idx,
                        x,
                        y,
                        z,
                        matches.len()
                    )));
                }
                timestep_bitmaps[bitmap_index].insert(matches[0]);
            }
        }

        let pattern = detector
            .detect_pattern(
                plan.memory_area_idx,
                &plan.upstream_areas,
                0,
                timestep_bitmaps,
                Some(plan.temporal_depth),
            )
            .ok_or_else(|| {
                ServiceError::InvalidInput(format!(
                    "Cannot rehash LTM neuron {}: replay frames contain no activity",
                    plan.neuron_id
                ))
            })?;
        rebuilt_hashes.insert(plan.neuron_id, pattern.pattern_hash);
    }
    // Change rows: resolve the voxel-keyed record to rebuilt neuron ids with the shared
    // resolver and hash exactly as the live detector does (steps oldest first, upstream areas
    // by ascending live index, empty steps kept, pairs ordered by the new neuron id). A record
    // that does not resolve leaves the row as a legacy row with its stored hash.
    let mut demoted: Vec<(usize, String)> = Vec::new();
    for plan in &change_plans {
        let neuron = &snapshot.long_term_memory_neurons[plan.neuron_pos];
        let resolved = neuron
            .change_record
            .as_ref()
            .and_then(|record| {
                change_record_to_ids(record, &cortical_id_to_live_idx, &neurons_by_area_and_voxel)
            })
            .filter(|record| record.upstream_areas == plan.upstream_areas);
        match resolved {
            Some(record) => {
                let steps: Vec<Vec<(u32, i64)>> = record.steps.into_iter().flatten().collect();
                rebuilt_hashes.insert(neuron.neuron_id, plan.encoding.pattern_hash(&steps));
            }
            None => demoted.push((plan.neuron_pos, plan.memory_cortical_id.clone())),
        }
    }
    for (neuron_pos, memory_cortical_id) in demoted {
        snapshot.long_term_memory_neurons[neuron_pos].change_record = None;
        *legacy_change_rows.entry(memory_cortical_id).or_default() += 1;
    }
    drop(npu);

    for neuron in &mut snapshot.long_term_memory_neurons {
        if let Some(pattern_hash) = rebuilt_hashes.get(&neuron.neuron_id) {
            neuron.pattern_hash = Some(*pattern_hash);
        }
    }
    Ok(rows_without_change_record(legacy_change_rows, "Lite load"))
}

/// Per-area counts of change-encoded rows kept with their stored hash for lack of a usable
/// change record, with one warning per area.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn rows_without_change_record(
    rows: std::collections::BTreeMap<String, usize>,
    stage: &str,
) -> Vec<MemoryNeuronsWithoutChangeRecord> {
    rows.into_iter()
        .map(|(cortical_id, count)| {
            warn!(
                target: "feagi-services",
                "{} keeps {} change-encoded long-term memory neuron(s) in area {} with their stored hash: they have no usable change record (none was stored, or its upstream neurons no longer resolve), so they may not match again",
                stage,
                count,
                cortical_id
            );
            MemoryNeuronsWithoutChangeRecord { cortical_id, count }
        })
        .collect()
}

#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn restore_long_term_memory_from_snapshot(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<Vec<MemoryNeuronsWithoutChangeRecord>> {
    use feagi_npu_plasticity::MemoryNeuronDetail;

    let executor = {
        let manager = connectome.read();
        manager.get_plasticity_executor().cloned()
    };
    let Some(executor) = executor else {
        if snapshot.long_term_memory_neurons.is_empty() {
            return Ok(Vec::new());
        }
        return Err(ServiceError::Backend(
            "Connectome snapshot contains long-term memory neurons but no plasticity executor is attached".to_string(),
        ));
    };
    let live_indexes: HashMap<String, u32> = {
        let manager = connectome.read();
        snapshot
            .long_term_memory_neurons
            .iter()
            .filter_map(|n| n.change_record.as_ref())
            .flat_map(|record| record.upstream_cortical_ids.iter())
            .filter_map(|name| {
                let id = CorticalID::try_from_base_64(name).ok()?;
                Some((name.clone(), manager.get_cortical_idx(&id)?))
            })
            .collect()
    };
    // The voxel index of every upstream area a record names, one pass per area, built after
    // the rebuild or snapshot apply so ids are the live ones.
    let voxel_indexes: VoxelIndexes = {
        let areas: HashSet<u32> = live_indexes.values().copied().collect();
        let npu_arc = connectome.read().get_npu().cloned();
        let guard = npu_arc
            .as_ref()
            .filter(|_| !areas.is_empty())
            .and_then(|npu_arc| npu_arc.lock().ok());
        let indexes = match &guard {
            Some(npu) => voxel_indexes_for_areas(npu, &areas),
            None => VoxelIndexes::new(),
        };
        drop(guard);
        indexes
    };
    let mut unresolved: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let details: Vec<MemoryNeuronDetail> = snapshot
        .long_term_memory_neurons
        .iter()
        .filter(|n| n.is_longterm_memory && n.is_active)
        .map(|n| {
            let change_record = n.change_record.as_ref().and_then(|record| {
                let resolved = change_record_to_ids(record, &live_indexes, &voxel_indexes);
                if resolved.is_none() {
                    if let Some(memory_id) = connectome.read().get_cortical_id(n.cortical_area_idx)
                    {
                        *unresolved.entry(memory_id.as_base_64()).or_default() += 1;
                    }
                }
                resolved
            });
            MemoryNeuronDetail {
                neuron_id: n.neuron_id,
                cortical_area_idx: n.cortical_area_idx,
                pattern_hash: n.pattern_hash,
                is_longterm_memory: n.is_longterm_memory,
                is_active: n.is_active,
                lifespan_current: n.lifespan_current,
                lifespan_initial: n.lifespan_initial,
                lifespan_growth_rate: n.lifespan_growth_rate,
                creation_burst: n.creation_burst,
                last_activation_burst: n.last_activation_burst,
                activation_count: n.activation_count,
                spatial_signature: n.spatial_signature,
                class_channels: n.class_channels.clone(),
                class_channel_weights: n.class_channel_weights.clone(),
                change_record,
                episode_members: n.episode_members.clone(),
            }
        })
        .collect();
    let exec = executor
        .lock()
        .map_err(|_| ServiceError::Backend("Failed to lock plasticity executor".to_string()))?;
    exec.restore_long_term_memory_neurons(&details)
        .map_err(ServiceError::Backend)?;
    Ok(rows_without_change_record(unresolved, "Connectome load"))
}

/// Add per-area legacy counts from a later stage into the outcome's list.
#[cfg(all(feature = "connectome-io", feature = "plasticity"))]
fn merge_rows_without_change_record(
    outcome_rows: &mut Vec<MemoryNeuronsWithoutChangeRecord>,
    more: Vec<MemoryNeuronsWithoutChangeRecord>,
) {
    for extra in more {
        match outcome_rows
            .iter_mut()
            .find(|row| row.cortical_id == extra.cortical_id)
        {
            Some(row) => row.count += extra.count,
            None => outcome_rows.push(extra),
        }
    }
}

/// Rewrite snapshot cortical indexes to the live ConnectomeManager indexes.
///
/// Genome apply keeps live area indexes. The saved connectome may have assigned
/// the same cortical IDs different numeric indexes. Voxel queries use the live
/// index, so unmapped snapshot neurons appear as empty-synapse voxels.
/// Give each genome area the cortical index the artifact stored for it, so a full import
/// reproduces the exported indices instead of numbering the areas afresh. Areas the artifact
/// does not name keep an unset index and are numbered after the stored ones.
#[cfg(feature = "connectome-io")]
fn stamp_snapshot_cortical_indexes(
    genome: &mut feagi_evolutionary::RuntimeGenome,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    for (snapshot_idx, area_name) in &snapshot.cortical_area_names {
        let cortical_id = CorticalID::try_from_base_64(area_name).map_err(|e| {
            ServiceError::InvalidInput(format!(
                "Connectome snapshot cortical area name '{}' is invalid: {}",
                area_name, e
            ))
        })?;
        if let Some(area) = genome.cortical_areas.get_mut(&cortical_id) {
            area.cortical_idx = *snapshot_idx;
        }
    }
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn remap_snapshot_cortical_indexes(
    manager: &ConnectomeManager,
    snapshot: &mut feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    if snapshot.cortical_area_names.is_empty() {
        return Ok(());
    }

    let mut snapshot_idx_to_live: HashMap<u32, u32> = HashMap::new();
    let mut live_names: ahash::AHashMap<u32, String> = ahash::AHashMap::new();
    for (snapshot_idx, area_name) in &snapshot.cortical_area_names {
        let cortical_id = CorticalID::try_from_base_64(area_name).map_err(|e| {
            ServiceError::InvalidInput(format!(
                "Connectome snapshot cortical area name '{}' is invalid: {}",
                area_name, e
            ))
        })?;
        let live_idx = manager.get_cortical_idx(&cortical_id);
        snapshot_idx_to_live.insert(*snapshot_idx, live_idx.unwrap_or(*snapshot_idx));
        // Ghost areas (not registered live) must not claim a live index name.
        if let Some(live_idx) = live_idx {
            live_names.insert(live_idx, area_name.clone());
        }
    }

    for idx in &mut snapshot.neurons.cortical_areas {
        if let Some(live_idx) = snapshot_idx_to_live.get(idx) {
            *idx = *live_idx;
        }
    }
    for neuron in &mut snapshot.long_term_memory_neurons {
        if let Some(live_idx) = snapshot_idx_to_live.get(&neuron.cortical_area_idx) {
            neuron.cortical_area_idx = *live_idx;
            continue;
        }
        if let Some(cortical_id_b64) = neuron.cortical_id.as_deref() {
            if let Ok(cortical_id) = CorticalID::try_from_base_64(cortical_id_b64) {
                if let Some(live_idx) = manager.get_cortical_idx(&cortical_id) {
                    neuron.cortical_area_idx = live_idx;
                }
            }
        }
    }
    for (_neuron_id, frames) in &mut snapshot.long_term_memory_replay_frames {
        for frame in frames {
            if let Some(live_idx) = snapshot_idx_to_live.get(&frame.upstream_area_idx) {
                frame.upstream_area_idx = *live_idx;
            } else if let Some(cortical_id_b64) = frame.upstream_cortical_id.as_deref() {
                let cortical_id = CorticalID::try_from_base_64(cortical_id_b64).map_err(|e| {
                    ServiceError::InvalidInput(format!(
                        "Replay frame cortical id '{}' is invalid: {}",
                        cortical_id_b64, e
                    ))
                })?;
                frame.upstream_area_idx =
                    manager.get_cortical_idx(&cortical_id).ok_or_else(|| {
                        ServiceError::InvalidInput(format!(
                        "Replay frame cortical area '{}' is not registered after genome rebuild",
                        cortical_id_b64
                    ))
                    })?;
            }
        }
    }
    snapshot.cortical_area_names = live_names;
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn restore_episodic_runtime_from_snapshot(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    restore_memory_replay_frames_from_snapshot(connectome, snapshot)?;
    register_dynamic_neuron_mappings_for_ltm(connectome, snapshot)?;
    let mut manager = connectome.write();
    manager
        .rebind_npu_runtime_after_connectome_apply()
        .map_err(|error| {
            ServiceError::Backend(format!(
                "Failed to rebind NPU runtime after connectome import: {}",
                error
            ))
        })?;
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn restore_memory_replay_frames_from_snapshot(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    use feagi_npu_burst_engine::npu::MemoryReplayFrame;

    let npu_arc = {
        let manager = connectome.read();
        manager.get_npu().cloned()
    };
    let Some(npu_arc) = npu_arc else {
        if snapshot.long_term_memory_replay_frames.is_empty() {
            return Ok(());
        }
        return Err(ServiceError::Backend(
            "Connectome snapshot contains long-term memory replay frames but NPU is not connected"
                .to_string(),
        ));
    };
    let frames: Vec<(u32, Vec<MemoryReplayFrame>)> = snapshot
        .long_term_memory_replay_frames
        .iter()
        .map(|(neuron_id, neuron_frames)| {
            (
                *neuron_id,
                neuron_frames
                    .iter()
                    .map(|frame| MemoryReplayFrame {
                        offset: frame.offset,
                        upstream_area_idx: frame.upstream_area_idx,
                        coords: frame.coords.clone(),
                        membrane_potentials: frame.membrane_potentials.clone(),
                    })
                    .collect(),
            )
        })
        .collect();
    let mut npu = npu_arc.lock().map_err(|_| {
        ServiceError::Backend("Failed to lock NPU for replay-frame restore".to_string())
    })?;
    npu.restore_memory_replay_frames(&frames);
    Ok(())
}

#[cfg(feature = "connectome-io")]
fn register_dynamic_neuron_mappings_for_ltm(
    connectome: &RwLock<ConnectomeManager>,
    snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
) -> ServiceResult<()> {
    let npu_arc = {
        let manager = connectome.read();
        manager.get_npu().cloned()
    };
    let Some(npu_arc) = npu_arc else {
        return Ok(());
    };
    let mappings: Vec<(u32, CorticalID)> = {
        let manager = connectome.read();
        let mut mappings = Vec::new();
        for neuron in &snapshot.long_term_memory_neurons {
            if !neuron.is_longterm_memory || !neuron.is_active {
                continue;
            }
            let cortical_id = if let Some(cortical_id) =
                manager.get_cortical_id(neuron.cortical_area_idx).copied()
            {
                cortical_id
            } else if let Some(cortical_id_b64) = neuron.cortical_id.as_deref() {
                CorticalID::try_from_base_64(cortical_id_b64).map_err(|e| {
                    ServiceError::Backend(format!(
                        "Cannot map LTM neuron {}: cortical idx {} is not registered and cortical_id '{}' is invalid: {}",
                        neuron.neuron_id, neuron.cortical_area_idx, cortical_id_b64, e
                    ))
                })?
            } else {
                return Err(ServiceError::Backend(format!(
                    "Cannot map LTM neuron {}: cortical idx {} is not registered",
                    neuron.neuron_id, neuron.cortical_area_idx
                )));
            };
            mappings.push((neuron.neuron_id, cortical_id));
        }
        mappings
    };
    let mut npu = npu_arc.lock().map_err(|_| {
        ServiceError::Backend("Failed to lock NPU for LTM neuron mapping".to_string())
    })?;
    for (neuron_id, cortical_id) in mappings {
        npu.register_dynamic_neuron_mapping(neuron_id, cortical_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        collect_morphology_usage_pairs, parse_cortical_id_flexible, replace_morphology_id_in_value,
        update_cortical_mapping_dst_in_properties, ConnectomeServiceImpl,
    };
    use crate::types::ServiceResult;
    use feagi_brain_development::ConnectomeManager;
    use feagi_structures::genomic::cortical_area::CorticalID;
    use parking_lot::RwLock;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn new_memory_area_defaults_to_firing_threshold_one() {
        use super::merge_memory_area_properties;
        let merged = merge_memory_area_properties(HashMap::new(), None);
        assert_eq!(
            merged.get("firing_threshold"),
            Some(&serde_json::json!(1.0))
        );
        // Caller-provided value still wins.
        let mut extra = HashMap::new();
        extra.insert("firing_threshold".to_string(), serde_json::json!(0.4));
        let merged = merge_memory_area_properties(HashMap::new(), Some(&extra));
        assert_eq!(
            merged.get("firing_threshold"),
            Some(&serde_json::json!(0.4))
        );
    }

    /// Connectome import rebuilds via neuroembryogenesis, which requires an attached NPU.
    fn connectome_manager_for_import_tests() -> ConnectomeManager {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000_000, 10_000_000, 10)
            .expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "connectome-import-test-npu",
        ));
        ConnectomeManager::new_for_testing_with_npu(dyn_npu)
    }

    /// The area read exposes the stored constant leak under its parameter name, 0 when unset.
    #[tokio::test]
    async fn get_cortical_area_reports_the_constant_leak() {
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        let mut ids = Vec::new();
        for (bytes, constant_leak) in [(b"cclkget1", Some(0.75)), (b"cclkget2", None)] {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            let mut area = CorticalArea::new(
                id,
                0,
                "get-constant-leak".to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            if let Some(v) = constant_leak {
                area.properties
                    .insert("neuron_constant_leak".to_string(), serde_json::json!(v));
            }
            manager.write().add_cortical_area(area).unwrap();
            ids.push(id);
        }
        let service = ConnectomeServiceImpl::new(manager, Arc::new(RwLock::new(None)));
        let with = service
            .get_cortical_area(&ids[0].as_base_64())
            .await
            .unwrap();
        let without = service
            .get_cortical_area(&ids[1].as_base_64())
            .await
            .unwrap();
        assert_eq!(with.constant_leak, 0.75);
        assert_eq!(without.constant_leak, 0.0);
        let json = serde_json::to_value(&with).unwrap();
        assert_eq!(json["neuron_constant_leak"], serde_json::json!(0.75));
        assert!(
            json["properties"]
                .as_object()
                .is_none_or(|p| !p.contains_key("neuron_constant_leak")),
            "the typed field is not repeated in the properties map"
        );
    }

    #[tokio::test]
    async fn idx_to_id_map_matches_list_cortical_areas() {
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        for bytes in [b"cclkmap1", b"cclkmap2"] {
            let area = CorticalArea::new(
                CorticalID::try_from_bytes(bytes).unwrap(),
                0,
                "idx-map".to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            manager.write().add_cortical_area(area).unwrap();
        }
        let service = ConnectomeServiceImpl::new(manager, Arc::new(RwLock::new(None)));
        let fast = service.get_cortical_idx_to_id_map().await.unwrap();
        let listed: HashMap<u32, String> = service
            .list_cortical_areas()
            .await
            .unwrap()
            .into_iter()
            .map(|a| (a.cortical_idx, a.cortical_id))
            .collect();
        assert!(fast.len() >= 2);
        assert_eq!(fast, listed);
    }

    #[test]
    fn empty_mapping_deletes_destination_key_and_prunes_container() -> ServiceResult<()> {
        let mut props: HashMap<String, serde_json::Value> = HashMap::new();
        props.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                "dstA": [{"morphology_id": "m1"}],
                "dstB": []
            }),
        );

        update_cortical_mapping_dst_in_properties(&mut props, "dstA", &[])?;
        let dst = props
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .expect("cortical_mapping_dst should remain with dstB");
        assert!(!dst.contains_key("dstA"));
        assert!(dst.contains_key("dstB"));

        // Now remove last remaining destination, container should be removed entirely
        update_cortical_mapping_dst_in_properties(&mut props, "dstB", &[])?;
        assert!(!props.contains_key("cortical_mapping_dst"));
        Ok(())
    }

    #[test]
    fn non_empty_mapping_sets_destination_key() -> ServiceResult<()> {
        let mut props: HashMap<String, serde_json::Value> = HashMap::new();
        update_cortical_mapping_dst_in_properties(
            &mut props,
            "dstX",
            &[serde_json::json!({"morphology_id": "m1"})],
        )?;

        let dst = props
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .expect("cortical_mapping_dst should exist");
        let arr = dst
            .get("dstX")
            .and_then(|v| v.as_array())
            .expect("dstX should be an array");
        assert_eq!(arr.len(), 1);
        Ok(())
    }

    #[test]
    fn collect_morphology_usage_pairs_scans_object_and_array_rules() {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
        };

        let src_a = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let src_b = CorticalID::try_from_bytes(b"csrc0002").unwrap();
        let dst_a = CorticalID::try_from_bytes(b"csrc0003").unwrap();
        let dst_b = CorticalID::try_from_bytes(b"csrc0004").unwrap();

        let mut area_a = CorticalArea::new(
            src_a,
            0,
            "Source A".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        area_a.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_a.as_base_64(): [
                    {"morphology_id": "m_shared"},
                    {"morphology_id": "m_shared"}
                ],
                dst_b.as_base_64(): [
                    ["m_shared", 1, 1.0, false]
                ]
            }),
        );

        let mut area_b = CorticalArea::new(
            src_b,
            1,
            "Source B".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        area_b.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_a.as_base_64(): [{"morphology_id": "m_other"}]
            }),
        );

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(area_a.cortical_id, area_a);
        cortical_areas.insert(area_b.cortical_id, area_b);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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

        let pairs = collect_morphology_usage_pairs(&genome, "m_shared");
        assert_eq!(
            pairs,
            vec![
                (src_a.as_base_64(), dst_a.as_base_64()),
                (src_a.as_base_64(), dst_b.as_base_64()),
            ]
        );
    }

    #[test]
    fn parse_cortical_id_flexible_accepts_base64_and_legacy_formats() {
        use feagi_structures::genomic::cortical_area::CorticalID;

        let original = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let as_base64 = original.as_base_64();
        let from_base64 = parse_cortical_id_flexible(&as_base64).expect("base64 should parse");
        assert_eq!(from_base64, original);

        let legacy_id = "csrc0001";
        let from_legacy = parse_cortical_id_flexible(legacy_id).expect("legacy should parse");
        assert_eq!(from_legacy, original);
    }

    #[tokio::test]
    async fn morphology_create_update_delete_roundtrip() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use parking_lot::RwLock;
        use std::sync::Arc;

        // Isolated connectome manager instance for this test.
        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));

        // Minimal RuntimeGenome (source of truth) for persistence.
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let current_genome = Arc::new(RwLock::new(Some(genome)));

        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        // Create
        let morph_id = "m_test_vectors".to_string();
        let morph = feagi_evolutionary::Morphology {
            morphology_type: feagi_evolutionary::MorphologyType::Vectors,
            parameters: feagi_evolutionary::MorphologyParameters::Vectors {
                vectors: vec![[1, 2, 3]],
            },
            class: "custom".to_string(),
        };
        svc.create_morphology(morph_id.clone(), morph).await?;

        // Verify both source-of-truth and connectome registry were updated
        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(genome.morphologies.contains(&morph_id));
        }
        {
            let mgr = connectome.read();
            assert!(mgr.get_morphologies().contains(&morph_id));
        }

        // Update (overwrite vectors)
        let morph2 = feagi_evolutionary::Morphology {
            morphology_type: feagi_evolutionary::MorphologyType::Vectors,
            parameters: feagi_evolutionary::MorphologyParameters::Vectors {
                vectors: vec![[9, 9, 9]],
            },
            class: "custom".to_string(),
        };
        svc.update_morphology(morph_id.clone(), morph2).await?;
        {
            let mgr = connectome.read();
            let stored = mgr
                .get_morphologies()
                .get(&morph_id)
                .expect("morphology must exist");
            match &stored.parameters {
                feagi_evolutionary::MorphologyParameters::Vectors { vectors } => {
                    assert_eq!(vectors.as_slice(), &[[9, 9, 9]]);
                }
                other => panic!("unexpected parameters: {:?}", other),
            }
        }

        // Delete
        svc.delete_morphology(&morph_id).await?;
        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(!genome.morphologies.contains(&morph_id));
        }
        {
            let mgr = connectome.read();
            assert!(!mgr.get_morphologies().contains(&morph_id));
        }

        Ok(())
    }

    #[tokio::test]
    async fn morphology_rename_updates_registry_and_cortical_mapping_references(
    ) -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));

        let src_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();

        let mut src_area = CorticalArea::new(
            src_id,
            0,
            "Source".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        src_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_id.as_base_64(): [
                    {"morphology_id": "m_old", "morphology_scalar": 1},
                    ["m_old", 2, 1.0, false]
                ]
            }),
        );

        let dst_area = CorticalArea::new(
            dst_id,
            1,
            "Target".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();

        let morph = feagi_evolutionary::Morphology {
            morphology_type: feagi_evolutionary::MorphologyType::Vectors,
            parameters: feagi_evolutionary::MorphologyParameters::Vectors {
                vectors: vec![[1, 0, 0]],
            },
            class: "custom".to_string(),
        };

        let mut morphologies = feagi_evolutionary::MorphologyRegistry::new();
        morphologies.add_morphology("m_old".to_string(), morph.clone());

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src_area.clone()), (dst_id, dst_area.clone())]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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

        {
            let mut manager = connectome.write();
            manager.upsert_morphology("m_old".to_string(), morph);
            manager.add_cortical_area(src_area.clone()).unwrap();
            manager.add_cortical_area(dst_area.clone()).unwrap();
        }

        let current_genome = Arc::new(RwLock::new(Some(genome)));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        svc.rename_morphology("m_old", "m_new").await?;

        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(!genome.morphologies.contains("m_old"));
            assert!(genome.morphologies.contains("m_new"));

            let area = genome
                .cortical_areas
                .get(&src_id)
                .expect("src area must exist");
            let dstmap = area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .expect("cortical_mapping_dst must exist");
            let rules = dstmap
                .get(&dst_id.as_base_64())
                .and_then(|v| v.as_array())
                .expect("rules must exist");
            assert_eq!(rules.len(), 2);
            assert_eq!(
                rules[0].get("morphology_id").and_then(|v| v.as_str()),
                Some("m_new")
            );
            assert_eq!(
                rules[1]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_str()),
                Some("m_new")
            );
        }

        {
            let mgr = connectome.read();
            assert!(!mgr.get_morphologies().contains("m_old"));
            assert!(mgr.get_morphologies().contains("m_new"));
            let conn_src = mgr.get_cortical_area(&src_id).expect("connectome src");
            let conn_dstmap = conn_src
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .expect("connectome cortical_mapping_dst");
            let conn_rules = conn_dstmap
                .get(&dst_id.as_base_64())
                .and_then(|v| v.as_array())
                .expect("connectome rules");
            assert_eq!(
                conn_rules[0].get("morphology_id").and_then(|v| v.as_str()),
                Some("m_new")
            );
        }

        Ok(())
    }

    #[tokio::test]
    async fn morphology_rename_rejects_core_morphologies() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use crate::types::ServiceError;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
        }

        let mut morphologies = feagi_evolutionary::MorphologyRegistry::new();
        feagi_evolutionary::add_core_morphologies(&mut morphologies);

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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

        let current_genome = Arc::new(RwLock::new(Some(genome)));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        let err = svc
            .rename_morphology("projector", "projector_renamed")
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServiceError::InvalidInput(_)),
            "Expected InvalidInput, got {:?}",
            err
        );

        Ok(())
    }

    #[test]
    fn replace_morphology_id_in_value_handles_object_and_array_formats() {
        let mut value = serde_json::json!({
            "nested": {
                "morphology_id": "old_id",
                "other": "x"
            },
            "arr": ["old_id", 1, 2]
        });
        let mut count = 0;
        replace_morphology_id_in_value(&mut value, "old_id", "new_id", &mut count);
        assert_eq!(count, 2);
        assert_eq!(value["nested"]["morphology_id"], "new_id");
        assert_eq!(value["arr"][0], "new_id");
    }

    #[tokio::test]
    async fn mapping_rejects_legacy_reward_fields_and_rstdp_without_reward_modulator(
    ) -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));
        let mk = |bytes: &[u8; 8], name: &str| {
            CorticalArea::new(
                CorticalID::try_from_bytes(bytes).unwrap(),
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };
        let src = mk(b"crwdsrc1", "src");
        let dst = mk(b"crwddst1", "dst");
        let reward = mk(b"crwdrew1", "reward");
        let src_id = src.cortical_id;
        let dst_id = dst.cortical_id;
        let reward_id = reward.cortical_id;
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(src.clone())?;
            manager.add_cortical_area(dst.clone())?;
            manager.add_cortical_area(reward.clone())?;
        }
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: String::new(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src), (dst_id, dst), (reward_id, reward)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let svc =
            ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(Some(genome))));

        let base = serde_json::json!({
            "morphology_id": "projector",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 10,
            "plasticity_mode": "rstdp",
            "eligibility_decay_bursts": 20
        });

        let mut legacy = base.clone();
        legacy["reward_source_area"] = serde_json::json!(reward_id.as_base_64());
        let err = svc
            .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![legacy])
            .await
            .expect_err("reward_source_area must be rejected");
        match err {
            crate::types::ServiceError::InvalidInput(message) => {
                assert!(message.contains("reward_source_area"), "{message}");
                assert!(message.contains("synaptic.reward"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }

        let mut gated = base.clone();
        gated["gate_source_area"] = serde_json::json!(reward_id.as_base_64());
        let err = svc
            .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![gated])
            .await
            .expect_err("gate_source_area must be rejected");
        match err {
            crate::types::ServiceError::InvalidInput(message) => {
                assert!(message.contains("gate_source_area"), "{message}");
                assert!(message.contains("synaptic.gate"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }

        let err = svc
            .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![base])
            .await
            .expect_err("rstdp without a synaptic.reward modulator must be rejected");
        match err {
            crate::types::ServiceError::InvalidInput(message) => {
                assert!(message.contains("synaptic.reward"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn mapping_rejects_unknown_and_neuro_modulator_ids() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));
        let mk = |bytes: &[u8; 8], name: &str| {
            CorticalArea::new(
                CorticalID::try_from_bytes(bytes).unwrap(),
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };
        let src = mk(b"cmmdsrc1", "src");
        let dst = mk(b"cmmddst1", "dst");
        let (src_id, dst_id) = (src.cortical_id, dst.cortical_id);
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(src.clone())?;
            manager.add_cortical_area(dst.clone())?;
        }
        let instance = |kind, serial| feagi_evolutionary::ModulatorInstance {
            kind,
            magnitude_percent: 100.0,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: CorticalID::modulator_driver(serial),

            recency_window_bursts: None,
        };
        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert("joy".to_string(), instance(ModulatorKind::Reward, 0));
        modulators.insert(
            "damp".to_string(),
            instance(ModulatorKind::FiringProbability, 1),
        );
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: String::new(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src), (dst_id, dst)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators,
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
        let svc = ConnectomeServiceImpl::new(connectome, Arc::new(RwLock::new(Some(genome))));

        for (ids, needle) in [
            (serde_json::json!(["ghost"]), "ghost"),
            (serde_json::json!(["joy", "ghost"]), "ghost"),
            (serde_json::json!(["damp"]), "damp"),
            (serde_json::json!(["joy", "damp"]), "damp"),
        ] {
            let rule = serde_json::json!({
                "morphology_id": "projector",
                "morphology_scalar": [1, 1, 1],
                "postSynapticCurrent_multiplier": 1.0,
                "plasticity_flag": false,
                "modulators": ids.clone(),
            });
            let err = svc
                .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule])
                .await
                .expect_err("invalid mapping modulator list must be rejected");
            match err {
                crate::types::ServiceError::InvalidInput(message) => {
                    assert!(message.contains(needle), "{ids}: {message}");
                    assert!(message.contains("mapping"), "{ids}: {message}");
                }
                other => panic!("expected InvalidInput for {ids}, got {other:?}"),
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn associative_memory_missing_window_is_filled_from_existing_mapping() -> ServiceResult<()>
    {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));

        let src_id = CorticalID::try_from_bytes(b"csrc0003").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"csrc0004").unwrap();

        let mut src_area = CorticalArea::new(
            src_id,
            0,
            "Source".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        let dst_area = CorticalArea::new(
            dst_id,
            0,
            "Target".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();

        src_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_id.as_base_64(): [{
                    "morphology_id": "associative_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": true,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "plasticity_window": 5
                }]
            }),
        );

        {
            let mut manager = connectome.write();
            manager.add_cortical_area(src_area.clone())?;
            manager.add_cortical_area(dst_area.clone())?;
        }

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src_area), (dst_id, dst_area)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let current_genome = Arc::new(RwLock::new(Some(genome)));

        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        let mapping_data = vec![serde_json::json!({
            "morphology_id": "associative_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1
        })];

        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), mapping_data)
            .await?;

        let genome_guard = current_genome.read();
        let genome = genome_guard.as_ref().expect("genome must exist");
        let updated = genome
            .cortical_areas
            .get(&src_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&dst_id.as_base_64()))
            .and_then(|v| v.as_array())
            .and_then(|rules| rules.first())
            .and_then(|v| v.as_object())
            .and_then(|obj| obj.get("plasticity_window"))
            .and_then(|v| v.as_i64());
        assert_eq!(updated, Some(5));

        Ok(())
    }

    #[tokio::test]
    async fn delete_cortical_area_persists_to_runtime_genome() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions,
        };
        use feagi_structures::genomic::descriptors::GenomeCoordinate3D;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        // Isolated connectome manager instance for this test.
        let connectome = Arc::new(RwLock::new(
            feagi_brain_development::ConnectomeManager::new_for_testing(),
        ));

        // Use a known-valid cortical ID/type pair to avoid ID encoding intricacies in this unit test.
        let cortical_id = CoreCorticalType::Power.to_cortical_id();

        let dims = CorticalAreaDimensions::new(1, 1, 1).expect("dimensions must be valid");
        let pos = GenomeCoordinate3D::new(0, 0, 0);
        let cortical_type = cortical_id
            .as_cortical_type()
            .expect("cortical type must be derivable from id");

        let area = CorticalArea::new(
            cortical_id,
            0, // Let ConnectomeManager assign a proper idx
            "test_area".to_string(),
            dims,
            pos,
            cortical_type,
        )
        .expect("area must be valid");

        // Create a region that contains the test area.
        let region_id = RegionID::new();
        let region_key = region_id.to_string();
        let region = BrainRegion::new(region_id, "root".to_string(), RegionType::Undefined)
            .expect("region must be valid")
            .with_areas([cortical_id]);

        // Seed RuntimeGenome with the area + region membership (this is what genome save/export uses).
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_key.clone()),
            },
            cortical_areas: HashMap::from([(cortical_id, area.clone())]),
            brain_regions: HashMap::from([(region_key.clone(), region.clone())]),
            classifiers: HashMap::new(),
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
        let current_genome = Arc::new(RwLock::new(Some(genome)));

        // Seed ConnectomeManager with the same region + area (this is what BV and runtime uses).
        {
            let mut mgr = connectome.write();
            mgr.add_brain_region(region, None)
                .expect("brain region should be addable");
            mgr.add_cortical_area(area)
                .expect("cortical area should be addable");
        }
        {
            let mgr = connectome.read();
            mgr.refresh_all_connectome_hashes();
        }

        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        // Hash the isolated manager directly. StateManager is a process-wide singleton, so
        // parallel feagi-services tests overwrite published hashes and make before/after
        // reads of get_brain_geometry_hash() race.
        let (areas_hash_before, geometry_hash_before) = {
            let mgr = connectome.read();
            (
                mgr.compute_cortical_areas_hash(),
                mgr.compute_brain_geometry_hash(),
            )
        };

        // Act: delete by base64 string.
        let cortical_id_base64 = cortical_id.as_base_64();
        svc.delete_cortical_area(&cortical_id_base64).await?;

        let (areas_hash_after, geometry_hash_after) = {
            let mgr = connectome.read();
            (
                mgr.compute_cortical_areas_hash(),
                mgr.compute_brain_geometry_hash(),
            )
        };
        assert_ne!(
            areas_hash_before, areas_hash_after,
            "delete must change cortical_areas_hash for Brain Visualizer"
        );
        assert_ne!(
            geometry_hash_before, geometry_hash_after,
            "delete must change brain_geometry_hash for Brain Visualizer"
        );

        // Assert: RuntimeGenome no longer contains the area nor region membership.
        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(!genome.cortical_areas.contains_key(&cortical_id));
            let region = genome
                .brain_regions
                .get(&region_key)
                .expect("region must exist in genome");
            assert!(!region.contains_area(&cortical_id));
        }

        Ok(())
    }

    /// Deleting a region should remove descendants, areas, and RuntimeGenome entries.
    #[tokio::test]
    async fn delete_brain_region_deletes_descendants_and_persists() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions,
        };
        use feagi_structures::genomic::descriptors::GenomeCoordinate3D;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));

        let root_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_id = RegionID::new();
        let child_key = child_id.to_string();
        let grandchild_id = RegionID::new();
        let grandchild_key = grandchild_id.to_string();

        let power_id = CoreCorticalType::Power.to_cortical_id();
        let death_id = CoreCorticalType::Death.to_cortical_id();

        let power_area = CorticalArea::new(
            power_id,
            0,
            "power_area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1)?,
            GenomeCoordinate3D::new(0, 0, 0),
            power_id.as_cortical_type()?,
        )?;
        let death_area = CorticalArea::new(
            death_id,
            0,
            "death_area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1)?,
            GenomeCoordinate3D::new(0, 0, 0),
            death_id.as_cortical_type()?,
        )?;

        let root = BrainRegion::new(root_id, "root".to_string(), RegionType::Undefined)?;
        let child = BrainRegion::new(child_id, "child".to_string(), RegionType::Undefined)?
            .with_areas([power_id]);
        let grandchild =
            BrainRegion::new(grandchild_id, "grand".to_string(), RegionType::Undefined)?
                .with_areas([death_id]);

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(root_key.clone()),
            },
            cortical_areas: HashMap::from([
                (power_id, power_area.clone()),
                (death_id, death_area.clone()),
            ]),
            brain_regions: HashMap::from([
                (root_key.clone(), root.clone()),
                (child_key.clone(), child.clone()),
                (grandchild_key.clone(), grandchild.clone()),
            ]),
            classifiers: HashMap::new(),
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
        let current_genome = Arc::new(RwLock::new(Some(genome)));

        {
            let mut manager = connectome.write();
            manager.add_brain_region(root, None)?;
            manager.add_brain_region(child, Some(root_key.clone()))?;
            manager.add_brain_region(grandchild, Some(child_key.clone()))?;
            manager.add_cortical_area(power_area)?;
            manager.add_cortical_area(death_area)?;
        }

        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        svc.delete_brain_region(&child_key).await?;

        {
            let manager = connectome.read();
            assert!(manager.get_brain_region(&child_key).is_none());
            assert!(manager.get_brain_region(&grandchild_key).is_none());
            assert!(manager.get_brain_region(&root_key).is_some());
            assert!(!manager.has_cortical_area(&power_id));
            assert!(!manager.has_cortical_area(&death_id));
        }

        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(!genome.brain_regions.contains_key(&child_key));
            assert!(!genome.brain_regions.contains_key(&grandchild_key));
            assert!(genome.brain_regions.contains_key(&root_key));
            assert!(!genome.cortical_areas.contains_key(&power_id));
            assert!(!genome.cortical_areas.contains_key(&death_id));
        }

        Ok(())
    }

    /// Raise-delete removes only the region record; areas and child regions move to the parent.
    #[tokio::test]
    async fn delete_brain_region_raise_members_moves_members_to_parent() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions,
        };
        use feagi_structures::genomic::descriptors::GenomeCoordinate3D;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));

        let root_id = RegionID::new();
        let root_key = root_id.to_string();
        let mid_id = RegionID::new();
        let mid_key = mid_id.to_string();
        let inner_id = RegionID::new();
        let inner_key = inner_id.to_string();

        let power_id = CoreCorticalType::Power.to_cortical_id();
        let death_id = CoreCorticalType::Death.to_cortical_id();
        let make_area = |id, name: &str| -> ServiceResult<CorticalArea> {
            Ok(CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1)?,
                GenomeCoordinate3D::new(0, 0, 0),
                id.as_cortical_type()?,
            )?)
        };
        let power_area = make_area(power_id, "area_a")?;
        let death_area = make_area(death_id, "area_b")?;

        let root = BrainRegion::new(root_id, "root".to_string(), RegionType::Undefined)?;
        let mid = BrainRegion::new(mid_id, "mid".to_string(), RegionType::Undefined)?
            .with_areas([power_id]);
        let inner = BrainRegion::new(inner_id, "inner".to_string(), RegionType::Undefined)?
            .with_areas([death_id]);

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(root_key.clone()),
            },
            cortical_areas: HashMap::from([
                (power_id, power_area.clone()),
                (death_id, death_area.clone()),
            ]),
            brain_regions: HashMap::from([
                (root_key.clone(), root.clone()),
                (mid_key.clone(), mid.clone()),
                (inner_key.clone(), inner.clone()),
            ]),
            classifiers: HashMap::new(),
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
        let current_genome = Arc::new(RwLock::new(Some(genome)));

        {
            let mut manager = connectome.write();
            manager.add_brain_region(root, None)?;
            manager.add_brain_region(mid, Some(root_key.clone()))?;
            manager.add_brain_region(inner, Some(mid_key.clone()))?;
            manager.add_cortical_area(power_area)?;
            manager.add_cortical_area(death_area)?;
        }

        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        // Root cannot be deleted.
        assert!(svc
            .delete_brain_region_raise_members(&root_key)
            .await
            .is_err());
        assert!(connectome.read().get_brain_region(&root_key).is_some());

        svc.delete_brain_region_raise_members(&mid_key).await?;

        {
            let manager = connectome.read();
            assert!(manager.get_brain_region(&mid_key).is_none());
            assert!(manager.has_cortical_area(&power_id));
            assert!(manager.has_cortical_area(&death_id));
            let root_region = manager.get_brain_region(&root_key).expect("root");
            assert!(root_region.cortical_areas.contains(&power_id));
            let hierarchy = manager.get_brain_region_hierarchy();
            assert_eq!(hierarchy.get_parent(&inner_key), Some(&root_key));
            assert!(hierarchy.get_children(&root_key).contains(&&inner_key));
            // The child region keeps its own area.
            assert!(manager
                .get_brain_region(&inner_key)
                .expect("inner")
                .cortical_areas
                .contains(&death_id));
        }

        {
            let genome_guard = current_genome.read();
            let genome = genome_guard.as_ref().expect("genome must exist");
            assert!(!genome.brain_regions.contains_key(&mid_key));
            assert!(genome.cortical_areas.contains_key(&power_id));
            assert!(genome.cortical_areas.contains_key(&death_id));
            assert!(genome.brain_regions[&root_key]
                .cortical_areas
                .contains(&power_id));
            assert_eq!(
                genome.brain_regions[&inner_key]
                    .properties
                    .get("parent_region_id"),
                Some(&serde_json::json!(root_key))
            );
        }

        Ok(())
    }

    /// Regression: deleting a cortical area must cascade-prune outgoing synapses owned by every
    /// source area that mapped into it. Prior to the cascade fix, `delete_cortical_area` cleared
    /// `cortical_mapping_dst` rules but never invoked `regenerate_synapses_for_mapping`, leaving
    /// orphaned synapses (with potentially saturated R-STDP weights) in the source area.
    ///
    /// This guards both directions:
    ///   1) src -> deleted_area synapses must be pruned (the explicit user-reported bug).
    ///   2) deleted_area -> downstream synapses must also be pruned (full cascade hygiene).
    #[tokio::test]
    async fn delete_cortical_area_cascade_prunes_orphan_synapses() -> ServiceResult<()> {
        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            IOCorticalAreaConfigurationFlag,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));

        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        // src --(mapping)--> doomed --(mapping)--> sink. After deleting `doomed`, neither src's
        // outgoing synapses nor doomed's outgoing synapses may remain in the NPU.
        let src_id = CorticalID::try_from_bytes(b"cstcsrc1").expect("src id");
        let doomed_id = CorticalID::try_from_bytes(b"cstcdoom").expect("doomed id");
        let sink_id = CorticalID::try_from_bytes(b"cstsink1").expect("sink id");

        for (id, label) in [(src_id, "src"), (doomed_id, "doomed"), (sink_id, "sink")] {
            let area = CorticalArea::new(
                id,
                0,
                label.to_string(),
                CorticalAreaDimensions::new(2, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
            )
            .unwrap();
            mgr.add_cortical_area(area).unwrap();
        }

        // Two neurons per area for non-trivial fan-out.
        let s0 = mgr
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let s1 = mgr
            .add_neuron(&src_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let d0 = mgr
            .add_neuron(
                &doomed_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        let d1 = mgr
            .add_neuron(
                &doomed_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        let k0 = mgr
            .add_neuron(
                &sink_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();

        // Pre-existing synapses src->doomed (the orphan-source path) and doomed->sink (the other
        // direction we also clean up). Use heavy fake weights to mimic R-STDP saturation.
        mgr.create_synapse(s0, d0, 882_000.0, 200.0, 0).unwrap();
        mgr.create_synapse(s1, d1, 882_000.0, 200.0, 0).unwrap();
        mgr.create_synapse(d0, k0, 1.0, 1.0, 0).unwrap();

        // Register the mapping rule entries so `delete_cortical_area` can discover the pairs to
        // prune via `cortical_mapping_dst` lookups.
        mgr.update_cortical_mapping(
            &src_id,
            &doomed_id,
            vec![serde_json::json!({"morphology_id": "all_to_all"})],
        )
        .unwrap();
        mgr.update_cortical_mapping(
            &doomed_id,
            &sink_id,
            vec![serde_json::json!({"morphology_id": "all_to_all"})],
        )
        .unwrap();

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(
                npu.get_synapse_count(),
                3,
                "fixture should expose 3 synapses"
            );
            assert_eq!(npu.get_outgoing_synapses(s0 as u32).len(), 1);
            assert_eq!(npu.get_outgoing_synapses(s1 as u32).len(), 1);
            assert_eq!(npu.get_outgoing_synapses(d0 as u32).len(), 1);
        }

        let connectome = Arc::new(RwLock::new(mgr));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        // StateManager is process-global; reset and refresh from this connectome so parallel
        // lib tests do not leave a stale cortical_mappings_hash here.
        feagi_state_manager::StateManager::instance()
            .write()
            .set_cortical_mappings_hash(0);
        let mappings_hash_before = {
            let manager = connectome.write();
            manager.refresh_cortical_mappings_hash();
            feagi_state_manager::StateManager::instance()
                .read()
                .get_cortical_mappings_hash()
        };
        assert_ne!(
            mappings_hash_before, 0,
            "fixture mappings must publish a non-zero cortical_mappings_hash"
        );

        svc.delete_cortical_area(&doomed_id.as_base_64()).await?;

        let mappings_hash_after = feagi_state_manager::StateManager::instance()
            .read()
            .get_cortical_mappings_hash();
        assert_ne!(
            mappings_hash_before, mappings_hash_after,
            "delete must republish cortical_mappings_hash after stripping mapping dst"
        );

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(
                npu.get_synapse_count(),
                0,
                "delete_cortical_area must cascade-prune all synapses involving the deleted area"
            );
            assert!(
                npu.get_outgoing_synapses(s0 as u32).is_empty(),
                "src->doomed orphan synapses must be cleared from src"
            );
            assert!(
                npu.get_outgoing_synapses(s1 as u32).is_empty(),
                "src->doomed orphan synapses must be cleared from src"
            );
            assert!(
                npu.get_outgoing_synapses(d0 as u32).is_empty(),
                "doomed->sink synapses must also be pruned"
            );
        }

        // Connectome should no longer expose the deleted area, and src's mapping_dst entry for the
        // doomed area must be removed (to keep RuntimeGenome consistent on subsequent saves).
        {
            let mgr = connectome.read();
            assert!(!mgr.has_cortical_area(&doomed_id));
            let src = mgr.get_cortical_area(&src_id).expect("src must remain");
            let mapping_dst = src.properties.get("cortical_mapping_dst");
            if let Some(mapping_dst) = mapping_dst {
                assert!(
                    !mapping_dst
                        .as_object()
                        .map(|m| m.contains_key(&doomed_id.as_base_64()))
                        .unwrap_or(false),
                    "src must not retain a mapping rule pointing at the deleted area"
                );
            }
        }

        Ok(())
    }

    /// Regression: `update_cortical_mapping` with an empty rule list (the canonical path used by
    /// the `DELETE /v1/cortical_mapping/mapping` endpoint) must prune all existing synapses for
    /// that src->dst pair, even when the previous mapping has no entry yet (guards a TOCTOU edge
    /// where `existing_mapping` is `None` and the early-return-on-equal-rules optimization would
    /// otherwise short-circuit).
    #[tokio::test]
    async fn delete_mapping_via_empty_update_clears_synapses() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            IOCorticalAreaConfigurationFlag,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        let src_id = CorticalID::try_from_bytes(b"cstdms01").expect("src id");
        let dst_id = CorticalID::try_from_bytes(b"cstdmd01").expect("dst id");

        for (id, label) in [(src_id, "src"), (dst_id, "dst")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(2, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
                )
                .unwrap(),
            )
            .unwrap();
        }
        let s0 = mgr
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t0 = mgr
            .add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        mgr.create_synapse(s0, t0, 882_000.0, 200.0, 0).unwrap();
        mgr.update_cortical_mapping(
            &src_id,
            &dst_id,
            vec![serde_json::json!({"morphology_id": "all_to_all"})],
        )
        .unwrap();
        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 1);
        }

        let connectome = Arc::new(RwLock::new(mgr));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());

        // Drive the service path used by `DELETE /v1/cortical_mapping/mapping`.
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![])
            .await?;

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(
                npu.get_synapse_count(),
                0,
                "DELETE mapping must drop all synapses for the src->dst pair"
            );
            assert!(npu.get_outgoing_synapses(s0 as u32).is_empty());
        }

        Ok(())
    }

    /// `cortical_area_properties` reads these two getters. They used to come from a
    /// StateManager counter that only `ConnectomeManager::create_synapse` bumped, so
    /// synapses written straight into the NPU (snapshot import, synaptogenesis,
    /// plasticity) reported 0. The counts must come from the connectome itself.
    #[test]
    fn area_synapse_counts_reflect_synapses_added_directly_in_npu() {
        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.blocking_lock();
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::{NeuronId, SynapseType, SynapticPsp, SynapticWeight};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            IOCorticalAreaConfigurationFlag,
        };

        let npu =
            RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "SynCountTestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        let src_id = CorticalID::try_from_bytes(b"cstdcs01").expect("src id");
        let dst_id = CorticalID::try_from_bytes(b"cstdcd01").expect("dst id");
        let other_id = CorticalID::try_from_bytes(b"cstdco01").expect("other id");

        for (id, label) in [(src_id, "src"), (dst_id, "dst"), (other_id, "other")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(2, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
                )
                .unwrap(),
            )
            .unwrap();
        }
        let s0 = mgr
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let s1 = mgr
            .add_neuron(&src_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t0 = mgr
            .add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t1 = mgr
            .add_neuron(&dst_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let o0 = mgr
            .add_neuron(
                &other_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();

        assert_eq!(mgr.get_outgoing_synapse_count_in_area(&src_id), 0);
        assert_eq!(mgr.get_incoming_synapse_count_in_area(&dst_id), 0);

        // Bypass ConnectomeManager::create_synapse (and therefore the stats counters):
        // src -> dst x3, dst -> other x1, src -> src x1 (internal).
        {
            let mut npu = dyn_npu.lock().unwrap();
            for (a, b) in [(s0, t0), (s0, t1), (s1, t0), (t1, o0), (s0, s1)] {
                npu.add_synapse(
                    NeuronId(a as u32),
                    NeuronId(b as u32),
                    SynapticWeight(1.0),
                    SynapticPsp(1.0),
                    SynapseType::Excitatory,
                    0,
                    1,
                )
                .expect("add synapse");
            }
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 5);
        }

        assert_eq!(mgr.get_outgoing_synapse_count_in_area(&src_id), 4);
        assert_eq!(mgr.get_incoming_synapse_count_in_area(&src_id), 1);
        assert_eq!(mgr.get_incoming_synapse_count_in_area(&dst_id), 3);
        assert_eq!(mgr.get_outgoing_synapse_count_in_area(&dst_id), 1);
        assert_eq!(mgr.get_incoming_synapse_count_in_area(&other_id), 1);
        assert_eq!(mgr.get_outgoing_synapse_count_in_area(&other_id), 0);

        // Removing a synapse directly in the NPU is reflected too.
        {
            let mut npu = dyn_npu.lock().unwrap();
            assert!(npu.remove_synapse(NeuronId(s0 as u32), NeuronId(t0 as u32)));
        }
        assert_eq!(mgr.get_outgoing_synapse_count_in_area(&src_id), 3);
        assert_eq!(mgr.get_incoming_synapse_count_in_area(&dst_id), 2);

        // The StateManager stats cache is refreshed with the counted values.
        let stats = feagi_state_manager::StateManager::instance()
            .read()
            .get_cortical_area_stats(&dst_id.as_base_64())
            .expect("stats cache entry");
        assert_eq!(stats.incoming_synapse_count, 2);
        assert_eq!(stats.outgoing_synapse_count, 1);
    }
    /// A mapping whose postsynaptic current multiplier is 0 stays a mapping: the rule is kept in
    /// the connectome and survives a save and load of the genome JSON.
    #[tokio::test]
    async fn zero_multiplier_mapping_is_kept_and_saved() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        mgr.setup_core_morphologies_for_testing();

        let src_id = CorticalID::try_from_bytes(b"czmsrc01").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"czmdst01").unwrap();
        for (id, label) in [(src_id, "src"), (dst_id, "dst")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
        }
        mgr.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        mgr.add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        let connectome = Arc::new(RwLock::new(mgr));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let rule = |multiplier: f64| {
            serde_json::json!({
                "morphology_id": "projector",
                "morphology_scalar": [1, 1, 1],
                "postSynapticCurrent_multiplier": multiplier,
                "plasticity_flag": false,
                "plasticity_constant": 0,
                "ltp_multiplier": 1,
                "ltd_multiplier": 1,
                "plasticity_window": 10,
                "synaptic_delay_bursts": 1,
            })
        };
        let saved_rules = || -> Vec<serde_json::Value> {
            let manager = connectome.read();
            let area = manager.get_cortical_area(&src_id).expect("source area");
            area.properties
                .get("cortical_mapping_dst")
                .and_then(|dst| dst.get(dst_id.as_base_64()))
                .and_then(|rules| rules.as_array().cloned())
                .unwrap_or_default()
        };

        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule(1.0)])
            .await?;
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule(0.0)])
            .await?;
        assert_eq!(
            saved_rules().len(),
            1,
            "zero multiplier must not drop the rule"
        );
        assert_eq!(
            saved_rules()[0]["postSynapticCurrent_multiplier"].as_f64(),
            Some(0.0)
        );

        // Round-trip through the saved genome JSON, as a restart does.
        let mut shell = super::empty_runtime_genome("zero-multiplier");
        crate::impls::genome_service_impl::sync_runtime_genome_from_connectome(
            &mut shell,
            &connectome.read(),
        );
        let json = feagi_evolutionary::save_genome_to_json(&shell).expect("genome saves");
        let genome = feagi_evolutionary::load_genome_from_json(&json).expect("saved genome loads");
        let reloaded = genome
            .cortical_areas
            .get(&src_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|dst| dst.get(dst_id.as_base_64()))
            .and_then(|rules| rules.as_array().cloned())
            .unwrap_or_default();
        assert_eq!(
            reloaded.len(),
            1,
            "zero-multiplier rule survives save and load"
        );

        let two_rules = |multiplier: f64| {
            let mut second = rule(multiplier);
            second["morphology_id"] = serde_json::json!("block_to_block");
            vec![rule(multiplier), second]
        };
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), two_rules(1.0))
            .await?;
        assert_eq!(saved_rules().len(), 2);
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), two_rules(0.0))
            .await?;
        assert_eq!(saved_rules().len(), 2, "two zero-multiplier rules are kept");
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), two_rules(1.0))
            .await?;
        assert_eq!(saved_rules().len(), 2);
        Ok(())
    }

    /// The update reports the synapses the mapping has, also when it rebuilds nothing, and a
    /// rule with plasticity options the synapse build would refuse is rejected before anything
    /// is stored.
    #[tokio::test]
    async fn mapping_updates_report_existing_synapses_and_reject_bad_plasticity_atomically(
    ) -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        mgr.setup_core_morphologies_for_testing();
        let src_id = CorticalID::try_from_bytes(b"cmcsrc01").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"cmcdst01").unwrap();
        for (id, label) in [(src_id, "src"), (dst_id, "dst")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
        }
        mgr.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        mgr.add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let connectome = Arc::new(RwLock::new(mgr));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let rule = |extra: serde_json::Value| {
            let mut rule = serde_json::json!({
                "morphology_id": "projector",
                "morphology_scalar": [1, 1, 1],
                "postSynapticCurrent_multiplier": 1.0,
                "plasticity_flag": false,
                "plasticity_constant": 0,
                "ltp_multiplier": 1,
                "ltd_multiplier": 1,
                "plasticity_window": 10,
                "synaptic_delay_bursts": 1,
            });
            rule.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            rule
        };
        let (src, dst) = (src_id.as_base_64(), dst_id.as_base_64());
        let stored = || -> Vec<serde_json::Value> {
            let manager = connectome.read();
            manager
                .get_cortical_area(&src_id)
                .and_then(|a| a.properties.get("cortical_mapping_dst"))
                .and_then(|d| d.get(&dst))
                .and_then(|r| r.as_array().cloned())
                .unwrap_or_default()
        };

        let built = svc
            .update_cortical_mapping(src.clone(), dst.clone(), vec![rule(serde_json::json!({}))])
            .await?;
        assert_eq!(built, 1, "one neuron to one neuron");
        // The same rules again rebuild nothing, and still report the synapse that exists.
        let again = svc
            .update_cortical_mapping(src.clone(), dst.clone(), vec![rule(serde_json::json!({}))])
            .await?;
        assert_eq!(again, 1);
        assert_eq!(
            connectome.read().count_mapping_synapses(&src_id, &dst_id),
            1
        );

        // eligibility_decay_bursts without rstdp is a bad request (not a 500) and stores nothing.
        let before = stored();
        let bad = rule(serde_json::json!({
            "plasticity_flag": true,
            "plasticity_mode": "stdp",
            "eligibility_decay_bursts": 5,
        }));
        let error = svc
            .update_cortical_mapping(src.clone(), dst.clone(), vec![bad])
            .await
            .unwrap_err();
        assert!(
            matches!(&error, crate::types::ServiceError::InvalidInput(m) if m.contains("eligibility_decay_bursts")),
            "{error:?}"
        );
        assert_eq!(stored(), before, "a rejected update changes nothing");
        Ok(())
    }

    /// A rule written with the short key `psc_multiplier` and no `plasticity_flag` (what the MCP
    /// `update_cortical_mapping` documents) is stored under the canonical keys, so the genome
    /// export no longer drops it on the next save, load or restart. A rule that cannot be
    /// repaired is rejected instead of stored.
    #[tokio::test]
    async fn short_psc_key_mapping_is_stored_canonically_and_survives_save_and_load(
    ) -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        mgr.setup_core_morphologies_for_testing();

        let src_id = CorticalID::try_from_bytes(b"czasrc01").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"czadst01").unwrap();
        for (id, label) in [(src_id, "src"), (dst_id, "dst")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
        }
        mgr.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        mgr.add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        let connectome = Arc::new(RwLock::new(mgr));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        svc.update_cortical_mapping(
            src_id.as_base_64(),
            dst_id.as_base_64(),
            vec![serde_json::json!({
                "morphology_id": "projector",
                "morphology_scalar": 1,
                "psc_multiplier": 0.5,
            })],
        )
        .await?;

        let stored = {
            let manager = connectome.read();
            manager
                .get_cortical_area(&src_id)
                .and_then(|area| area.properties.get("cortical_mapping_dst").cloned())
                .and_then(|dst| dst.get(dst_id.as_base_64()).cloned())
                .and_then(|rules| rules.as_array().cloned())
                .unwrap_or_default()
        };
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0]["postSynapticCurrent_multiplier"].as_f64(),
            Some(0.5)
        );
        assert!(stored[0].get("psc_multiplier").is_none());
        assert_eq!(stored[0]["plasticity_flag"], false);

        let mut shell = super::empty_runtime_genome("short-psc-key");
        crate::impls::genome_service_impl::sync_runtime_genome_from_connectome(
            &mut shell,
            &connectome.read(),
        );
        let json = feagi_evolutionary::save_genome_to_json(&shell).expect("genome saves");
        let genome = feagi_evolutionary::load_genome_from_json(&json).expect("saved genome loads");
        let reloaded = genome
            .cortical_areas
            .get(&src_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|dst| dst.get(dst_id.as_base_64()))
            .and_then(|rules| rules.as_array().cloned())
            .unwrap_or_default();
        assert_eq!(reloaded.len(), 1, "short-key rule survives save and load");

        let rejected = svc
            .update_cortical_mapping(
                src_id.as_base_64(),
                dst_id.as_base_64(),
                vec![serde_json::json!({"morphology_scalar": 1})],
            )
            .await;
        assert!(
            rejected.is_err(),
            "a rule without morphology_id is rejected"
        );
        Ok(())
    }

    /// Freezing a mapping sets the NPU's brain-instance switch (no genome field), a later PUT of
    /// the same rule keeps it and does not regenerate (so learned weights survive), and `reset_mapping_weights` puts the weight back to the rule's value.
    #[tokio::test]
    async fn freeze_and_reset_weights_keep_rule_and_synapses() -> ServiceResult<()> {
        use super::ConnectomeServiceImpl;
        use crate::traits::ConnectomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        mgr.setup_core_morphologies_for_testing();

        let src_id = CorticalID::try_from_bytes(b"cfrzsrc1").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"cfrzdst1").unwrap();
        for (id, label) in [(src_id, "src"), (dst_id, "dst")] {
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    label.to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
        }
        let s0 = mgr
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        mgr.add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let src_idx = mgr.get_cortical_idx(&src_id).unwrap();
        let dst_idx = mgr.get_cortical_idx(&dst_id).unwrap();

        let connectome = Arc::new(RwLock::new(mgr));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let rule = serde_json::json!({
            "morphology_id": "projector",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": 2.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 1,
        });
        let created = svc
            .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule.clone()])
            .await?;
        assert_eq!(created, 1);

        svc.set_mapping_plasticity_frozen(&src_id.as_base_64(), &dst_id.as_base_64(), true)
            .await?;
        {
            let mgr = connectome.read();
            assert_eq!(mgr.mapping_plasticity_frozen(&src_id, &dst_id), Some(true));
            let npu = dyn_npu.lock().unwrap();
            assert_eq!(npu.is_stdp_mapping_frozen(src_idx, dst_idx), Some(true));
        }

        // The freeze is brain-instance state: the genome rule carries no flag.
        {
            let mgr = connectome.read();
            let rules = mgr.get_mapping_rules(&src_id, &dst_id).unwrap();
            assert!(rules.iter().all(|r| r.get("plasticity_frozen").is_none()));
        }
        let state = svc.learning_frozen_state().await?;
        assert_eq!(
            state.mappings,
            vec![(src_id.as_base_64(), dst_id.as_base_64())]
        );
        assert!(state.memory_areas.is_empty());

        // Simulate learning, then re-PUT the same rule: the freeze survives, no regeneration.
        {
            let mut npu = dyn_npu.lock().unwrap();
            let target = npu.get_outgoing_synapses(s0 as u32)[0].0;
            assert!(npu.update_synapse_weight(
                feagi_npu_neural::types::NeuronId(s0 as u32),
                feagi_npu_neural::types::NeuronId(target),
                feagi_npu_neural::types::SynapticWeight(7.0)
            ));
        }
        let regenerated = svc
            .update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule.clone()])
            .await?;
        assert_eq!(
            regenerated, 1,
            "identical rule reports the existing synapse count; the unchanged weight below \
             proves nothing was regenerated"
        );
        {
            let npu = dyn_npu.lock().unwrap();
            assert_eq!(npu.get_outgoing_synapses(s0 as u32)[0].1, 7.0);
            assert_eq!(npu.is_stdp_mapping_frozen(src_idx, dst_idx), Some(true));
        }

        let (reset, weight) = svc
            .reset_mapping_weights(&src_id.as_base_64(), &dst_id.as_base_64())
            .await
            .map(|info| (info.synapses_reset, info.weight))?;
        assert_eq!((reset, weight), (1, 2.0));
        {
            let npu = dyn_npu.lock().unwrap();
            assert_eq!(npu.get_outgoing_synapses(s0 as u32)[0].1, 2.0);
        }

        svc.set_mapping_plasticity_frozen(&src_id.as_base_64(), &dst_id.as_base_64(), false)
            .await?;
        assert_eq!(
            connectome
                .read()
                .mapping_plasticity_frozen(&src_id, &dst_id),
            Some(false)
        );
        assert!(svc
            .set_mapping_plasticity_frozen(&dst_id.as_base_64(), &src_id.as_base_64(), true)
            .await
            .is_err());

        // Deleting the mapping (empty rules: the delete route and PUT-with-empty-rules both
        // take this path) drops its freeze; a mapping created later starts unfrozen.
        svc.set_mapping_plasticity_frozen(&src_id.as_base_64(), &dst_id.as_base_64(), true)
            .await?;
        assert_eq!(svc.learning_frozen_state().await?.mappings.len(), 1);
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), Vec::new())
            .await?;
        assert!(
            svc.learning_frozen_state().await?.mappings.is_empty(),
            "deleted mapping no longer listed as frozen"
        );
        svc.update_cortical_mapping(src_id.as_base_64(), dst_id.as_base_64(), vec![rule.clone()])
            .await?;
        assert_eq!(
            connectome
                .read()
                .mapping_plasticity_frozen(&src_id, &dst_id),
            Some(false),
            "recreated mapping is unfrozen"
        );
        assert!(svc.learning_frozen_state().await?.mappings.is_empty());
        Ok(())
    }

    type OwnedMemoryTwinFixture = (
        ConnectomeServiceImpl,
        Arc<RwLock<ConnectomeManager>>,
        Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
        Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        CorticalID,
        CorticalID,
        CorticalID,
    );

    fn owned_memory_twin_fixture() -> OwnedMemoryTwinFixture {
        use super::ConnectomeServiceImpl;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType,
            IOCorticalAreaConfigurationFlag, MemoryCorticalType,
        };
        use parking_lot::RwLock;
        use std::sync::Arc;

        let source_a_id = CorticalID::try_from_bytes(b"cowna001").expect("source A ID");
        let source_b_id = CorticalID::try_from_bytes(b"cownb001").expect("source B ID");
        let memory_id = CorticalID::try_from_bytes(b"mmem0001").expect("memory ID");
        let dimensions = CorticalAreaDimensions::new(1, 1, 1).expect("valid dimensions");

        let source_a = CorticalArea::new(
            source_a_id,
            0,
            "source_a".to_string(),
            dimensions,
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .expect("source A area");
        let source_b = CorticalArea::new(
            source_b_id,
            0,
            "source_b".to_string(),
            dimensions,
            (1, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .expect("source B area");
        let mut memory = CorticalArea::new(
            memory_id,
            0,
            "memory".to_string(),
            dimensions,
            (2, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .expect("memory area");
        memory
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        memory
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([
                (source_a_id, source_a.clone()),
                (source_b_id, source_b.clone()),
                (memory_id, memory.clone()),
            ]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let npu =
            RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).expect("test NPU");
        let dynamic_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dynamic_npu.clone(),
        )));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.add_cortical_area(source_a).expect("add source A");
            manager.add_cortical_area(source_b).expect("add source B");
            manager.add_cortical_area(memory).expect("add memory");
        }
        let current_genome = Arc::new(RwLock::new(Some(genome)));
        let service = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        (
            service,
            connectome,
            current_genome,
            dynamic_npu,
            source_a_id,
            source_b_id,
            memory_id,
        )
    }

    #[tokio::test]
    async fn delete_episodic_mapping_removes_only_its_owned_twin_and_persists() -> ServiceResult<()>
    {
        use crate::traits::ConnectomeService;

        let (service, connectome, current_genome, dynamic_npu, source_a_id, source_b_id, memory_id) =
            owned_memory_twin_fixture();
        let episodic_mapping = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        service
            .update_cortical_mapping(
                source_a_id.as_base_64(),
                memory_id.as_base_64(),
                episodic_mapping.clone(),
            )
            .await?;
        service
            .update_cortical_mapping(
                source_b_id.as_base_64(),
                memory_id.as_base_64(),
                episodic_mapping,
            )
            .await?;

        let (twin_a_id, twin_b_id, memory_idx, source_a_idx, source_b_idx) = {
            let manager = connectome.read();
            let twins = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .expect("memory twin index");
            (
                CorticalID::try_from_base_64(
                    twins
                        .get(&source_a_id.as_base_64())
                        .and_then(|value| value.as_str())
                        .expect("source A twin"),
                )
                .expect("valid source A twin"),
                CorticalID::try_from_base_64(
                    twins
                        .get(&source_b_id.as_base_64())
                        .and_then(|value| value.as_str())
                        .expect("source B twin"),
                )
                .expect("valid source B twin"),
                manager.get_cortical_idx(&memory_id).expect("memory index"),
                manager
                    .get_cortical_idx(&source_a_id)
                    .expect("source A index"),
                manager
                    .get_cortical_idx(&source_b_id)
                    .expect("source B index"),
            )
        };

        service
            .update_cortical_mapping(source_a_id.as_base_64(), memory_id.as_base_64(), vec![])
            .await?;

        {
            let manager = connectome.read();
            assert!(!manager.has_cortical_area(&twin_a_id));
            assert!(manager.has_cortical_area(&twin_b_id));
            let memory = manager
                .get_cortical_area(&memory_id)
                .expect("memory remains");
            let twins = memory
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("sibling twin index remains");
            assert!(!twins.contains_key(&source_a_id.as_base_64()));
            assert_eq!(
                twins
                    .get(&source_b_id.as_base_64())
                    .and_then(|value| value.as_str()),
                Some(twin_b_id.as_base_64().as_str())
            );
            let mappings = memory
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
                .expect("sibling replay mapping remains");
            assert!(!mappings.contains_key(&twin_a_id.as_base_64()));
            assert!(mappings.contains_key(&twin_b_id.as_base_64()));
        }
        {
            let mut npu = dynamic_npu.lock().expect("NPU lock");
            assert!(
                !npu.unregister_memory_twin_mapping(memory_idx, source_a_idx),
                "source A replay route must be unregistered during teardown"
            );
            assert!(
                npu.unregister_memory_twin_mapping(memory_idx, source_b_idx),
                "source B replay route must remain registered"
            );
        }
        {
            let genome = current_genome.read();
            let genome = genome.as_ref().expect("runtime genome");
            assert!(!genome.cortical_areas.contains_key(&twin_a_id));
            assert!(genome.cortical_areas.contains_key(&twin_b_id));
            let memory = genome
                .cortical_areas
                .get(&memory_id)
                .expect("memory persists");
            let twins = memory
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("persisted sibling twin index");
            assert!(!twins.contains_key(&source_a_id.as_base_64()));
            assert!(twins.contains_key(&source_b_id.as_base_64()));
        }

        Ok(())
    }

    #[tokio::test]
    async fn delete_upstream_area_removes_only_its_owned_twin_and_persists() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (
            service,
            connectome,
            current_genome,
            _dynamic_npu,
            source_a_id,
            source_b_id,
            memory_id,
        ) = owned_memory_twin_fixture();
        let episodic_mapping = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        service
            .update_cortical_mapping(
                source_a_id.as_base_64(),
                memory_id.as_base_64(),
                episodic_mapping.clone(),
            )
            .await?;
        service
            .update_cortical_mapping(
                source_b_id.as_base_64(),
                memory_id.as_base_64(),
                episodic_mapping,
            )
            .await?;

        let (twin_a_id, twin_b_id) = {
            let manager = connectome.read();
            let twins = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .expect("memory twin index");
            (
                CorticalID::try_from_base_64(
                    twins
                        .get(&source_a_id.as_base_64())
                        .and_then(|value| value.as_str())
                        .expect("source A twin"),
                )
                .expect("valid source A twin"),
                CorticalID::try_from_base_64(
                    twins
                        .get(&source_b_id.as_base_64())
                        .and_then(|value| value.as_str())
                        .expect("source B twin"),
                )
                .expect("valid source B twin"),
            )
        };

        service
            .delete_cortical_area(&source_a_id.as_base_64())
            .await?;

        {
            let manager = connectome.read();
            assert!(!manager.has_cortical_area(&source_a_id));
            assert!(!manager.has_cortical_area(&twin_a_id));
            assert!(manager.has_cortical_area(&source_b_id));
            assert!(manager.has_cortical_area(&twin_b_id));
            let memory = manager
                .get_cortical_area(&memory_id)
                .expect("memory remains");
            let twins = memory
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("sibling twin index remains");
            assert!(!twins.contains_key(&source_a_id.as_base_64()));
            assert!(twins.contains_key(&source_b_id.as_base_64()));
        }
        {
            let genome = current_genome.read();
            let genome = genome.as_ref().expect("runtime genome");
            assert!(!genome.cortical_areas.contains_key(&source_a_id));
            assert!(!genome.cortical_areas.contains_key(&twin_a_id));
            assert!(genome.cortical_areas.contains_key(&source_b_id));
            assert!(genome.cortical_areas.contains_key(&twin_b_id));
            let memory = genome
                .cortical_areas
                .get(&memory_id)
                .expect("memory persists");
            let twins = memory
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("persisted sibling twin index");
            assert!(!twins.contains_key(&source_a_id.as_base_64()));
            assert!(twins.contains_key(&source_b_id.as_base_64()));
        }

        Ok(())
    }

    #[tokio::test]
    async fn delete_twin_directly_leaves_no_dangling_index_entry() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (
            service,
            connectome,
            current_genome,
            dynamic_npu,
            source_a_id,
            _source_b_id,
            memory_id,
        ) = owned_memory_twin_fixture();
        service
            .update_cortical_mapping(
                source_a_id.as_base_64(),
                memory_id.as_base_64(),
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .await?;
        let (twin_id, memory_idx, source_idx) = {
            let manager = connectome.read();
            let twin_b64 = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.get(source_a_id.as_base_64()))
                .and_then(|value| value.as_str())
                .expect("twin index entry")
                .to_string();
            (
                CorticalID::try_from_base_64(&twin_b64).expect("valid twin id"),
                manager.get_cortical_idx(&memory_id).expect("memory idx"),
                manager.get_cortical_idx(&source_a_id).expect("source idx"),
            )
        };
        assert!(dynamic_npu
            .lock()
            .unwrap()
            .get_memory_twin_mapping(memory_idx, source_idx)
            .is_some());

        service.delete_cortical_area(&twin_id.as_base_64()).await?;

        {
            let manager = connectome.read();
            assert!(!manager.has_cortical_area(&twin_id));
            assert!(manager.has_cortical_area(&source_a_id));
            assert!(
                !manager
                    .get_cortical_area(&memory_id)
                    .expect("memory remains")
                    .properties
                    .contains_key("memory_twin_areas"),
                "live index must not keep the deleted twin"
            );
        }
        assert!(
            dynamic_npu
                .lock()
                .unwrap()
                .get_memory_twin_mapping(memory_idx, source_idx)
                .is_none(),
            "NPU replay binding must be removed with the twin"
        );
        let genome = current_genome.read();
        let genome = genome.as_ref().expect("runtime genome");
        assert!(!genome.cortical_areas.contains_key(&twin_id));
        assert!(!genome
            .cortical_areas
            .get(&memory_id)
            .expect("memory persists")
            .properties
            .contains_key("memory_twin_areas"));
        Ok(())
    }

    #[tokio::test]
    async fn delete_genome_index_entry_valued_by_deleted_twin_is_removed() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (service, connectome, current_genome, _npu, source_a_id, _source_b_id, memory_id) =
            owned_memory_twin_fixture();
        service
            .update_cortical_mapping(
                source_a_id.as_base_64(),
                memory_id.as_base_64(),
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .await?;
        let twin_id = {
            let manager = connectome.read();
            let twin_b64 = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.get(source_a_id.as_base_64()))
                .and_then(|value| value.as_str())
                .expect("twin index entry")
                .to_string();
            CorticalID::try_from_base_64(&twin_b64).expect("valid twin id")
        };
        // Classifier stamps are not torn down by the owner mapping, so the genome-side
        // cleanup must still drop the entry by value. Simulate that by detaching the live
        // index first: the live twin is then deleted as a plain area.
        connectome
            .write()
            .remove_memory_twin_mapping(&memory_id.as_base_64(), &source_a_id.as_base_64())
            .expect("detach live index");
        assert!(current_genome
            .read()
            .as_ref()
            .expect("runtime genome")
            .cortical_areas
            .get(&memory_id)
            .and_then(|area| area.properties.get("memory_twin_areas"))
            .and_then(|value| value.get(source_a_id.as_base_64()))
            .is_some());

        service.delete_cortical_area(&twin_id.as_base_64()).await?;

        let genome = current_genome.read();
        let genome = genome.as_ref().expect("runtime genome");
        assert!(!genome.cortical_areas.contains_key(&twin_id));
        let still_indexed = genome
            .cortical_areas
            .get(&memory_id)
            .and_then(|area| area.properties.get("memory_twin_areas"))
            .and_then(|value| value.as_object())
            .is_some_and(|twins| {
                twins
                    .values()
                    .any(|v| v.as_str() == Some(&twin_id.as_base_64()))
            });
        assert!(
            !still_indexed,
            "genome index must not point at the deleted twin"
        );
        Ok(())
    }

    #[tokio::test]
    async fn delete_upstream_after_reload_removes_twin_without_index() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (service, connectome, current_genome, _npu, source_a_id, source_b_id, memory_id) =
            owned_memory_twin_fixture();
        service
            .update_cortical_mapping(
                source_a_id.as_base_64(),
                memory_id.as_base_64(),
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .await?;
        let twin_id = {
            let manager = connectome.read();
            let twin_b64 = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.get(source_a_id.as_base_64()))
                .and_then(|value| value.as_str())
                .expect("twin index entry")
                .to_string();
            CorticalID::try_from_base_64(&twin_b64).expect("valid twin id")
        };
        // A reloaded genome keeps `memory_twin_of` but neither the index nor the owner field.
        {
            let mut manager = connectome.write();
            let memory = manager.get_cortical_area_mut(&memory_id).expect("memory");
            memory.properties.remove("memory_twin_areas");
            let twin = manager.get_cortical_area_mut(&twin_id).expect("twin");
            twin.properties.remove("memory_twin_for");
            assert_eq!(
                twin.properties
                    .get("memory_twin_of")
                    .and_then(|v| v.as_str()),
                Some(source_a_id.as_base_64().as_str())
            );
        }
        {
            let mut genome = current_genome.write();
            let genome = genome.as_mut().expect("runtime genome");
            genome
                .cortical_areas
                .get_mut(&memory_id)
                .expect("memory")
                .properties
                .remove("memory_twin_areas");
        }

        service
            .delete_cortical_area(&source_a_id.as_base_64())
            .await?;

        let manager = connectome.read();
        assert!(!manager.has_cortical_area(&source_a_id));
        assert!(
            !manager.has_cortical_area(&twin_id),
            "twin must go with its upstream"
        );
        assert!(manager.has_cortical_area(&source_b_id));
        for region_id in manager.get_brain_region_ids() {
            let region = manager.get_brain_region(region_id).expect("region");
            assert!(!region.contains_area(&twin_id));
        }
        let genome = current_genome.read();
        let genome = genome.as_ref().expect("runtime genome");
        assert!(!genome.cortical_areas.contains_key(&twin_id));
        for region in genome.brain_regions.values() {
            assert!(!region.contains_area(&twin_id));
        }
        Ok(())
    }

    /// Minimal runtime genome of 1x1x1 custom areas.
    #[cfg(feature = "connectome-io")]
    fn rollback_test_genome(
        genome_id: &str,
        area_names: &[&[u8; 8]],
    ) -> feagi_evolutionary::RuntimeGenome {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let mut cortical_areas = HashMap::new();
        for (offset, name) in area_names.iter().enumerate() {
            let id = CorticalID::try_from_bytes(name).unwrap();
            let area = CorticalArea::new(
                id,
                7 + offset as u32,
                format!("rollback-area-{offset}"),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (offset as i32, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            cortical_areas.insert(id, area);
        }
        feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: genome_id.to_string(),
                genome_title: genome_id.to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        }
    }

    #[cfg(feature = "connectome-io")]
    fn lite_snapshot_of(
        genome: &feagi_evolutionary::RuntimeGenome,
    ) -> feagi_npu_neural::types::connectome::ConnectomeSnapshot {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Lite,
            genome_json: Some(feagi_evolutionary::save_genome_to_json(genome).unwrap()),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        }
        .to_lite_snapshot()
    }

    /// Area count, neuron count, (id, name) of every area, and the stored genome's (id, signature).
    #[cfg(feature = "connectome-io")]
    type BrainFingerprint = (
        usize,
        usize,
        Vec<(String, String)>,
        Option<(String, String)>,
    );

    /// What must be identical before and after a failed import: area set, neuron count and
    /// the stored genome (id and content signature). Cortical indices are not compared: the
    /// regular full import renumbers areas it re-adds, and neuron rows follow by remap.
    #[cfg(feature = "connectome-io")]
    fn brain_fingerprint(
        connectome: &Arc<RwLock<ConnectomeManager>>,
        current_genome: &Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    ) -> BrainFingerprint {
        let manager = connectome.read();
        let mut areas: Vec<(String, String)> = manager
            .get_cortical_area_ids()
            .into_iter()
            .map(|id| {
                let name = manager
                    .get_cortical_area(id)
                    .map(|area| area.name.clone())
                    .unwrap_or_default();
                (id.as_base_64(), name)
            })
            .collect();
        areas.sort();
        (
            areas.len(),
            manager.get_neuron_count(),
            areas,
            current_genome.read().as_ref().map(|genome| {
                (
                    genome.metadata.genome_id.clone(),
                    genome.signatures.genome.clone(),
                )
            }),
        )
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_failing_after_replacement_leaves_the_previous_brain_unchanged(
    ) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_state_manager::{GenomeState, StateManager};

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        let previous = rollback_test_genome("previous-brain", &[b"crbk0001", b"crbk0002"]);
        svc.import_connectome(lite_snapshot_of(&previous)).await?;
        let before = brain_fingerprint(&connectome, &current_genome);
        assert!(before.1 > 0, "the previous brain must hold neurons");

        // A lite overlay synapse naming a neuron of an area the genome does not have fails
        // after the previous brain was already replaced.
        let failing = rollback_test_genome("failing-brain", &[b"crbk0003", b"crbk0004"]);
        let mut failing_snapshot = lite_snapshot_of(&failing);
        let missing_neuron =
            || feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                cortical_id: CorticalID::try_from_bytes(b"cmiss001")
                    .unwrap()
                    .as_base_64(),
                x: 0,
                y: 0,
                z: 0,
                neuron_index: 0,
            };
        failing_snapshot.lite_synapses = vec![
            feagi_npu_neural::types::connectome::SerializableSemanticSynapse {
                source: missing_neuron(),
                target: missing_neuron(),
                weight: 1.0,
                postsynaptic_potential: 1.0,
                synapse_type: 0,
                delay_bursts: 1,
                edge_flags: 0,
                eligibility_trace: 0.0,
            },
        ];
        let error = svc
            .import_connectome(failing_snapshot)
            .await
            .expect_err("the overlay must reject the unknown neuron");
        assert!(
            error.to_string().contains("cmiss001") || error.to_string().contains("Y21pc3MwMDE="),
            "the original error is returned: {error}"
        );

        let after = brain_fingerprint(&connectome, &current_genome);
        assert_eq!(
            after, before,
            "area set, neuron count and hash are unchanged"
        );
        assert_eq!(
            StateManager::instance().read().get_genome_state(),
            GenomeState::Loaded,
            "the previous brain is live, so the genome state is not Error"
        );
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_failing_before_replacement_does_not_touch_the_brain() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        let previous = rollback_test_genome("previous-brain", &[b"crbk0001"]);
        svc.import_connectome(lite_snapshot_of(&previous)).await?;
        let before = brain_fingerprint(&connectome, &current_genome);

        let mut broken = lite_snapshot_of(&previous);
        broken.genome_json = Some("{ not json".to_string());
        assert!(svc.import_connectome(broken).await.is_err());

        assert_eq!(brain_fingerprint(&connectome, &current_genome), before);
        Ok(())
    }

    /// A genome with the three defects older saves carry: a region naming an undefined area,
    /// a replay twin of an undefined area, and a leak stored as a percent.
    #[cfg(feature = "connectome-io")]
    fn defective_genome_json() -> String {
        serde_json::json!({
            "genome_schema_version": 7,
            "genome_id": "defective-genome",
            "genome_title": "defective-genome",
            "genome_description": "",
            "version": "2.0",
            "blueprint": {
                "_power": {
                    "cortical_name": "Power",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [0, 0, 0],
                    "cortical_type": "CORE"
                },
                "cdef0001": {
                    "cortical_name": "leaky",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [1, 0, 0],
                    "cortical_type": "CUSTOM",
                    "leak_coefficient": 10
                },
                "ctwn0001": {
                    "cortical_name": "orphan-twin",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [2, 0, 0],
                    "cortical_type": "CUSTOM",
                    "memory_twin_of": "cgone001"
                }
            },
            "brain_regions": {
                "01a1a966-c1c3-7b53-8c89-4e91cabe3e92": {
                    "title": "Root",
                    "cortical_areas": ["_power", "cdef0001", "ctwn0001", "cgone002"]
                }
            },
            "neuron_morphologies": {},
            "physiology": { "simulation_timestep": 0.025, "max_age": 1 },
            "stats": { "innate_cortical_area_count": 3, "innate_neuron_count": 0, "innate_synapse_count": 0 },
            "signatures": { "genome": "0", "blueprint": "0", "physiology": "0" },
            "timestamp": 0.0
        })
        .to_string()
    }

    /// Load a defective genome, export the connectome, import it twice: both imports succeed,
    /// the area set is the same each time and the repaired genome is valid. Hashes and neuron
    /// counts are deliberately not compared across imports (separate drift investigation).
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn defective_genome_exports_and_imports_twice_with_the_same_areas() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_state_manager::StateManager;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let mut template = lite_snapshot_of(&rollback_test_genome("template", &[b"crbk0001"]));
        template.genome_json = Some(defective_genome_json());

        let source_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let source =
            ConnectomeServiceImpl::new(source_manager.clone(), Arc::new(RwLock::new(None)));
        source.import_connectome(template).await?;
        let exported = source
            .export_connectome(ConnectomePersistMode::Full)
            .await?;

        let target_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let target =
            ConnectomeServiceImpl::new(target_manager.clone(), Arc::new(RwLock::new(None)));
        let area_set = || -> Vec<String> {
            let manager = target_manager.read();
            let mut ids: Vec<String> = manager
                .get_cortical_area_ids()
                .into_iter()
                .map(|id| id.as_base_64())
                .collect();
            ids.sort();
            ids
        };

        target.import_connectome(exported.clone()).await?;
        let first = area_set();
        assert_eq!(
            StateManager::instance()
                .read()
                .get_core_state()
                .get_genome_validity(),
            Some(true),
            "the repaired genome validates"
        );
        target.import_connectome(exported).await?;
        let second = area_set();

        assert_eq!(first, second, "both imports hold the same areas");
        let twin = CorticalID::try_from_bytes(b"ctwn0001")
            .unwrap()
            .as_base_64();
        assert!(!first.contains(&twin), "the orphan twin is dropped");
        assert!(first.contains(
            &CorticalID::try_from_bytes(b"cdef0001")
                .unwrap()
                .as_base_64()
        ));
        assert_eq!(
            StateManager::instance()
                .read()
                .get_core_state()
                .get_genome_validity(),
            Some(true)
        );
        Ok(())
    }

    /// A genome load and the import of its export must hold the same areas, also when an
    /// episodic upstream-to-memory pair has no saved twin: the load creates the twin itself.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn genome_load_and_import_of_its_export_hold_the_same_areas() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let genome_json = serde_json::json!({
            "genome_schema_version": 7,
            "genome_id": "episodic-pair",
            "genome_title": "episodic-pair",
            "genome_description": "",
            "version": "2.0",
            "blueprint": {
                "_power": {
                    "cortical_name": "Power",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [0, 0, 0],
                    "cortical_type": "CORE"
                },
                "cupa0001": {
                    "cortical_name": "upstream",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [1, 0, 0],
                    "cortical_type": "CUSTOM",
                    "cortical_mapping_dst": {
                        "mupm0001": [{ "morphology_id": "episodic_memory" }]
                    }
                },
                "mupm0001": {
                    "cortical_name": "memory",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [2, 0, 0],
                    "cortical_type": "MEMORY",
                    "is_mem_type": true,
                    "temporal_depth": 1
                }
            },
            "brain_regions": {},
            "neuron_morphologies": {},
            "physiology": { "simulation_timestep": 0.025, "max_age": 1 },
            "stats": { "innate_cortical_area_count": 3, "innate_neuron_count": 0, "innate_synapse_count": 0 },
            "signatures": { "genome": "0", "blueprint": "0", "physiology": "0" },
            "timestamp": 0.0
        })
        .to_string();
        let mut load = lite_snapshot_of(&rollback_test_genome("template", &[b"crbk0001"]));
        load.genome_json = Some(genome_json);

        let area_set = |manager: &Arc<RwLock<ConnectomeManager>>| -> Vec<String> {
            let manager = manager.read();
            let mut ids: Vec<String> = manager
                .get_cortical_area_ids()
                .into_iter()
                .map(|id| id.as_base_64())
                .collect();
            ids.sort();
            ids
        };

        let loaded_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let loaded =
            ConnectomeServiceImpl::new(loaded_manager.clone(), Arc::new(RwLock::new(None)));
        loaded.import_connectome(load).await?;
        let after_load = area_set(&loaded_manager);
        let exported = loaded
            .export_connectome(ConnectomePersistMode::Full)
            .await?;

        let imported_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let imported =
            ConnectomeServiceImpl::new(imported_manager.clone(), Arc::new(RwLock::new(None)));
        imported.import_connectome(exported).await?;
        let after_import = area_set(&imported_manager);

        assert_eq!(
            after_load.len(),
            10,
            "7 core areas, upstream, memory and its twin"
        );
        assert_eq!(after_load, after_import);
        Ok(())
    }

    /// Fixture with a non-root region holding the upstream and memory areas, and the twin the
    /// episodic mapping creates joined to that region.
    #[allow(clippy::type_complexity)]
    async fn twin_in_region_fixture() -> ServiceResult<(
        ConnectomeServiceImpl,
        Arc<RwLock<ConnectomeManager>>,
        Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
        String,
        CorticalID,
        CorticalID,
        CorticalID,
    )> {
        use crate::traits::ConnectomeService;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};

        let (service, connectome, current_genome, _npu, source_id, _other_id, memory_id) =
            owned_memory_twin_fixture();
        let region_id = RegionID::new();
        let region_key = region_id.to_string();
        let region = BrainRegion::new(region_id, "twin-region".to_string(), RegionType::Undefined)
            .expect("region")
            .with_areas([source_id, memory_id]);
        // A parentless region is the root, which twins may not join: nest the region in one.
        let root_id = RegionID::new();
        let root_key = root_id.to_string();
        let root = BrainRegion::new(root_id, "root".to_string(), RegionType::Undefined)
            .expect("root region");
        {
            let mut manager = connectome.write();
            manager
                .add_brain_region(root.clone(), None)
                .expect("add root");
            manager
                .add_brain_region(region.clone(), Some(root_key.clone()))
                .expect("add region");
        }
        {
            let mut genome = current_genome.write();
            let genome = genome.as_mut().expect("runtime genome");
            genome.brain_regions.insert(root_key, root);
        }
        current_genome
            .write()
            .as_mut()
            .expect("runtime genome")
            .brain_regions
            .insert(region_key.clone(), region);

        service
            .update_cortical_mapping(
                source_id.as_base_64(),
                memory_id.as_base_64(),
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .await?;
        let twin_id = {
            let manager = connectome.read();
            let twin_b64 = manager
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.get(source_id.as_base_64()))
                .and_then(|value| value.as_str())
                .expect("twin index entry")
                .to_string();
            CorticalID::try_from_base_64(&twin_b64).expect("valid twin id")
        };
        assert!(
            connectome
                .read()
                .get_brain_region(&region_key)
                .expect("region")
                .contains_area(&twin_id),
            "the generated twin joins the upstream area's region"
        );
        Ok((
            service,
            connectome,
            current_genome,
            region_key,
            source_id,
            memory_id,
            twin_id,
        ))
    }

    /// The twin must be absent from the live region, the stored genome region and the
    /// exported genome.
    async fn assert_twin_absent_everywhere(
        service: &ConnectomeServiceImpl,
        connectome: &Arc<RwLock<ConnectomeManager>>,
        current_genome: &Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
        region_key: &str,
        twin_id: &CorticalID,
    ) {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        {
            let manager = connectome.read();
            assert!(!manager.has_cortical_area(twin_id), "live area is gone");
            assert!(
                !manager
                    .get_brain_region(region_key)
                    .expect("live region")
                    .contains_area(twin_id),
                "live region does not list the twin"
            );
        }
        {
            let genome = current_genome.read();
            let genome = genome.as_ref().expect("runtime genome");
            assert!(!genome.cortical_areas.contains_key(twin_id));
            assert!(!genome
                .brain_regions
                .get(region_key)
                .expect("genome region")
                .contains_area(twin_id));
        }
        let exported = service
            .export_connectome(ConnectomePersistMode::Full)
            .await
            .expect("export");
        let exported_genome: serde_json::Value =
            serde_json::from_str(exported.genome_json.as_deref().expect("genome in export"))
                .expect("exported genome JSON");
        assert!(
            !exported_genome.to_string().contains(&twin_id.as_base_64()),
            "the exported genome must not mention the twin"
        );
    }

    #[tokio::test]
    async fn delete_twin_then_memory_then_update_region_leaves_no_twin() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (service, connectome, current_genome, region_key, _source, memory_id, twin_id) =
            twin_in_region_fixture().await?;

        service.delete_cortical_area(&twin_id.as_base_64()).await?;
        service
            .delete_cortical_area(&memory_id.as_base_64())
            .await?;
        service
            .update_brain_region(
                &region_key,
                HashMap::from([("title".to_string(), serde_json::json!("renamed-region"))]),
            )
            .await?;

        assert_twin_absent_everywhere(
            &service,
            &connectome,
            &current_genome,
            &region_key,
            &twin_id,
        )
        .await;
        Ok(())
    }

    #[tokio::test]
    async fn delete_memory_area_removes_its_twin_from_live_state() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (service, connectome, current_genome, region_key, source_id, memory_id, twin_id) =
            twin_in_region_fixture().await?;
        // No upstream-to-memory rule is left to trigger the mapping teardown, so only the
        // memory area's own twin index can find the twin.
        {
            let mut manager = connectome.write();
            let source = manager.get_cortical_area_mut(&source_id).expect("source");
            if let Some(dst) = source
                .properties
                .get_mut("cortical_mapping_dst")
                .and_then(|value| value.as_object_mut())
            {
                dst.remove(&memory_id.as_base_64());
            }
        }

        service
            .delete_cortical_area(&memory_id.as_base_64())
            .await?;
        service
            .update_brain_region(
                &region_key,
                HashMap::from([("title".to_string(), serde_json::json!("renamed-region"))]),
            )
            .await?;

        assert_twin_absent_everywhere(
            &service,
            &connectome,
            &current_genome,
            &region_key,
            &twin_id,
        )
        .await;
        Ok(())
    }

    /// Area hash, mapping hash, (id, index) of every area and neuron count.
    #[cfg(feature = "connectome-io")]
    fn index_fingerprint(
        connectome: &Arc<RwLock<ConnectomeManager>>,
    ) -> (u64, u64, Vec<(String, u32)>, usize) {
        let manager = connectome.read();
        let mut indices: Vec<(String, u32)> = manager
            .get_cortical_area_ids()
            .into_iter()
            .map(|id| {
                (
                    id.as_base_64(),
                    manager.get_cortical_idx(id).expect("registered area"),
                )
            })
            .collect();
        indices.sort();
        (
            manager.compute_cortical_areas_hash(),
            manager.compute_cortical_mappings_hash(),
            indices,
            manager.get_neuron_count(),
        )
    }

    /// Three areas, one mapping, none with a stored index.
    #[cfg(feature = "connectome-io")]
    fn mapped_genome_json() -> String {
        let area = |name: &str, x: i32, mapping: Option<&str>| {
            let mut area = serde_json::json!({
                "cortical_name": name,
                "block_boundaries": [1, 1, 1],
                "relative_coordinate": [x, 0, 0],
                "cortical_type": "CUSTOM"
            });
            if let Some(destination) = mapping {
                area["cortical_mapping_dst"] =
                    serde_json::json!({ destination: [{ "morphology_id": "projector" }] });
            }
            area
        };
        serde_json::json!({
            "genome_schema_version": 7,
            "genome_id": "mapped-genome",
            "genome_title": "mapped-genome",
            "genome_description": "",
            "version": "2.0",
            "blueprint": {
                "_power": {
                    "cortical_name": "Power",
                    "block_boundaries": [1, 1, 1],
                    "relative_coordinate": [0, 0, 0],
                    "cortical_type": "CORE"
                },
                "cidx0001": area("first", 1, Some("cidx0002")),
                "cidx0002": area("second", 2, None),
                "cidx0003": area("third", 3, None)
            },
            "brain_regions": {},
            "neuron_morphologies": {},
            "physiology": { "simulation_timestep": 0.025, "max_age": 1 },
            "stats": { "innate_cortical_area_count": 4, "innate_neuron_count": 0, "innate_synapse_count": 0 },
            "signatures": { "genome": "0", "blueprint": "0", "physiology": "0" },
            "timestamp": 0.0
        })
        .to_string()
    }

    /// Exporting a brain and importing it again, repeatedly, reproduces the cortical indices
    /// (and so the area hash that includes them), the mapping hash and the neuron count, also
    /// into a service whose counter was left high by a different brain.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn repeated_full_import_reproduces_indices_and_hashes() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let mut load = lite_snapshot_of(&rollback_test_genome("template", &[b"crbk0001"]));
        load.genome_json = Some(mapped_genome_json());
        let source_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let source =
            ConnectomeServiceImpl::new(source_manager.clone(), Arc::new(RwLock::new(None)));
        source.import_connectome(load).await?;
        let exported = source
            .export_connectome(ConnectomePersistMode::Full)
            .await?;
        // The export fills in default area properties a hand-written genome omits, so the
        // hashes are compared across imports of the export, and only the indices against
        // the source.
        let source_indices = index_fingerprint(&source_manager).2;
        assert!(
            source_indices.len() > 7,
            "the source holds non-core areas with indices"
        );

        // A different brain first: its areas push the target's index counter up.
        let target_manager = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let target =
            ConnectomeServiceImpl::new(target_manager.clone(), Arc::new(RwLock::new(None)));
        target
            .import_connectome(lite_snapshot_of(&rollback_test_genome(
                "other-brain",
                &[b"crbk0001", b"crbk0002", b"crbk0003", b"crbk0004"],
            )))
            .await?;

        target.import_connectome(exported.clone()).await?;
        let first = index_fingerprint(&target_manager);
        assert_eq!(first.2, source_indices, "indices match the exported brain");
        for round in 1..3 {
            target.import_connectome(exported.clone()).await?;
            assert_eq!(
                index_fingerprint(&target_manager),
                first,
                "import {round} must reproduce indices, hashes and neurons"
            );
        }
        // Exporting the imported brain and importing that again is a fixed point too.
        for round in 0..2 {
            let again = target
                .export_connectome(ConnectomePersistMode::Full)
                .await?;
            target.import_connectome(again).await?;
            assert_eq!(
                index_fingerprint(&target_manager),
                first,
                "export and import cycle {round} must not drift"
            );
        }
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn rollback_restores_the_original_cortical_indices() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let mut previous = lite_snapshot_of(&rollback_test_genome("template", &[b"crbk0001"]));
        previous.genome_json = Some(mapped_genome_json());
        svc.import_connectome(previous).await?;
        // Import the brain's own export first, so the properties the export fills in are
        // already present and the comparison is between like states.
        let own_export = svc
            .export_connectome(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full)
            .await?;
        svc.import_connectome(own_export).await?;
        let before = index_fingerprint(&connectome);

        let mut failing = lite_snapshot_of(&rollback_test_genome(
            "failing",
            &[b"crbk0005", b"crbk0006"],
        ));
        failing.lite_synapses = vec![
            feagi_npu_neural::types::connectome::SerializableSemanticSynapse {
                source: feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                    cortical_id: CorticalID::try_from_bytes(b"cmiss001")
                        .unwrap()
                        .as_base_64(),
                    x: 0,
                    y: 0,
                    z: 0,
                    neuron_index: 0,
                },
                target: feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                    cortical_id: CorticalID::try_from_bytes(b"cmiss001")
                        .unwrap()
                        .as_base_64(),
                    x: 0,
                    y: 0,
                    z: 0,
                    neuron_index: 0,
                },
                weight: 1.0,
                postsynaptic_potential: 1.0,
                synapse_type: 0,
                delay_bursts: 1,
                edge_flags: 0,
                eligibility_trace: 0.0,
            },
        ];
        svc.import_connectome(failing)
            .await
            .expect_err("the overlay rejects the unknown neuron");

        assert_eq!(
            index_fingerprint(&connectome),
            before,
            "the rollback restores the original indices, hashes and neurons"
        );
        Ok(())
    }

    fn burst_runner_at_hz(
        frequency_hz: f64,
    ) -> Arc<RwLock<feagi_npu_burst_engine::BurstLoopRunner>> {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{BurstLoopRunner, DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;

        struct NoViz;
        impl feagi_npu_burst_engine::VisualizationPublisher for NoViz {
            fn publish_raw_fire_queue_for_agent(
                &self,
                _agent_id: &str,
                _fire_data: feagi_npu_burst_engine::RawFireQueueSnapshot,
            ) -> Result<(), String> {
                Ok(())
            }
        }

        struct NoMotor;
        impl feagi_npu_burst_engine::MotorPublisher for NoMotor {
            fn publish_motor(&self, _agent_id: &str, _data: &[u8]) -> Result<(), String> {
                Ok(())
            }
        }

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 10_000, 10)
            .expect("burst frequency test NPU");
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "genome-timestep-test",
        ));
        Arc::new(RwLock::new(BurstLoopRunner::new::<NoViz, NoMotor>(
            npu,
            None,
            None,
            frequency_hz,
        )))
    }

    #[test]
    fn restored_genome_rejects_non_positive_timestep() {
        let svc = ConnectomeServiceImpl::new(
            Arc::new(RwLock::new(
                feagi_brain_development::ConnectomeManager::new_for_testing(),
            )),
            Arc::new(RwLock::new(None)),
        );
        let err = svc
            .apply_restored_genome_burst_frequency(0.0)
            .expect_err("timestep must be positive");
        assert!(matches!(err, crate::types::ServiceError::InvalidInput(_)));
    }

    #[tokio::test]
    async fn import_connectome_restores_memory_plastic_and_regions_from_genome_json(
    ) -> ServiceResult<()> {
        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"csrcim01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmemim01").unwrap();
        let mut src = CorticalArea::new(
            src_id,
            7,
            "src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "projector",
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
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        let region = BrainRegion::new(
            RegionID::new(),
            "import-region".to_string(),
            RegionType::Undefined,
        )
        .unwrap()
        .with_areas([src_id, mem_id]);
        let region_key = region.region_id.to_string();

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src);
        cortical_areas.insert(mem_id, mem);
        let mut brain_regions = HashMap::new();
        brain_regions.insert(region_key.clone(), region);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "import".to_string(),
                genome_title: "import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_key.clone()),
            },
            cortical_areas,
            brain_regions,
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators: feagi_evolutionary::ModulatorRegistry::new(),
            physiology: feagi_evolutionary::PhysiologyConfig {
                simulation_timestep: 0.02,
                ..feagi_evolutionary::PhysiologyConfig::default()
            },
            signatures: feagi_evolutionary::GenomeSignatures {
                genome: "0".to_string(),
                blueprint: "0".to_string(),
                physiology: "0".to_string(),
                morphologies: None,
            },
            stats: feagi_evolutionary::GenomeStats::default(),
            change_history: Vec::new(),
        };
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let genome_load_counter = Arc::new(RwLock::new(0));
        let genome_load_timestamp = Arc::new(RwLock::new(None));
        let mut svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        svc.set_genome_load_signals(genome_load_counter.clone(), genome_load_timestamp.clone());
        let burst_runner = burst_runner_at_hz(10.0);
        svc.set_burst_runner(Arc::clone(&burst_runner));

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: Some(genome_json),
            memory_area_ids: vec![mem_id.as_base_64()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: vec![(src_id.as_base_64(), mem_id.as_base_64())],
            brain_region_ids: vec![region_key.clone()],
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        {
            let manager = connectome.read();
            assert!(manager.get_cortical_area(&mem_id).is_some());
            assert!(manager.get_brain_region(&region_key).is_some());
        }
        {
            let genome_guard = current_genome.read();
            let stored = genome_guard.as_ref().expect("genome restored");
            assert!(stored.cortical_areas.contains_key(&mem_id));
            assert!(stored.brain_regions.contains_key(&region_key));
            assert!((stored.physiology.simulation_timestep - 0.02).abs() < 1e-12);
        }
        assert!((burst_runner.read().get_frequency() - 50.0).abs() < 1e-6);
        assert_eq!(*genome_load_counter.read(), 1);
        assert!(genome_load_timestamp.read().is_some());
        {
            let state = feagi_state_manager::StateManager::instance();
            let mappings_hash = state.read().get_cortical_mappings_hash();
            assert_ne!(
                mappings_hash, 0,
                "connectome import must publish a non-zero cortical_mappings_hash"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_connectome_restores_classifier_assembly() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::classifiers::Classifier;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let kernel_id = CorticalID::try_from_bytes(b"ckernimp").unwrap();
        let class_id = CorticalID::try_from_bytes(b"cclassim").unwrap();
        let field_id = CorticalID::try_from_bytes(b"cfieldim").unwrap();
        let kernel_mem_id = CorticalID::try_from_bytes(b"mkernimp").unwrap();
        let class_mem_id = CorticalID::try_from_bytes(b"mclassim").unwrap();
        let twin_id = CorticalID::try_from_bytes(b"ctwinimp").unwrap();

        let custom = |id: CorticalID, name: &str| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };
        let memory = |id: CorticalID, name: &str| {
            let mut area = CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
            )
            .unwrap();
            area.properties
                .insert("is_mem_type".to_string(), serde_json::json!(true));
            area
        };

        let root_id = RegionID::new();
        let root_key = root_id.to_string();
        let classifier_region_id = RegionID::new();
        let region_key = classifier_region_id.to_string();
        let root_region =
            BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap();
        let mut classifier_region_props = HashMap::new();
        classifier_region_props.insert(
            "parent_region_id".to_string(),
            serde_json::json!(root_key.clone()),
        );
        let region = BrainRegion::new(
            classifier_region_id,
            "Classifier".to_string(),
            RegionType::Undefined,
        )
        .unwrap()
        .with_properties(classifier_region_props);
        let classifier = Classifier {
            classifier_id: "clf-import".to_string(),
            name: "Checker".to_string(),
            parent_region_id: region_key.clone(),
            coordinates_3d: [45, 15, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: kernel_mem_id.as_base_64(),
            error_area_id: "cerr0001".to_string(),
            class_memory_id: class_mem_id.as_base_64(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        };

        let mut cortical_areas = HashMap::new();
        for area in [
            custom(kernel_id, "Kernel"),
            custom(class_id, "Class"),
            custom(field_id, "field"),
            memory(kernel_mem_id, "Checker_kernel_mem"),
            memory(class_mem_id, "Checker_class_mem"),
            custom(twin_id, "Checker_field_twin"),
        ] {
            cortical_areas.insert(area.cortical_id, area);
        }
        let mut brain_regions = HashMap::new();
        brain_regions.insert(root_key.clone(), root_region);
        brain_regions.insert(region_key.clone(), region);
        let mut classifiers = HashMap::new();
        classifiers.insert(classifier.classifier_id.clone(), classifier);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "clf-import".to_string(),
                genome_title: "clf-import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(root_key.clone()),
            },
            cortical_areas,
            brain_regions,
            classifiers,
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: Some(genome_json),
            memory_area_ids: vec![kernel_mem_id.as_base_64(), class_mem_id.as_base_64()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: vec![root_key.clone(), region_key.clone()],
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        {
            let manager = connectome.read();
            let restored = manager
                .get_classifier("clf-import")
                .expect("classifier registry restored");
            assert_eq!(restored.class_memory_id, class_mem_id.as_base_64());
            assert_eq!(restored.sample_memory_id, kernel_mem_id.as_base_64());
            assert_eq!(restored.error_area_id, "cerr0001");
            let kernel_mem = manager
                .get_cortical_area(&kernel_mem_id)
                .expect("sample memory area");
            assert_eq!(
                kernel_mem
                    .properties
                    .get("classifier_role")
                    .and_then(|value| value.as_str()),
                Some("sample_memory")
            );
            assert_eq!(
                kernel_mem
                    .properties
                    .get("memory_twin_areas")
                    .and_then(|value| value.as_object())
                    .map(|twins| twins.len()),
                Some(0)
            );
            let class_mem = manager
                .get_cortical_area(&class_mem_id)
                .expect("class memory area");
            assert_eq!(
                class_mem
                    .properties
                    .get("classifier_role")
                    .and_then(|value| value.as_str()),
                Some("class_memory")
            );
        }
        {
            let genome_guard = current_genome.read();
            let stored = genome_guard.as_ref().expect("runtime genome");
            assert!(
                stored.classifiers.contains_key("clf-import"),
                "sync must keep the restored classifier on the runtime genome"
            );
        }
        Ok(())
    }

    /// Genome with one `synaptic.reward` modulator (own driver area) and one plastic rstdp
    /// mapping subscribed to it. Returns the genome and the mapping's source/destination ids.
    #[cfg(feature = "connectome-io")]
    fn reward_modulated_rstdp_genome(
        modulator_id: &str,
    ) -> (
        feagi_evolutionary::RuntimeGenome,
        CorticalID,
        CorticalID,
        CorticalID,
    ) {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;

        let dims = CorticalAreaDimensions::new(1, 1, 1).unwrap();
        let mk = |id: CorticalID, name: &str, kind: CorticalAreaType| {
            CorticalArea::new(id, 0, name.to_string(), dims, (0, 0, 0).into(), kind).unwrap()
        };
        let src_id = CorticalID::try_from_bytes(b"crwdsrc1").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"crwddst1").unwrap();
        let driver_id = CorticalID::modulator_driver(0);
        let lif = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
        let mut src = mk(src_id, "rwd-src", lif);
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_id.as_base_64(): [{
                    "morphology_id": "projector",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": true,
                    "plasticity_mode": "rstdp",
                    "plasticity_window": 3,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "eligibility_decay_bursts": 5,
                    "synaptic_delay_bursts": 1,
                    "modulators": [modulator_id],
                }]
            }),
        );
        let dst = mk(dst_id, "rwd-dst", lif);
        let driver = mk(driver_id, "rwd-drive", CorticalAreaType::Modulator);
        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert(
            modulator_id.to_string(),
            feagi_evolutionary::ModulatorInstance {
                kind: ModulatorKind::Reward,
                magnitude_percent: 100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                driver_cortical_id: driver_id,

                recency_window_bursts: None,
            },
        );
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "reward-rstdp".to_string(),
                genome_title: "reward-rstdp".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src), (dst_id, dst), (driver_id, driver)]),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators,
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
        (genome, src_id, dst_id, driver_id)
    }

    /// The reward-modulated genome with an all-to-all plastic mapping from an `n_src`-neuron
    /// area to an `n_dst`-neuron area (`n_src * n_dst` plastic edges).
    #[cfg(feature = "connectome-io")]
    fn plastic_all_to_all_genome(
        n_src: u32,
        n_dst: u32,
    ) -> (feagi_evolutionary::RuntimeGenome, CorticalID, CorticalID) {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let (mut genome, src_id, dst_id, _) = reward_modulated_rstdp_genome("joy");
        let lif = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
        let mut src = CorticalArea::new(
            src_id,
            0,
            "a2a-src".to_string(),
            CorticalAreaDimensions::new(n_src, 1, 1).unwrap(),
            (0, 0, 0).into(),
            lif,
        )
        .unwrap();
        let mut mapping = genome.cortical_areas[&src_id].properties["cortical_mapping_dst"].clone();
        mapping[dst_id.as_base_64()][0]["morphology_id"] = serde_json::json!("a2a_all_pairs");
        src.properties
            .insert("cortical_mapping_dst".to_string(), mapping);
        let dst = CorticalArea::new(
            dst_id,
            0,
            "a2a-dst".to_string(),
            CorticalAreaDimensions::new(n_dst, 1, 1).unwrap(),
            (0, 0, 0).into(),
            lif,
        )
        .unwrap();
        let any = || vec![feagi_evolutionary::PatternElement::Wildcard; 3];
        genome.morphologies.add_morphology(
            "a2a_all_pairs".to_string(),
            feagi_evolutionary::Morphology {
                morphology_type: feagi_evolutionary::MorphologyType::Patterns,
                parameters: feagi_evolutionary::MorphologyParameters::Patterns {
                    patterns: vec![[any(), any()]],
                },
                class: "custom".to_string(),
            },
        );
        genome.cortical_areas.insert(src_id, src);
        genome.cortical_areas.insert(dst_id, dst);
        (genome, src_id, dst_id)
    }

    /// Every valid edge of the mapping as `(source x, target x) -> (weight, count)`, read from
    /// the NPU through the connectome's neuron coordinates.
    #[cfg(feature = "connectome-io")]
    fn plastic_edges_by_coordinate(
        connectome: &Arc<RwLock<ConnectomeManager>>,
        src_id: &CorticalID,
    ) -> HashMap<(u32, u32), (f32, usize)> {
        let manager = connectome.read();
        let x_of = |neuron: u64| manager.get_neuron_coordinates(neuron).0;
        let mut raw: Vec<(u32, u32, f32)> = Vec::new();
        let sources = manager.get_neurons_in_area(src_id);
        {
            let npu = manager.get_npu().expect("npu attached").lock().unwrap();
            for source in sources {
                for (target, weight, _psp, _kind) in npu.get_outgoing_synapses(source as u32) {
                    raw.push((source as u32, target, weight));
                }
            }
        }
        let mut edges: HashMap<(u32, u32), (f32, usize)> = HashMap::new();
        for (source, target, weight) in raw {
            let entry = edges
                .entry((x_of(source as u64), x_of(target as u64)))
                .or_insert((weight, 0));
            entry.1 += 1;
        }
        edges
    }

    /// A lite export of a plastic all-to-all mapping imports with the same synapse count and
    /// weights, and no duplicate edge.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn lite_roundtrip_of_plastic_all_to_all_keeps_weights_and_count() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_neural::types::{NeuronId, SynapticWeight};

        let (n_src, n_dst) = (12u32, 9u32);
        let (genome, src_id, dst_id) = plastic_all_to_all_genome(n_src, n_dst);
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        super::rebuild_connectome_from_genome(&connectome, &genome)?;
        let expected_weight = |sx: u32, tx: u32| ((sx * 7 + tx * 3) % 200 + 1) as f32;
        {
            let manager = connectome.read();
            let sources: Vec<(u32, u32)> = manager
                .get_neurons_in_area(&src_id)
                .into_iter()
                .map(|n| (n as u32, manager.get_neuron_coordinates(n).0))
                .collect();
            let targets: Vec<(u32, u32)> = manager
                .get_neurons_in_area(&dst_id)
                .into_iter()
                .map(|n| (n as u32, manager.get_neuron_coordinates(n).0))
                .collect();
            let mut npu = manager.get_npu().expect("npu attached").lock().unwrap();
            for (source, sx) in &sources {
                for (target, tx) in &targets {
                    assert!(npu.update_synapse_weight(
                        NeuronId(*source),
                        NeuronId(*target),
                        SynapticWeight(expected_weight(*sx, *tx)),
                    ));
                }
            }
        }
        let before = plastic_edges_by_coordinate(&connectome, &src_id);
        let count_before = connectome.read().get_synapse_count();
        assert_eq!(before.len(), (n_src * n_dst) as usize);

        let svc = ConnectomeServiceImpl::new(
            connectome.clone(),
            Arc::new(RwLock::new(Some(genome.clone()))),
        );
        let exported = svc.export_connectome(ConnectomePersistMode::Lite).await?;
        assert_eq!(exported.lite_synapses.len(), (n_src * n_dst) as usize);

        let other = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let other_svc = ConnectomeServiceImpl::new(other.clone(), Arc::new(RwLock::new(None)));
        other_svc.import_connectome(exported).await?;

        let after = plastic_edges_by_coordinate(&other, &src_id);
        assert_eq!(other.read().get_synapse_count(), count_before);
        assert_eq!(after.len(), before.len());
        for ((sx, tx), (weight, count)) in &after {
            assert_eq!(*count, 1, "duplicate edge {sx}->{tx}");
            assert_eq!(*weight, expected_weight(*sx, *tx), "weight of {sx}->{tx}");
            assert_eq!(before[&(*sx, *tx)].0, *weight);
        }
        Ok(())
    }

    /// Scale check: applying a lite overlay of 250k plastic edges must not be quadratic.
    /// Prints the elapsed time (debug test profile unless run with `--release`).
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn lite_overlay_of_250k_plastic_edges_is_fast() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let (genome, _src_id, _dst_id) = plastic_all_to_all_genome(500, 500);
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        super::rebuild_connectome_from_genome(&connectome, &genome)?;
        let svc = ConnectomeServiceImpl::new(
            connectome.clone(),
            Arc::new(RwLock::new(Some(genome.clone()))),
        );
        let exported = svc.export_connectome(ConnectomePersistMode::Lite).await?;
        assert_eq!(exported.lite_synapses.len(), 250_000);

        let other = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        super::rebuild_connectome_from_genome(&other, &genome)?;
        let started = std::time::Instant::now();
        super::apply_lite_synapse_overlay(&other, &exported)?;
        let overlay = started.elapsed();
        println!("lite overlay of 250000 plastic edges: {overlay:?}");
        assert_eq!(other.read().get_synapse_count(), 250_000);
        assert!(
            overlay < std::time::Duration::from_secs(5),
            "overlay took {overlay:?}"
        );
        Ok(())
    }

    /// Develop the reward-modulated genome into a fresh brain and export it in `mode`.
    #[cfg(feature = "connectome-io")]
    async fn export_reward_modulated_brain(
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> ServiceResult<(
        feagi_npu_neural::types::connectome::ConnectomeSnapshot,
        CorticalID,
        CorticalID,
    )> {
        use crate::traits::ConnectomeService;

        let (genome, src_id, dst_id, _) = reward_modulated_rstdp_genome("joy");
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        super::rebuild_connectome_from_genome(&connectome, &genome)?;
        let svc = ConnectomeServiceImpl::new(connectome, Arc::new(RwLock::new(Some(genome))));
        let exported = svc.export_connectome(mode).await?;
        Ok((exported, src_id, dst_id))
    }

    /// Import `snapshot` into a fresh brain and assert the plastic mapping resolves to the
    /// genome's `synaptic.reward` modulator.
    #[cfg(feature = "connectome-io")]
    async fn assert_import_binds_reward_modulator(
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
        src_id: CorticalID,
        dst_id: CorticalID,
    ) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        svc.import_connectome(snapshot).await?;

        // The registry must survive import -> runtime genome -> export, in both persist modes.
        assert!(
            current_genome
                .read()
                .as_ref()
                .expect("import stores a runtime genome")
                .modulators
                .contains("joy"),
            "runtime genome must keep the modulator registry after import"
        );
        for mode in [ConnectomePersistMode::Lite, ConnectomePersistMode::Full] {
            let exported = svc.export_connectome(mode).await?;
            let genome = feagi_evolutionary::load_genome_from_json(
                exported
                    .genome_json
                    .as_deref()
                    .expect("export embeds genome"),
            )
            .expect("exported genome parses");
            assert!(
                genome.modulators.contains("joy"),
                "{mode:?} re-export must carry the modulator registry"
            );
        }

        let manager = connectome.read();
        let src_idx = manager.get_cortical_idx(&src_id).expect("src imported");
        let dst_idx = manager.get_cortical_idx(&dst_id).expect("dst imported");
        let npu = manager.get_npu().expect("npu attached").lock().unwrap();
        let params = npu
            .stdp_mapping_params(src_idx, dst_idx)
            .expect("plastic mapping must be registered after import");
        assert_ne!(
            params.modulation_group, 0,
            "mapping must resolve to a synaptic modulation group after import"
        );
        assert_eq!(
            npu.modulation_group_instance_ids(params.modulation_group),
            vec!["joy".to_string()],
            "modulation group must resolve to the genome's reward modulator"
        );
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn lite_connectome_roundtrip_binds_reward_modulator_to_plastic_mapping(
    ) -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let (exported, src_id, dst_id) =
            export_reward_modulated_brain(ConnectomePersistMode::Lite).await?;
        assert_eq!(exported.persist_mode, ConnectomePersistMode::Lite);
        assert_import_binds_reward_modulator(exported, src_id, dst_id).await
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn full_connectome_roundtrip_binds_reward_modulator_to_plastic_mapping(
    ) -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;

        let (exported, src_id, dst_id) =
            export_reward_modulated_brain(ConnectomePersistMode::Full).await?;
        assert_eq!(exported.persist_mode, ConnectomePersistMode::Full);
        assert_import_binds_reward_modulator(exported, src_id, dst_id).await
    }

    /// Learning-freeze switches are brain-instance state: both persist modes save and restore
    /// them, the genome never carries them, a genome rebuild empties them, and deleting an
    /// area drops its entries so a recreated area starts unfrozen.
    #[cfg(feature = "connectome-io")]
    async fn assert_learning_freeze_roundtrip(
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;

        let (genome, src_id, dst_id, _) = reward_modulated_rstdp_genome("joy");
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        super::rebuild_connectome_from_genome(&connectome, &genome)?;
        let svc = ConnectomeServiceImpl::new(
            connectome.clone(),
            Arc::new(RwLock::new(Some(genome.clone()))),
        );
        let (src_b64, dst_b64) = (src_id.as_base_64(), dst_id.as_base_64());
        svc.set_mapping_plasticity_frozen(&src_b64, &dst_b64, true)
            .await?;
        // A switch on a non-memory area is refused by the service ...
        assert!(svc
            .set_memory_area_learning_frozen(&dst_b64, true)
            .await
            .is_err());
        // ... so the area half of the snapshot is exercised with the NPU switch directly.
        let dst_idx = connectome.read().get_cortical_idx(&dst_id).unwrap();
        connectome
            .read()
            .get_npu()
            .unwrap()
            .lock()
            .unwrap()
            .set_area_learning_frozen(dst_idx, true);
        let before = svc.learning_frozen_state().await?;
        assert_eq!(before.mappings, vec![(src_b64.clone(), dst_b64.clone())]);
        assert_eq!(before.memory_areas, vec![dst_b64.clone()]);

        let exported = svc.export_connectome(mode).await?;
        assert_eq!(exported.learning_frozen_memory_areas, before.memory_areas);
        assert_eq!(exported.learning_frozen_mappings, before.mappings);
        assert!(
            !exported
                .genome_json
                .as_deref()
                .expect("export embeds genome")
                .contains("plasticity_frozen"),
            "the genome never carries the freeze"
        );

        let other = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let other_svc = ConnectomeServiceImpl::new(other.clone(), Arc::new(RwLock::new(None)));
        assert_eq!(other_svc.learning_frozen_state().await?, Default::default());
        other_svc.import_connectome(exported).await?;
        assert_eq!(other_svc.learning_frozen_state().await?, before);

        // A genome rebuild starts every switch off.
        super::rebuild_connectome_from_genome(&other, &genome)?;
        assert_eq!(other_svc.learning_frozen_state().await?, Default::default());

        // Delete + recreate: the area's entries are gone and the new area is not frozen.
        super::rebuild_connectome_from_genome(&connectome, &genome)?;
        svc.set_mapping_plasticity_frozen(&src_b64, &dst_b64, true)
            .await?;
        connectome
            .read()
            .get_npu()
            .unwrap()
            .lock()
            .unwrap()
            .set_area_learning_frozen(dst_idx, true);
        connectome.write().remove_cortical_area(&dst_id).ok();
        assert_eq!(svc.learning_frozen_state().await?, Default::default());
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn learning_freeze_switches_roundtrip_in_full_snapshots() -> ServiceResult<()> {
        assert_learning_freeze_roundtrip(
            feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
        )
        .await
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn learning_freeze_switches_roundtrip_in_lite_snapshots() -> ServiceResult<()> {
        assert_learning_freeze_roundtrip(
            feagi_npu_neural::types::connectome::ConnectomePersistMode::Lite,
        )
        .await
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_full_syncs_modulator_subscriptions_to_npu() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let area_id = CorticalID::try_from_bytes(b"cmodim01").unwrap();
        let mut area = CorticalArea::new(
            area_id,
            7,
            "mod-area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        area.properties
            .insert("modulators".to_string(), serde_json::json!(["mod_a"]));
        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(area_id, area);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "mod-import".to_string(),
                genome_title: "mod-import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome);

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        let manager = connectome.read();
        let idx = manager.get_cortical_idx(&area_id).expect("area imported");
        let npu = manager.get_npu().expect("npu attached").lock().unwrap();
        assert_eq!(
            npu.modulator_area_subscriptions(idx),
            vec!["mod_a".to_string()],
            "full import must push genome modulator subscriptions into the NPU"
        );
        Ok(())
    }

    /// A full snapshot apply resets the NPU's propagation engine. The per-area flags it holds
    /// must come back from the restored areas, or an area with uniform PSP has its PSP divided
    /// across its outgoing synapses after a restart.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_full_restores_per_area_psp_flags_in_the_npu() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let make = |bytes: &[u8; 8], idx: u32, uniform: bool| {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            let mut area = CorticalArea::new(
                id,
                idx,
                "flags".to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            area.properties.insert(
                "psp_uniform_distribution".to_string(),
                serde_json::json!(uniform),
            );
            area.properties
                .insert("mp_driven_psp".to_string(), serde_json::json!(true));
            (id, area)
        };
        let (uniform_id, uniform_area) = make(b"cpspun01", 7, true);
        let (divided_id, divided_area) = make(b"cpspdv01", 8, false);
        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(uniform_id, uniform_area);
        cortical_areas.insert(divided_id, divided_area);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "psp-flags".to_string(),
                genome_title: "psp-flags".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        let manager = connectome.read();
        let npu = manager.get_npu().expect("npu attached").lock().unwrap();
        assert!(
            npu.get_psp_uniform_distribution_for_cortical(&uniform_id),
            "an area with uniform PSP keeps it after a full import"
        );
        assert!(!npu.get_psp_uniform_distribution_for_cortical(&divided_id));
        Ok(())
    }

    /// One area per type, each with the PSP uniformity property absent, true or false.
    #[cfg(feature = "connectome-io")]
    fn psp_roundtrip_areas(
        variant: Option<bool>,
    ) -> Vec<feagi_structures::genomic::cortical_area::CorticalArea> {
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            CustomCorticalType, IOCorticalAreaConfigurationFlag, MemoryCorticalType,
        };
        let specs: Vec<(CorticalID, u32, CorticalAreaType)> = vec![
            (
                CorticalID::try_from_bytes(b"cpsprt01").unwrap(),
                10,
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            ),
            (
                CorticalID::try_from_bytes(b"mpsprt01").unwrap(),
                11,
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
            ),
            (
                CoreCorticalType::Power.to_cortical_id(),
                1,
                CorticalAreaType::Core(CoreCorticalType::Power),
            ),
            (
                CorticalID::try_from_bytes(b"ipsx\0\0\x01\0").unwrap(),
                12,
                CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
            ),
        ];
        specs
            .into_iter()
            .map(|(id, idx, ty)| {
                let mut area = CorticalArea::new(
                    id,
                    idx,
                    "psp-roundtrip".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    ty,
                )
                .unwrap();
                if let Some(v) = variant {
                    area.properties.insert(
                        feagi_structures::genomic::cortical_area::PSP_UNIFORM_DISTRIBUTION_KEY
                            .to_string(),
                        serde_json::json!(v),
                    );
                }
                area
            })
            .collect()
    }

    /// Export a genome holding `areas`, import it as a connectome snapshot in `mode`, and
    /// return one line per area whose effective PSP uniformity changed (property or NPU flag).
    #[cfg(feature = "connectome-io")]
    async fn psp_roundtrip_mismatches(
        areas: Vec<feagi_structures::genomic::cortical_area::CorticalArea>,
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> Vec<String> {
        use crate::traits::ConnectomeService;
        use feagi_brain_development::models::CorticalAreaExt;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        let expected: Vec<_> = areas
            .iter()
            .map(|a| (a.cortical_id, a.cortical_type, a.psp_uniform_distribution()))
            .collect();
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "psp-roundtrip".to_string(),
                genome_title: "psp-roundtrip".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: areas.into_iter().map(|a| (a.cortical_id, a)).collect(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();
        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata {
                tags: ahash::AHashMap::from_iter([(
                    feagi_npu_neural::types::connectome::LITE_EDGE_ENCODING_TAG.to_string(),
                    feagi_npu_neural::types::connectome::LITE_EDGE_ENCODING_SEMANTIC_V1.to_string(),
                )]),
                ..ConnectomeMetadata::default()
            },
            persist_mode: mode,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await.expect("import");

        let manager = connectome.read();
        let npu = manager.get_npu().expect("npu attached").lock().unwrap();
        let mut bad = Vec::new();
        for (id, ty, want) in expected {
            let area = manager.get_cortical_area(&id).expect("area imported");
            let stored = area.psp_uniform_distribution();
            let flag = npu.get_psp_uniform_distribution_for_cortical(&id);
            if stored != want || flag != want {
                bad.push(format!(
                    "{ty:?}: want {want}, property {stored}, npu {flag}"
                ));
            }
        }
        bad
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_full_keeps_effective_psp_uniformity_per_area_type() {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        let _g = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let mut all = Vec::new();
        for variant in [None, Some(true), Some(false)] {
            for line in
                psp_roundtrip_mismatches(psp_roundtrip_areas(variant), ConnectomePersistMode::Full)
                    .await
            {
                all.push(format!("variant {variant:?} {line}"));
            }
        }
        assert!(
            all.is_empty(),
            "full import changed PSP uniformity: {all:#?}"
        );
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_lite_keeps_effective_psp_uniformity_per_area_type() {
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        let _g = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let mut all = Vec::new();
        for variant in [None, Some(true), Some(false)] {
            for line in
                psp_roundtrip_mismatches(psp_roundtrip_areas(variant), ConnectomePersistMode::Lite)
                    .await
            {
                all.push(format!("variant {variant:?} {line}"));
            }
        }
        assert!(
            all.is_empty(),
            "lite import changed PSP uniformity: {all:#?}"
        );
    }

    /// After a full import the NPU holds the snapshot's neurons and synapses, not the
    /// ones the genome rebuild created, so the health-facing totals and the manager's
    /// cached totals must be set from the NPU. Memory neurons are held outside the NPU and
    /// counted separately, so total = regular + memory.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_full_sets_totals_from_the_restored_npu() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_state_manager::StateManager;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let area_id = CorticalID::try_from_bytes(b"ctotal01").unwrap();
        let make_area = || {
            CorticalArea::new(
                area_id,
                7,
                "totals".to_string(),
                CorticalAreaDimensions::new(2, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };

        // Donor brain: the same area with its two neurons joined by one synapse. The genome
        // rebuild on the importing side creates the neurons but no synapse.
        let mut donor = connectome_manager_for_import_tests();
        donor.add_cortical_area(make_area()).unwrap();
        let n0 = donor
            .add_neuron(
                &area_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        let n1 = donor
            .add_neuron(
                &area_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        donor.create_synapse(n0, n1, 128.0, 64.0, 0).unwrap();
        let donor_svc =
            ConnectomeServiceImpl::new(Arc::new(RwLock::new(donor)), Arc::new(RwLock::new(None)));
        let mut snapshot = donor_svc
            .export_connectome(feagi_npu_neural::types::connectome::ConnectomePersistMode::Full)
            .await?;
        assert_eq!(snapshot.synapses.count, 1);

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(area_id, make_area());
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "totals-import".to_string(),
                genome_title: "totals-import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        snapshot.genome_json = Some(feagi_evolutionary::save_genome_to_json(&genome).unwrap());

        // Building the donor moved the process-wide totals; start the import from zero so
        // only the import decides what they read afterwards.
        {
            let state = StateManager::instance();
            let state = state.read();
            let core = state.get_core_state();
            core.set_neuron_count(0);
            core.set_regular_neuron_count(0);
            core.set_memory_neuron_count(0);
            core.set_synapse_count(0);
        }

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
        svc.import_connectome(snapshot).await?;

        let manager = connectome.read();
        let (npu_neurons, npu_synapses) = {
            let npu = manager.get_npu().expect("npu attached").lock().unwrap();
            (npu.get_neuron_count(), npu.get_synapse_count())
        };
        assert_eq!(npu_synapses, 1, "the snapshot's synapse is in the NPU");
        assert_eq!(manager.get_neuron_count(), npu_neurons);
        assert_eq!(manager.get_synapse_count(), npu_synapses);

        let state = StateManager::instance();
        let state = state.read();
        let core = state.get_core_state();
        assert_eq!(core.get_synapse_count() as usize, npu_synapses);
        assert_eq!(core.get_regular_neuron_count() as usize, npu_neurons);
        assert_eq!(
            core.get_neuron_count(),
            core.get_regular_neuron_count() + core.get_memory_neuron_count(),
            "total neurons = regular + memory"
        );
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_full_connectome_without_genome_json_stores_a_runtime_genome(
    ) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let area_id = CorticalID::try_from_bytes(b"cnogen01").unwrap();
        let area = CorticalArea::new(
            area_id,
            7,
            "live-area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut manager = connectome_manager_for_import_tests();
        manager.add_cortical_area(area).unwrap();
        let connectome = Arc::new(RwLock::new(manager));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome, current_genome.clone());

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        let guard = current_genome.read();
        let genome = guard
            .as_ref()
            .expect("connectome import must leave a RuntimeGenome so save/export works");
        assert!(genome.cortical_areas.contains_key(&area_id));
        assert!(feagi_evolutionary::save_genome_to_json(genome).is_ok());
        Ok(())
    }

    #[tokio::test]
    async fn import_connectome_lite_rebuilds_from_genome_json() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"clite001").unwrap();
        let src = CorticalArea::new(
            src_id,
            7,
            "lite-src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "lite-import".to_string(),
                genome_title: "lite-import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let mut svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        let genome_load_counter = Arc::new(RwLock::new(0));
        let genome_load_timestamp = Arc::new(RwLock::new(None));
        svc.set_genome_load_signals(genome_load_counter.clone(), genome_load_timestamp.clone());

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Lite,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        }
        .to_lite_snapshot();

        svc.import_connectome(snapshot).await?;

        {
            let manager = connectome.read();
            assert!(
                manager.get_cortical_area(&src_id).is_some(),
                "lite import should reconstruct cortical area from genome"
            );
        }
        {
            let genome_guard = current_genome.read();
            let stored = genome_guard.as_ref().expect("genome restored");
            assert!(stored.cortical_areas.contains_key(&src_id));
        }
        assert_eq!(*genome_load_counter.read(), 1);
        assert!(genome_load_timestamp.read().is_some());
        Ok(())
    }

    /// A connectome snapshot (what a saved experiment restores at startup) ends with a
    /// running genome, so health_check must report it as loaded with a known validity.
    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_marks_genome_loaded_and_validity_known() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_state_manager::{GenomeState, StateManager};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        let src_id = CorticalID::try_from_bytes(b"cgstat01").unwrap();
        let src = CorticalArea::new(
            src_id,
            7,
            "genome-state-src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "genome-state-import".to_string(),
                genome_title: "genome-state-import".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));

        let state = StateManager::instance();
        {
            let state = state.read();
            state.set_genome_state(GenomeState::Missing);
            state.get_core_state().set_genome_validity(None);
        }

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Lite,
            genome_json: Some(genome_json),
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        }
        .to_lite_snapshot();

        svc.import_connectome(snapshot).await?;

        let state = state.read();
        assert_eq!(state.get_genome_state(), GenomeState::Loaded);
        assert_eq!(state.get_core_state().get_genome_validity(), Some(true));
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[tokio::test]
    async fn import_connectome_restores_memory_twin_index_from_replay() -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"csrcim02").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmemim02").unwrap();
        let twin_id = CorticalID::try_from_bytes(b"ctwinim2").unwrap();

        let mut src = CorticalArea::new(
            src_id,
            7,
            "src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            8,
            "memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }]
            }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            9,
            "src_twin".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (2, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src);
        cortical_areas.insert(mem_id, mem);
        cortical_areas.insert(twin_id, twin);
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "import-twin".to_string(),
                genome_title: "import-twin".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas,
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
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
        let genome_json = feagi_evolutionary::save_genome_to_json(&genome).unwrap();

        let connectome = Arc::new(RwLock::new(connectome_manager_for_import_tests()));
        let current_genome = Arc::new(RwLock::new(None));
        let mut svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome.clone());
        let genome_load_counter = Arc::new(RwLock::new(0));
        let genome_load_timestamp = Arc::new(RwLock::new(None));
        svc.set_genome_load_signals(genome_load_counter, genome_load_timestamp);

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: Some(genome_json),
            memory_area_ids: vec![mem_id.as_base_64()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: vec![(src_id.as_base_64(), mem_id.as_base_64())],
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        svc.import_connectome(snapshot).await?;

        {
            let manager = connectome.read();
            let diagnostic = manager
                .diagnose_memory_twin_for_mapping(&src_id, &mem_id)
                .map_err(|error| crate::types::ServiceError::Backend(error.to_string()))?;
            let mem_area = manager
                .get_cortical_area(&mem_id)
                .expect("memory area imported");
            let twin_map = mem_area
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object());
            assert_eq!(
                twin_map
                    .and_then(|map| map.get(&src_id.as_base_64()))
                    .and_then(|value| value.as_str()),
                Some(twin_id.as_base_64().as_str()),
                "import must restore memory_twin_areas from the existing twin (diagnostic={:?})",
                diagnostic
            );
            assert!(
                diagnostic.twin_present,
                "twin diagnostic must see the restored index (diagnostic={:?})",
                diagnostic
            );
        }
        {
            let genome_guard = current_genome.read();
            let stored = genome_guard.as_ref().expect("genome restored");
            let twin_map = stored
                .cortical_areas
                .get(&mem_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .expect("synced genome must include restored twin index");
            assert_eq!(
                twin_map
                    .get(&src_id.as_base_64())
                    .and_then(|value| value.as_str()),
                Some(twin_id.as_base_64().as_str())
            );
        }
        Ok(())
    }

    #[cfg(all(
        feature = "connectome-io",
        feature = "connectome-serialization",
        feature = "plasticity"
    ))]
    #[tokio::test]
    async fn full_connectome_download_reload_preserves_memory_and_plasticity() -> ServiceResult<()>
    {
        use crate::connectome::{load_connectome, save_connectome};
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_neural::types::{NeuronId, SynapseType, SynapticPsp, SynapticWeight};
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, MemoryNeuronDetail, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use tempfile::NamedTempFile;

        let src_id = CorticalID::try_from_bytes(b"cfulsrc1").expect("src id");
        let mem_id = CorticalID::try_from_bytes(b"mfulmem1").expect("mem id");
        let twin_id = CorticalID::try_from_bytes(b"cfultwn1").expect("twin id");
        let dims = CorticalAreaDimensions::new(1, 1, 1).expect("dims");

        let mut src = CorticalArea::new(
            src_id,
            0,
            "full-src".to_string(),
            dims,
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "full-mem".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )?;
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }]
            }),
        );
        mem.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ src_id.as_base_64(): twin_id.as_base_64() }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "full-twin".to_string(),
            dims,
            (2, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );

        let region = BrainRegion::new(
            RegionID::new(),
            "full-memory-region".to_string(),
            RegionType::Undefined,
        )?
        .with_areas([src_id, mem_id, twin_id]);
        let region_id = region.region_id.to_string();

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src.clone());
        cortical_areas.insert(mem_id, mem.clone());
        cortical_areas.insert(twin_id, twin.clone());
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "full-roundtrip".to_string(),
                genome_title: "full-roundtrip".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_id.clone()),
            },
            cortical_areas,
            brain_regions: HashMap::from([(region_id.clone(), region)]),
            classifiers: HashMap::new(),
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

        let source_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "full-roundtrip-source-npu",
        ));
        let source_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            source_npu.clone(),
        )));
        let source_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            source_npu.clone(),
        )));
        let source_current_genome = Arc::new(RwLock::new(Some(genome.clone())));
        let source_service =
            ConnectomeServiceImpl::new(source_connectome.clone(), source_current_genome);

        let (twin_regular_neuron, ltm_id) = {
            let mut manager = source_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(source_exec.clone());
            manager.add_cortical_area(src)?;
            manager.add_cortical_area(mem)?;
            manager.add_cortical_area(twin)?;
            let src_idx = manager.get_cortical_idx(&src_id).expect("src idx");
            let mem_idx = manager.get_cortical_idx(&mem_id).expect("mem idx");
            let src_neuron =
                manager.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)?;
            let mem_regular =
                manager.add_neuron(&mem_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)?;
            let twin_regular = manager.add_neuron(
                &twin_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )?;
            manager.create_synapse(src_neuron, mem_regular, 0.8, 0.9, 0)?;
            let ltm_id = 50_000_000u32;
            {
                let exec = source_exec.lock().expect("source exec lock");
                PlasticityExecutor::register_memory_area(
                    &*exec,
                    mem_idx,
                    "full-mem".to_string(),
                    1,
                    vec![src_idx],
                    None,
                    feagi_npu_plasticity::MemoryMpMode::PatternOnly,
                );
                exec.restore_long_term_memory_neurons(&[MemoryNeuronDetail {
                    neuron_id: ltm_id,
                    cortical_area_idx: mem_idx,
                    pattern_hash: Some(0xF00D),
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 100,
                    lifespan_initial: 20,
                    lifespan_growth_rate: 2.0,
                    creation_burst: 1,
                    last_activation_burst: 2,
                    activation_count: 3,
                    spatial_signature: None,
                    class_channels: Vec::new(),
                    class_channel_weights: Vec::new(),
                    change_record: None,
                    episode_members: Vec::new(),
                }])
                .map_err(crate::types::ServiceError::Backend)?;
            }
            {
                let mut npu = source_npu.lock().expect("source npu lock");
                let _ =
                    npu.remove_synapse(NeuronId(src_neuron as u32), NeuronId(mem_regular as u32));
                npu.add_synapse(
                    NeuronId(src_neuron as u32),
                    NeuronId(mem_regular as u32),
                    SynapticWeight(0.95),
                    SynapticPsp(1.25),
                    SynapseType::Excitatory,
                    SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                    1,
                )?;
                npu.add_synapse(
                    NeuronId(ltm_id),
                    NeuronId(twin_regular as u32),
                    SynapticWeight(662.0),
                    SynapticPsp(500.0),
                    SynapseType::Excitatory,
                    0,
                    1,
                )?;
                npu.register_memory_replay_frames(
                    ltm_id,
                    vec![MemoryReplayFrame {
                        offset: 0,
                        upstream_area_idx: src_idx,
                        coords: vec![(0, 0, 0)],
                        membrane_potentials: Some(vec![0.42]),
                    }],
                );
                npu.rebuild_synapse_index();
            }
            (twin_regular as u32, ltm_id)
        };

        let exported = source_service
            .export_connectome(ConnectomePersistMode::Full)
            .await?;
        assert_eq!(exported.persist_mode, ConnectomePersistMode::Full);
        assert!(!exported.long_term_memory_neurons.is_empty());
        assert!(!exported.long_term_memory_replay_frames.is_empty());
        assert!(exported
            .long_term_memory_neurons
            .iter()
            .any(|n| n.cortical_id.is_some()));

        let temp = NamedTempFile::new().expect("temp file");
        save_connectome(&exported, temp.path())
            .map_err(|e| crate::types::ServiceError::Backend(e.to_string()))?;
        let loaded = load_connectome(temp.path())
            .map_err(|e| crate::types::ServiceError::Backend(e.to_string()))?;
        assert_eq!(loaded.persist_mode, ConnectomePersistMode::Full);

        let target_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "full-roundtrip-target-npu",
        ));
        let target_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            target_npu.clone(),
        )));
        let target_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            target_npu.clone(),
        )));
        {
            let mut manager = target_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(target_exec.clone());
        }
        let target_service =
            ConnectomeServiceImpl::new(target_connectome.clone(), Arc::new(RwLock::new(None)));

        target_service.import_connectome(loaded).await?;

        let target_manager = target_connectome.read();
        assert!(target_manager.get_cortical_area(&mem_id).is_some());
        let imported_src_idx = target_manager
            .get_cortical_idx(&src_id)
            .expect("imported src area idx");
        let imported_mem_idx = target_manager
            .get_cortical_idx(&mem_id)
            .expect("imported memory area idx");
        assert_eq!(
            target_manager.get_neuron_cortical_idx_opt(ltm_id as u64),
            Some(imported_mem_idx)
        );
        drop(target_manager);

        let target_npu_guard = target_npu.lock().expect("target npu lock");
        assert!(
            !target_npu_guard.get_outgoing_synapses(ltm_id).is_empty(),
            "LTM synapses must survive full download/reload"
        );
        let replay = target_npu_guard
            .get_memory_replay_frames(ltm_id)
            .expect("LTM replay frames restored");
        assert_eq!(replay[0].upstream_area_idx, imported_src_idx);
        assert!(
            replay[0].coords.contains(&(0, 0, 0)),
            "replay coordinates should be preserved"
        );
        assert!(
            target_npu_guard
                .get_incoming_synapses(twin_regular_neuron)
                .iter()
                .any(|(source, _, _, _)| *source == ltm_id),
            "twin neuron should receive incoming signal from restored LTM neuron"
        );
        Ok(())
    }

    /// Everything a lite round-trip test needs from the learned source brain.
    #[cfg(all(
        feature = "connectome-io",
        feature = "connectome-serialization",
        feature = "plasticity"
    ))]
    struct LiteRoundtripSource {
        exported: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
        src_id: feagi_structures::genomic::cortical_area::CorticalID,
        mem_id: feagi_structures::genomic::cortical_area::CorticalID,
        assoc_mem_id: feagi_structures::genomic::cortical_area::CorticalID,
        twin_id: feagi_structures::genomic::cortical_area::CorticalID,
        first_ltm_id: u32,
        second_ltm_id: u32,
        learned_weight_before_export: f32,
    }

    /// Build the learned source brain and export it as a lite snapshot.
    #[cfg(all(
        feature = "connectome-io",
        feature = "connectome-serialization",
        feature = "plasticity"
    ))]
    async fn build_lite_roundtrip_source() -> ServiceResult<LiteRoundtripSource> {
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::fire_structures::{
            FIRE_KIND_EPISODIC_MEMORY, FIRE_KIND_STDP_ELIGIBLE,
        };
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_neural::types::{NeuronId, SynapseType, SynapticPsp, SynapticWeight};
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, MemoryNeuronDetail, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"clitsrc1").expect("src id");
        let mem_id = CorticalID::try_from_bytes(b"mlitmem1").expect("mem id");
        let assoc_mem_id = CorticalID::try_from_bytes(b"mlitasc1").expect("assoc memory id");
        let twin_id = CorticalID::try_from_bytes(b"clittwn1").expect("twin id");
        let dims = CorticalAreaDimensions::new(1, 1, 1).expect("dims");

        let mut src = CorticalArea::new(
            src_id,
            0,
            "lite-src".to_string(),
            dims,
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "lite-mem".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )?;
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }],
                assoc_mem_id.as_base_64(): [{
                    "morphology_id": "associative_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": true,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "plasticity_window": 1,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );
        mem.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ src_id.as_base_64(): twin_id.as_base_64() }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "lite-twin".to_string(),
            dims,
            (2, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );
        let mut assoc_mem = CorticalArea::new(
            assoc_mem_id,
            0,
            "lite-associative-memory".to_string(),
            dims,
            (3, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )?;
        assoc_mem
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        assoc_mem
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        let region = BrainRegion::new(
            RegionID::new(),
            "lite-memory-region".to_string(),
            RegionType::Undefined,
        )?
        .with_areas([src_id, mem_id, twin_id, assoc_mem_id]);
        let region_id = region.region_id.to_string();

        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src.clone());
        cortical_areas.insert(mem_id, mem.clone());
        cortical_areas.insert(twin_id, twin.clone());
        cortical_areas.insert(assoc_mem_id, assoc_mem.clone());
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "lite-roundtrip".to_string(),
                genome_title: "lite-roundtrip".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_id.clone()),
            },
            cortical_areas,
            brain_regions: HashMap::from([(region_id.clone(), region)]),
            classifiers: HashMap::new(),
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
            change_history: vec![serde_json::json!({"change_id": "logged-edit", "after": {}})],
        };

        let source_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "lite-roundtrip-source-npu",
        ));
        let source_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            source_npu.clone(),
        )));
        let source_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            source_npu.clone(),
        )));
        let source_current_genome = Arc::new(RwLock::new(Some(genome.clone())));
        let source_service =
            ConnectomeServiceImpl::new(source_connectome.clone(), source_current_genome);

        let (first_ltm_id, second_ltm_id, learned_weight_before_export) = {
            let mut manager = source_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(source_exec.clone());
            manager.add_cortical_area(src)?;
            manager.add_cortical_area(mem)?;
            manager.add_cortical_area(twin)?;
            manager.add_cortical_area(assoc_mem)?;
            let src_idx = manager.get_cortical_idx(&src_id).expect("src idx");
            let mem_idx = manager.get_cortical_idx(&mem_id).expect("mem idx");
            let assoc_mem_idx = manager
                .get_cortical_idx(&assoc_mem_id)
                .expect("associative memory idx");
            // Leave a deleted runtime-ID slot so this test fails if lite edges
            // are restored by raw neuron ID instead of semantic identity.
            let deleted_src_neuron =
                manager.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)?;
            assert!(
                source_npu
                    .lock()
                    .expect("source npu lock")
                    .delete_neuron(deleted_src_neuron as u32),
                "adversarial source neuron should be deleted"
            );
            let src_neuron =
                manager.add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)?;
            let mem_regular =
                manager.add_neuron(&mem_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)?;
            let twin_regular = manager.add_neuron(
                &twin_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )?;
            manager.create_synapse(src_neuron, mem_regular, 0.7, 0.8, 0)?;
            let first_ltm_id = 50_000_000u32;
            let second_ltm_id = 50_000_001u32;
            {
                let exec = source_exec.lock().expect("source exec lock");
                PlasticityExecutor::register_memory_area(
                    &*exec,
                    mem_idx,
                    "lite-mem".to_string(),
                    1,
                    vec![src_idx],
                    None,
                    feagi_npu_plasticity::MemoryMpMode::PatternOnly,
                );
                exec.restore_long_term_memory_neurons(&[
                    MemoryNeuronDetail {
                        neuron_id: first_ltm_id,
                        cortical_area_idx: mem_idx,
                        pattern_hash: Some(0xBEEF),
                        is_longterm_memory: true,
                        is_active: true,
                        lifespan_current: 120,
                        lifespan_initial: 30,
                        lifespan_growth_rate: 2.5,
                        creation_burst: 3,
                        last_activation_burst: 4,
                        activation_count: 5,
                        spatial_signature: None,
                        class_channels: Vec::new(),
                        class_channel_weights: Vec::new(),
                        change_record: None,
                        episode_members: Vec::new(),
                    },
                    MemoryNeuronDetail {
                        neuron_id: second_ltm_id,
                        cortical_area_idx: assoc_mem_idx,
                        pattern_hash: Some(0xCAFE),
                        is_longterm_memory: true,
                        is_active: true,
                        lifespan_current: 90,
                        lifespan_initial: 30,
                        lifespan_growth_rate: 2.0,
                        creation_burst: 5,
                        last_activation_burst: 6,
                        activation_count: 4,
                        spatial_signature: None,
                        class_channels: Vec::new(),
                        class_channel_weights: Vec::new(),
                        change_record: None,
                        episode_members: Vec::new(),
                    },
                ])
                .map_err(crate::types::ServiceError::Backend)?;
            }
            manager.rebind_npu_runtime_after_connectome_apply()?;
            {
                let mut npu = source_npu.lock().expect("source npu lock");
                let _ =
                    npu.remove_synapse(NeuronId(src_neuron as u32), NeuronId(mem_regular as u32));
                npu.add_synapse(
                    NeuronId(src_neuron as u32),
                    NeuronId(mem_regular as u32),
                    SynapticWeight(0.98),
                    SynapticPsp(1.33),
                    SynapseType::Excitatory,
                    SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                    1,
                )?;
                npu.add_synapse(
                    NeuronId(first_ltm_id),
                    NeuronId(twin_regular as u32),
                    SynapticWeight(700.0),
                    SynapticPsp(500.0),
                    SynapseType::Excitatory,
                    0,
                    1,
                )?;
                npu.register_dynamic_neuron_mapping(first_ltm_id, mem_id);
                npu.register_dynamic_neuron_mapping(second_ltm_id, assoc_mem_id);
                npu.register_memory_replay_frames(
                    first_ltm_id,
                    vec![MemoryReplayFrame {
                        offset: 0,
                        upstream_area_idx: src_idx,
                        coords: vec![(0, 0, 0)],
                        membrane_potentials: Some(vec![0.91]),
                    }],
                );
                npu.rebuild_synapse_index();
                npu.configure_fire_ledger_window(mem_idx, 1)?;
                npu.configure_fire_ledger_window(assoc_mem_idx, 1)?;
                // Synthesis only links memory neurons that fired by episodic encode, so the
                // learning fires use the encode kind; recall below stays STDP-eligible.
                for _ in 0..2 {
                    npu.inject_memory_neuron_to_fcl_with_kind(
                        first_ltm_id,
                        mem_idx,
                        2.0,
                        FIRE_KIND_EPISODIC_MEMORY,
                    );
                    npu.inject_memory_neuron_to_fcl_with_kind(
                        second_ltm_id,
                        assoc_mem_idx,
                        2.0,
                        FIRE_KIND_EPISODIC_MEMORY,
                    );
                    npu.process_burst()?;
                }
                assert!(
                    npu.get_outgoing_synapses(first_ltm_id)
                        .iter()
                        .any(|(target, weight, _, _)| {
                            *target == second_ltm_id && *weight > 1.0
                        }),
                    "test setup invalid: associative-memory learning must create and potentiate the LTM-to-LTM edge before export"
                );
                npu.inject_memory_neuron_to_fcl_with_kind(
                    first_ltm_id,
                    mem_idx,
                    2.0,
                    FIRE_KIND_STDP_ELIGIBLE,
                );
                npu.process_burst()?;
                let source_burst = npu.process_burst()?.burst;
                let source_assoc_activity =
                    npu.get_fire_ledger_dense_window_bitmaps(assoc_mem_idx, source_burst, 1)?;
                assert!(
                    source_assoc_activity
                        .first()
                        .is_some_and(|(_, neurons)| neurons.contains(second_ltm_id)),
                    "test setup invalid: the learned LTM association must activate its target before export"
                );
            }
            let learned_weight_before_export = source_npu
                .lock()
                .expect("source npu lock")
                .get_outgoing_synapses(first_ltm_id)
                .into_iter()
                .find(|(target, _, _, _)| *target == second_ltm_id)
                .map(|(_, weight, _, _)| weight)
                .expect("source LTM association");
            (first_ltm_id, second_ltm_id, learned_weight_before_export)
        };

        let exported = source_service
            .export_connectome(ConnectomePersistMode::Lite)
            .await?;
        assert_eq!(exported.persist_mode, ConnectomePersistMode::Lite);
        assert_eq!(
            exported.neurons.count, 0,
            "lite snapshot should omit neurons"
        );
        assert!(!exported.long_term_memory_neurons.is_empty());
        assert!(!exported.long_term_memory_replay_frames.is_empty());
        assert!(
            exported.synapses.count == 0 && exported.lite_synapses.len() >= 2,
            "lite snapshot should omit raw-ID edges and retain semantic memory/plastic edges"
        );
        let embedded_genome: serde_json::Value = serde_json::from_str(
            exported
                .genome_json
                .as_deref()
                .expect("lite snapshot embeds the genome"),
        )
        .expect("genome json");
        assert!(
            embedded_genome.get("change_history").is_none(),
            "lite snapshot should not embed the genome's change history"
        );

        Ok(LiteRoundtripSource {
            exported,
            src_id,
            mem_id,
            assoc_mem_id,
            twin_id,
            first_ltm_id,
            second_ltm_id,
            learned_weight_before_export,
        })
    }

    /// Episode links (`memory.capture`) of one memory area survive a service export and import,
    /// and come back with the loop's modulation group (lite rows carry no group).
    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    async fn episode_links_round_trip_through_the_service(lite: bool) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::synapse::SYNAPSE_EDGE_SEQUENTIAL_MEMORY;
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, MemoryNeuronDetail, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;

        let src_id = CorticalID::try_from_bytes(b"cepisrc1").expect("src id");
        let mem_id = CorticalID::try_from_bytes(b"mepimem1").expect("mem id");
        let twin_id = CorticalID::try_from_bytes(b"cepitwn1").expect("twin id");
        let dims = CorticalAreaDimensions::new(1, 1, 1).expect("dims");

        let mut src = CorticalArea::new(
            src_id,
            0,
            "epi-src".to_string(),
            dims,
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "epi-mem".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )?;
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }],
                mem_id.as_base_64(): [{
                    "morphology_id": "sequential_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "modulators": ["chain_gate"]
                }]
            }),
        );
        mem.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ src_id.as_base_64(): twin_id.as_base_64() }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "epi-twin".to_string(),
            dims,
            (2, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );

        let region = BrainRegion::new(
            RegionID::new(),
            "epi-memory-region".to_string(),
            RegionType::Undefined,
        )?
        .with_areas([src_id, mem_id, twin_id]);
        let region_id = region.region_id.to_string();
        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src.clone());
        cortical_areas.insert(mem_id, mem.clone());
        cortical_areas.insert(twin_id, twin.clone());
        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert(
            "chain_gate".to_string(),
            feagi_evolutionary::ModulatorInstance {
                kind: ModulatorKind::Gate,
                magnitude_percent: 100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                // An existing area adopted as the gate's driver.
                driver_cortical_id: src_id,

                recency_window_bursts: None,
            },
        );
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "episode-roundtrip".to_string(),
                genome_title: "episode-roundtrip".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_id.clone()),
            },
            cortical_areas,
            brain_regions: HashMap::from([(region_id.clone(), region)]),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators,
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

        let source_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "episode-roundtrip-source-npu",
        ));
        let source_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            source_npu.clone(),
        )));
        let source_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            source_npu.clone(),
        )));
        let source_service = ConnectomeServiceImpl::new(
            source_connectome.clone(),
            Arc::new(RwLock::new(Some(genome.clone()))),
        );

        let (first, second, source_group) = {
            let mut manager = source_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(source_exec.clone());
            manager.add_cortical_area(src)?;
            manager.add_cortical_area(mem)?;
            manager.add_cortical_area(twin)?;
            let src_idx = manager.get_cortical_idx(&src_id).expect("src idx");
            let mem_idx = manager.get_cortical_idx(&mem_id).expect("mem idx");
            manager.sync_modulators_from_genome(&genome)?;
            // Registers the loop, and its modulation group, with the NPU.
            manager.regenerate_synapses_for_mapping(&mem_id, &mem_id)?;
            let first = 50_000_000u32;
            let second = 50_000_001u32;
            {
                let exec = source_exec.lock().expect("source exec lock");
                PlasticityExecutor::register_memory_area(
                    &*exec,
                    mem_idx,
                    "epi-mem".to_string(),
                    1,
                    vec![src_idx],
                    None,
                    feagi_npu_plasticity::MemoryMpMode::PatternOnly,
                );
                let detail = |neuron_id: u32, hash: u64| MemoryNeuronDetail {
                    neuron_id,
                    cortical_area_idx: mem_idx,
                    pattern_hash: Some(hash),
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 100,
                    lifespan_initial: 20,
                    lifespan_growth_rate: 2.0,
                    creation_burst: 1,
                    last_activation_burst: 2,
                    activation_count: 3,
                    spatial_signature: None,
                    class_channels: Vec::new(),
                    class_channel_weights: Vec::new(),
                    change_record: None,
                    episode_members: Vec::new(),
                };
                exec.restore_long_term_memory_neurons(&[
                    detail(first, 0xA11),
                    detail(second, 0xB22),
                ])
                .map_err(crate::types::ServiceError::Backend)?;
            }
            manager.rebind_npu_runtime_after_connectome_apply()?;
            let group = {
                let mut npu = source_npu.lock().expect("source npu lock");
                npu.register_dynamic_neuron_mapping(first, mem_id);
                npu.register_dynamic_neuron_mapping(second, mem_id);
                for id in [first, second] {
                    npu.register_memory_replay_frames(
                        id,
                        vec![MemoryReplayFrame {
                            offset: 0,
                            upstream_area_idx: src_idx,
                            coords: vec![(0, 0, 0)],
                            membrane_potentials: Some(vec![0.5]),
                        }],
                    );
                }
                let params = npu
                    .sequential_loop_params(mem_idx)
                    .expect("the loop is registered with the NPU");
                assert_ne!(
                    params.modulation_group, 0,
                    "the loop owns a modulation group"
                );
                assert_eq!(npu.add_sequential_links(mem_idx, &[(first, second)]), 1);
                params.modulation_group
            };
            (first, second, group)
        };

        let exported = source_service
            .export_connectome(if lite {
                ConnectomePersistMode::Lite
            } else {
                ConnectomePersistMode::Full
            })
            .await?;

        let target_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "episode-roundtrip-target-npu",
        ));
        let target_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            target_npu.clone(),
        )));
        let target_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            target_npu.clone(),
        )));
        {
            let mut manager = target_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(target_exec.clone());
        }
        let target_service =
            ConnectomeServiceImpl::new(target_connectome.clone(), Arc::new(RwLock::new(None)));
        target_service.import_connectome(exported).await?;

        let target_mem_idx = target_connectome
            .read()
            .get_cortical_idx(&mem_id)
            .expect("imported memory area");
        let npu = target_npu.lock().expect("target npu lock");
        let params = npu
            .sequential_loop_params(target_mem_idx)
            .expect("the loop is registered again after the import");
        assert_ne!(params.modulation_group, 0);
        let links: Vec<_> = npu
            .get_outgoing_synapses_detailed(first)
            .into_iter()
            .filter(|s| s.4 & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0)
            .collect();
        assert_eq!(
            links.len(),
            1,
            "the episode link survives the round trip ({links:?})"
        );
        assert_eq!(links[0].0, second);
        assert_eq!(
            links[0].5, params.modulation_group,
            "the loop's modulation group is restored on the link"
        );
        assert_eq!(links[0].2, params.psp, "PSP comes from the loop rule");
        println!(
            "j ({}): link {first}->{second} restored, group {} (source group {source_group})",
            if lite { "lite" } else { "full" },
            links[0].5
        );
        Ok(())
    }

    /// An episode neuron (`memory.capture`) and its ordered member list survive a service export
    /// and import (lite or full), and a recall of it starts its chain at its first member.
    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    async fn episode_neuron_round_trip_through_the_service(lite: bool) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, MemoryNeuronDetail, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;

        let src_id = CorticalID::try_from_bytes(b"cepisrc1").expect("src id");
        let mem_id = CorticalID::try_from_bytes(b"mepimem1").expect("mem id");
        let twin_id = CorticalID::try_from_bytes(b"cepitwn1").expect("twin id");
        let dims = CorticalAreaDimensions::new(1, 1, 1).expect("dims");

        let mut src = CorticalArea::new(
            src_id,
            0,
            "epi-src".to_string(),
            dims,
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "epi-mem".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )?;
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }],
                mem_id.as_base_64(): [{
                    "morphology_id": "sequential_memory",
                    "postSynapticCurrent_multiplier": 1
                }]
            }),
        );
        mem.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ src_id.as_base_64(): twin_id.as_base_64() }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "epi-twin".to_string(),
            dims,
            (2, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )?;
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );

        let region = BrainRegion::new(
            RegionID::new(),
            "epi-memory-region".to_string(),
            RegionType::Undefined,
        )?
        .with_areas([src_id, mem_id, twin_id]);
        let region_id = region.region_id.to_string();
        let mut cortical_areas = HashMap::new();
        cortical_areas.insert(src_id, src.clone());
        cortical_areas.insert(mem_id, mem.clone());
        cortical_areas.insert(twin_id, twin.clone());
        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert(
            "chain_gate".to_string(),
            feagi_evolutionary::ModulatorInstance {
                kind: ModulatorKind::Gate,
                magnitude_percent: 100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                // An existing area adopted as the gate's driver.
                driver_cortical_id: src_id,

                recency_window_bursts: None,
            },
        );
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "episode-roundtrip".to_string(),
                genome_title: "episode-roundtrip".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_id.clone()),
            },
            cortical_areas,
            brain_regions: HashMap::from([(region_id.clone(), region)]),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators,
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

        let source_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "episode-roundtrip-source-npu",
        ));
        let source_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            source_npu.clone(),
        )));
        let source_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            source_npu.clone(),
        )));
        let source_service = ConnectomeServiceImpl::new(
            source_connectome.clone(),
            Arc::new(RwLock::new(Some(genome.clone()))),
        );

        let (ids, episode_id) = {
            let mut manager = source_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(source_exec.clone());
            manager.add_cortical_area(src)?;
            manager.add_cortical_area(mem)?;
            manager.add_cortical_area(twin)?;
            let src_idx = manager.get_cortical_idx(&src_id).expect("src idx");
            let mem_idx = manager.get_cortical_idx(&mem_id).expect("mem idx");
            manager.sync_modulators_from_genome(&genome)?;
            // Registers the loop, and its modulation group, with the NPU.
            manager.regenerate_synapses_for_mapping(&mem_id, &mem_id)?;
            let ids = [50_000_000u32, 50_000_001, 50_000_002];
            let episode_id = 50_000_003u32;
            {
                let exec = source_exec.lock().expect("source exec lock");
                PlasticityExecutor::register_memory_area(
                    &*exec,
                    mem_idx,
                    "epi-mem".to_string(),
                    1,
                    vec![src_idx],
                    None,
                    feagi_npu_plasticity::MemoryMpMode::PatternOnly,
                );
                let detail = |neuron_id: u32, hash: u64, members: Vec<u32>| MemoryNeuronDetail {
                    neuron_id,
                    cortical_area_idx: mem_idx,
                    pattern_hash: Some(hash),
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 100,
                    lifespan_initial: 20,
                    lifespan_growth_rate: 2.0,
                    creation_burst: 1,
                    last_activation_burst: 2,
                    activation_count: 3,
                    spatial_signature: None,
                    class_channels: Vec::new(),
                    class_channel_weights: Vec::new(),
                    change_record: None,
                    episode_members: members,
                };
                exec.restore_long_term_memory_neurons(&[
                    detail(ids[0], 0xA11, Vec::new()),
                    detail(ids[1], 0xB22, Vec::new()),
                    detail(ids[2], 0xC33, Vec::new()),
                    detail(
                        episode_id,
                        feagi_npu_plasticity::episode_pattern_hash(&ids),
                        ids.to_vec(),
                    ),
                ])
                .map_err(crate::types::ServiceError::Backend)?;
            }
            manager.rebind_npu_runtime_after_connectome_apply()?;
            {
                let mut npu = source_npu.lock().expect("source npu lock");
                for id in ids.iter().chain([&episode_id]) {
                    npu.register_dynamic_neuron_mapping(*id, mem_id);
                }
                for id in ids {
                    npu.register_memory_replay_frames(
                        id,
                        vec![MemoryReplayFrame {
                            offset: 0,
                            upstream_area_idx: src_idx,
                            coords: vec![(0, 0, 0)],
                            membrane_potentials: Some(vec![0.5]),
                        }],
                    );
                }
                assert!(npu.sequential_loop_params(mem_idx).is_some());
                assert_eq!(
                    npu.add_sequential_links(mem_idx, &[(ids[0], ids[1]), (ids[1], ids[2])]),
                    2
                );
            }
            (ids, episode_id)
        };

        let exported = source_service
            .export_connectome(if lite {
                ConnectomePersistMode::Lite
            } else {
                ConnectomePersistMode::Full
            })
            .await?;
        let row = exported
            .long_term_memory_neurons
            .iter()
            .find(|row| row.neuron_id == episode_id)
            .expect("the episode neuron is exported");
        assert_eq!(
            row.episode_members,
            ids.to_vec(),
            "the member list is exported"
        );

        let target_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "episode-roundtrip-target-npu",
        ));
        let target_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            target_npu.clone(),
        )));
        let target_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            target_npu.clone(),
        )));
        {
            let mut manager = target_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(target_exec.clone());
        }
        let target_service =
            ConnectomeServiceImpl::new(target_connectome.clone(), Arc::new(RwLock::new(None)));
        target_service.import_connectome(exported).await?;

        let target_mem_idx = target_connectome
            .read()
            .get_cortical_idx(&mem_id)
            .expect("imported memory area");
        // The episode neuron and its ordered list are intact.
        let detail = target_exec
            .lock()
            .expect("target exec lock")
            .memory_neuron_detail(episode_id)
            .expect("the episode neuron is restored");
        assert!(detail.is_episode() && detail.is_longterm_memory);
        assert_eq!(detail.episode_members, ids.to_vec());
        let state_detail = target_exec
            .lock()
            .expect("target exec lock")
            .memory_neuron_detail(ids[0])
            .expect("a member is restored");
        assert!(!state_detail.is_episode());

        // A recall of the episode neuron starts its chain at the first member and follows the
        // list: E, then the three members, one burst apart.
        let mut npu = target_npu.lock().expect("target npu lock");
        assert!(npu.sequential_loop_params(target_mem_idx).is_some());
        assert_eq!(
            npu.episode_members_known(),
            vec![(episode_id, ids.to_vec())],
            "the NPU's episode table is rebuilt on load"
        );
        npu.configure_fire_ledger_window(target_mem_idx, 32)?;
        npu.inject_memory_neuron_to_fcl_with_kind(
            episode_id,
            target_mem_idx,
            2.0,
            feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
        );
        let mut order: Vec<(u32, u8)> = Vec::new();
        for _ in 0..8 {
            npu.process_burst()?;
        }
        let frames = npu
            .get_fire_ledger_recent_frames_with_kinds(target_mem_idx, 32)
            .expect("frames with kinds");
        for frame in frames {
            let mut fired: Vec<u32> = frame.fired.iter().collect();
            fired.sort_unstable();
            for id in fired {
                order.push((id, frame.kind_of(id)));
            }
        }
        let chain_kind = feagi_npu_burst_engine::fire_structures::FIRE_KIND_CHAIN_RECALL;
        let expected: Vec<(u32, u8)> = std::iter::once(episode_id)
            .chain(ids)
            .map(|id| (id, chain_kind))
            .collect();
        assert_eq!(order, expected, "E-started replay after the import");
        println!(
            "j ({}): E {episode_id} with {} members restored, E-started replay fired {} neurons in order",
            if lite { "lite" } else { "full" },
            detail.episode_members.len(),
            order.len()
        );
        Ok(())
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[tokio::test]
    async fn episode_neuron_survives_a_lite_export_and_import() -> ServiceResult<()> {
        episode_neuron_round_trip_through_the_service(true).await
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[tokio::test]
    async fn episode_neuron_survives_a_full_export_and_import() -> ServiceResult<()> {
        episode_neuron_round_trip_through_the_service(false).await
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[tokio::test]
    async fn episode_links_survive_a_lite_export_and_import() -> ServiceResult<()> {
        episode_links_round_trip_through_the_service(true).await
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[tokio::test]
    async fn episode_links_survive_a_full_export_and_import() -> ServiceResult<()> {
        episode_links_round_trip_through_the_service(false).await
    }

    #[cfg(all(
        feature = "connectome-io",
        feature = "connectome-serialization",
        feature = "plasticity"
    ))]
    #[tokio::test]
    async fn lite_connectome_roundtrip_preserves_learned_ltm_to_ltm_weight() -> ServiceResult<()> {
        use crate::connectome::{load_connectome, save_connectome};
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::ConnectomePersistMode;
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{
            AsyncPlasticityExecutor, PatternConfig, PatternDetector, PlasticityConfig,
        };
        use feagi_npu_runtime::StdRuntime;
        use tempfile::NamedTempFile;

        let LiteRoundtripSource {
            exported,
            src_id,
            mem_id,
            assoc_mem_id,
            twin_id,
            first_ltm_id,
            second_ltm_id,
            learned_weight_before_export,
        } = build_lite_roundtrip_source().await?;

        let temp = NamedTempFile::new().expect("temp file");
        save_connectome(&exported, temp.path())
            .map_err(|e| crate::types::ServiceError::Backend(e.to_string()))?;
        let loaded = load_connectome(temp.path())
            .map_err(|e| crate::types::ServiceError::Backend(e.to_string()))?;
        assert_eq!(loaded.persist_mode, ConnectomePersistMode::Lite);

        let target_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "lite-roundtrip-target-npu",
        ));
        let target_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            target_npu.clone(),
        )));
        let target_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            target_npu.clone(),
        )));
        {
            let mut manager = target_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(target_exec.clone());
        }
        {
            let exec = target_exec.lock().expect("target plasticity executor");
            PlasticityExecutor::register_memory_area(
                &*exec,
                999,
                "stale-memory-index".to_string(),
                1,
                vec![998],
                None,
                feagi_npu_plasticity::MemoryMpMode::PatternOnly,
            );
        }
        let target_service =
            ConnectomeServiceImpl::new(target_connectome.clone(), Arc::new(RwLock::new(None)));

        target_service.import_connectome(loaded).await?;

        let target_manager = target_connectome.read();
        assert!(target_manager.get_cortical_area(&mem_id).is_some());
        let imported_src_idx = target_manager
            .get_cortical_idx(&src_id)
            .expect("imported src area idx");
        let imported_mem_idx = target_manager
            .get_cortical_idx(&mem_id)
            .expect("imported memory area idx");
        let imported_assoc_mem_idx = target_manager
            .get_cortical_idx(&assoc_mem_id)
            .expect("imported associative memory area idx");
        let registered_memory_indexes = target_exec
            .lock()
            .expect("target plasticity executor")
            .get_service()
            .expect("target plasticity service")
            .registered_memory_area_indexes();
        assert_eq!(
            registered_memory_indexes,
            {
                let mut expected = vec![imported_mem_idx, imported_assoc_mem_idx];
                expected.sort_unstable();
                expected
            },
            "lite import must replace stale cortical-index registrations"
        );
        let imported_src_neuron = target_manager
            .get_neurons_in_area(&src_id)
            .into_iter()
            .next()
            .expect("imported source neuron") as u32;
        let expected_rebuilt_hash = PatternDetector::new(PatternConfig::default())
            .detect_pattern(
                imported_mem_idx,
                &[imported_src_idx],
                1,
                vec![std::collections::HashSet::from([imported_src_neuron])],
                Some(1),
            )
            .expect("rebuilt semantic source pattern")
            .pattern_hash;
        let restored_pattern_hash = target_exec
            .lock()
            .expect("target plasticity executor lock")
            .memory_neuron_detail(first_ltm_id)
            .and_then(|detail| detail.pattern_hash)
            .expect("restored LTM pattern hash");
        assert_eq!(
            restored_pattern_hash, expected_rebuilt_hash,
            "lite import must rehash restored LTM patterns against rebuilt runtime neuron IDs"
        );
        let imported_twin_neuron = target_manager
            .get_neurons_in_area(&twin_id)
            .into_iter()
            .next()
            .expect("imported twin neuron") as u32;
        assert_eq!(
            target_manager.get_neuron_cortical_idx_opt(first_ltm_id as u64),
            Some(imported_mem_idx)
        );
        assert_eq!(
            target_manager.get_neuron_cortical_idx_opt(second_ltm_id as u64),
            Some(imported_assoc_mem_idx)
        );
        drop(target_manager);

        let target_npu_guard = target_npu.lock().expect("target npu lock");
        assert!(
            !target_npu_guard
                .get_outgoing_synapses(first_ltm_id)
                .is_empty(),
            "LTM synapses must survive lite download/reload"
        );
        let replay = target_npu_guard
            .get_memory_replay_frames(first_ltm_id)
            .expect("LTM replay frames restored in lite path");
        assert_eq!(replay[0].upstream_area_idx, imported_src_idx);
        assert!(
            replay[0].coords.contains(&(0, 0, 0)),
            "replay coordinates should be preserved"
        );
        let restored_source_to_memory: Vec<_> = target_npu_guard
            .get_outgoing_synapses(imported_src_neuron)
            .into_iter()
            .filter(|(target, _, _, _)| {
                target_npu_guard.get_neuron_cortical_area(*target) == Some(imported_mem_idx)
            })
            .collect();
        assert_eq!(
            restored_source_to_memory.len(),
            1,
            "lite import must replace the genome baseline with the exact learned edge set"
        );
        assert!(
            (restored_source_to_memory[0].1 - 0.98).abs() < f32::EPSILON
                && (restored_source_to_memory[0].2 - 1.33).abs() < f32::EPSILON,
            "source neuron should retain learned edge parameters"
        );
        assert!(
            target_npu_guard
                .get_incoming_synapses(imported_twin_neuron)
                .iter()
                .any(|(source, _, _, _)| *source == first_ltm_id),
            "twin neuron should receive incoming signal from restored LTM neuron"
        );
        let restored_ltm_association: Vec<_> = target_npu_guard
            .get_outgoing_synapses(first_ltm_id)
            .into_iter()
            .filter(|(target, _, _, _)| *target == second_ltm_id)
            .collect();
        assert_eq!(
            restored_ltm_association.len(),
            1,
            "lite reload lost the learned synaptic connection between LTM neurons"
        );
        assert!(
            (restored_ltm_association[0].1 - learned_weight_before_export).abs() < f32::EPSILON,
            "lite reload changed the learned LTM-to-LTM weight: expected {}, got {}",
            learned_weight_before_export,
            restored_ltm_association[0].1
        );
        drop(target_npu_guard);

        {
            let mut target_npu_guard = target_npu.lock().expect("target npu lock");
            target_npu_guard.inject_memory_neuron_to_fcl_with_kind(
                first_ltm_id,
                imported_mem_idx,
                2.0,
                FIRE_KIND_STDP_ELIGIBLE,
            );
            target_npu_guard.process_burst()?;
            let restored_burst = target_npu_guard.process_burst()?.burst;
            let restored_assoc_activity = target_npu_guard.get_fire_ledger_dense_window_bitmaps(
                imported_assoc_mem_idx,
                restored_burst,
                1,
            )?;
            assert!(
                restored_assoc_activity
                    .first()
                    .is_some_and(|(_, neurons)| neurons.contains(second_ltm_id)),
                "lite reload preserved the LTM edge data but lost its associative-memory effect: firing LTM neuron {} no longer activates associated LTM neuron {}",
                first_ltm_id,
                second_ltm_id
            );
            target_npu_guard.inject_memory_neuron_to_fcl_with_kind(
                first_ltm_id,
                imported_mem_idx,
                2.0,
                FIRE_KIND_STDP_ELIGIBLE,
            );
            target_npu_guard.inject_memory_neuron_to_fcl_with_kind(
                second_ltm_id,
                imported_assoc_mem_idx,
                2.0,
                FIRE_KIND_STDP_ELIGIBLE,
            );
            target_npu_guard.process_burst()?;
            let weight_after_post_reload_learning = target_npu_guard
                .get_outgoing_synapses(first_ltm_id)
                .into_iter()
                .find(|(target, _, _, _)| *target == second_ltm_id)
                .map(|(_, weight, _, _)| weight)
                .expect("restored LTM association after post-reload learning");
            assert!(
                weight_after_post_reload_learning > learned_weight_before_export,
                "lite reload preserved the stored LTM edge but broke its weight adjustment: expected a value above {}, got {}",
                learned_weight_before_export,
                weight_after_post_reload_learning
            );
        }
        Ok(())
    }

    #[cfg(all(
        feature = "connectome-io",
        feature = "connectome-serialization",
        feature = "plasticity"
    ))]
    #[tokio::test]
    async fn lite_import_skips_ltm_row_that_exceeds_temporal_depth_and_keeps_the_rest(
    ) -> ServiceResult<()> {
        use crate::traits::ConnectomeService;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;

        let LiteRoundtripSource {
            mut exported,
            src_id,
            mem_id,
            assoc_mem_id,
            first_ltm_id,
            second_ltm_id,
            ..
        } = build_lite_roundtrip_source().await?;

        // The memory area has temporal depth 1; an offset-1 frame is what a depth-2 history
        // leaves behind after the depth is lowered.
        let src_b64 = src_id.as_base_64();
        let frames = &mut exported
            .long_term_memory_replay_frames
            .iter_mut()
            .find(|(neuron_id, _)| *neuron_id == first_ltm_id)
            .expect("first LTM frames")
            .1;
        frames.push(SerializableMemoryReplayFrame {
            offset: 1,
            upstream_area_idx: frames[0].upstream_area_idx,
            upstream_cortical_id: Some(src_b64),
            coords: vec![(0, 0, 0)],
            membrane_potentials: None,
        });
        let lite_synapses_before = exported.lite_synapses.len();

        let target_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8)?),
            "lite-skip-target-npu",
        ));
        let target_connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            target_npu.clone(),
        )));
        let target_exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            target_npu.clone(),
        )));
        {
            let mut manager = target_connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(target_exec.clone());
        }
        let target_service =
            ConnectomeServiceImpl::new(target_connectome.clone(), Arc::new(RwLock::new(None)));

        let outcome = target_service.import_connectome(exported).await?;

        assert_eq!(outcome.total_memory_neurons_skipped(), 1);
        assert_eq!(outcome.memory_neurons_skipped.len(), 1);
        assert_eq!(
            outcome.memory_neurons_skipped[0].cortical_id,
            mem_id.as_base_64()
        );
        assert_eq!(
            outcome.memory_neurons_skipped[0]
                .reasons
                .get("replay_offset_exceeds_temporal_depth"),
            Some(&1)
        );
        assert!(outcome.skipped_summary().is_some());

        let exec = target_exec.lock().expect("target plasticity executor");
        assert!(
            exec.memory_neuron_detail(first_ltm_id).is_none(),
            "the skipped row must not become a zombie memory neuron"
        );
        assert!(
            exec.memory_neuron_detail(second_ltm_id).is_some(),
            "other LTM rows load"
        );
        drop(exec);

        let manager = target_connectome.read();
        let src_neuron = manager
            .get_neurons_in_area(&src_id)
            .into_iter()
            .next()
            .expect("source neuron survives") as u32;
        assert_eq!(
            manager.get_neuron_cortical_idx_opt(second_ltm_id as u64),
            manager.get_cortical_idx(&assoc_mem_id)
        );
        drop(manager);
        let npu = target_npu.lock().expect("target npu lock");
        assert!(
            npu.get_outgoing_synapses(first_ltm_id).is_empty(),
            "synapses of the skipped row are absent"
        );
        assert!(npu.get_memory_replay_frames(first_ltm_id).is_none());
        assert_eq!(
            npu.get_outgoing_synapses(src_neuron)
                .into_iter()
                .filter(|(_, w, _, _)| (*w - 0.98).abs() < f32::EPSILON)
                .count(),
            1,
            "learned regular edge is intact"
        );
        assert!(
            lite_synapses_before >= 2,
            "fixture must carry semantic edges for the skipped row to drop"
        );
        Ok(())
    }

    #[test]
    #[cfg(feature = "plasticity")]
    fn raw_pattern_hash_changes_when_runtime_neuron_id_changes() {
        use feagi_npu_plasticity::{PatternConfig, PatternDetector};

        fn single_neuron_pattern_hash(detector: &PatternDetector, neuron_id: u32) -> u64 {
            detector
                .detect_pattern(
                    1,
                    &[1],
                    1,
                    vec![std::collections::HashSet::from([neuron_id])],
                    Some(1),
                )
                .expect("single-neuron pattern")
                .pattern_hash
        }

        let detector = PatternDetector::new(PatternConfig::default());
        let pre_export_neuron_id = 1896;
        let rebuilt_neuron_id = 7;
        let persisted_ltm_hash = single_neuron_pattern_hash(&detector, pre_export_neuron_id);
        let recalled_pattern_hash = single_neuron_pattern_hash(&detector, rebuilt_neuron_id);

        assert_ne!(
            persisted_ltm_hash, recalled_pattern_hash,
            "test precondition failed: runtime neuron ID change {} to {} must require lite-import LTM rehash",
            pre_export_neuron_id, rebuilt_neuron_id
        );
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn remap_snapshot_cortical_indexes_rewrites_neuron_area_ids() -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let area_id = CorticalID::try_from_bytes(b"csrcimap").unwrap();
        let area = CorticalArea::new(
            area_id,
            3,
            "src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut manager = ConnectomeManager::new_for_testing();
        manager.add_cortical_area(area).unwrap();
        let live_idx = manager.get_cortical_idx(&area_id).expect("live idx");
        assert_ne!(live_idx, 99);

        let mut neurons = SerializableNeuronArray::new(1);
        neurons.count = 1;
        neurons.cortical_areas[0] = 99;
        neurons.valid_mask[0] = true;

        let mut cortical_area_names = ahash::AHashMap::new();
        cortical_area_names.insert(99, area_id.as_base_64());

        let mut snapshot = ConnectomeSnapshot {
            version: 1,
            neurons,
            synapses: SerializableSynapseArray::default(),
            cortical_area_names,
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        super::remap_snapshot_cortical_indexes(&manager, &mut snapshot)?;
        assert_eq!(snapshot.neurons.cortical_areas[0], live_idx);
        assert_eq!(
            snapshot.cortical_area_names.get(&live_idx),
            Some(&area_id.as_base_64())
        );
        assert!(!snapshot.cortical_area_names.contains_key(&99));
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn remap_snapshot_cortical_indexes_ignores_ghost_areas_colliding_with_live_indexes(
    ) -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        // Snapshot name registry iteration order is unspecified, so use several
        // live/ghost pairs: an unfixed remap loses a live name for at least one pair
        // with overwhelming probability.
        const PAIRS: usize = 8;
        fn cortical_bytes(prefix: &str, i: usize) -> [u8; 8] {
            let mut out = [0u8; 8];
            out.copy_from_slice(format!("{}{:03}", prefix, i).as_bytes());
            out
        }
        let mut manager = ConnectomeManager::new_for_testing();
        let mut live_ids = Vec::new();
        for i in 0..PAIRS {
            let id = CorticalID::try_from_bytes(&cortical_bytes("clive", i)).unwrap();
            let area = CorticalArea::new(
                id,
                i as u32,
                format!("live{}", i),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            manager.add_cortical_area(area).unwrap();
            live_ids.push(id);
        }

        let mut cortical_area_names = ahash::AHashMap::new();
        let mut live_idxs = Vec::new();
        for (i, id) in live_ids.iter().enumerate() {
            let live_idx = manager.get_cortical_idx(id).expect("live idx");
            let snapshot_idx = 1000 + i as u32;
            assert_ne!(live_idx, snapshot_idx);
            // Live area saved under a different snapshot index.
            cortical_area_names.insert(snapshot_idx, id.as_base_64());
            // Deleted (ghost) area whose snapshot index equals the live index.
            let ghost = CorticalID::try_from_bytes(&cortical_bytes("cghst", i)).unwrap();
            assert!(manager.get_cortical_idx(&ghost).is_none());
            cortical_area_names.insert(live_idx, ghost.as_base_64());
            live_idxs.push(live_idx);
        }

        let mut snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::new(1),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names,
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        super::remap_snapshot_cortical_indexes(&manager, &mut snapshot)?;
        for (id, live_idx) in live_ids.iter().zip(live_idxs.iter()) {
            assert_eq!(
                snapshot.cortical_area_names.get(live_idx),
                Some(&id.as_base_64()),
                "ghost area name must not overwrite live area at index {}",
                live_idx
            );
        }
        assert_eq!(snapshot.cortical_area_names.len(), PAIRS);
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn build_lite_snapshot_keeps_plastic_ltm_and_memory_area_synapses() -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::CorticalID;

        let src = CorticalID::try_from_bytes(b"cltes001").unwrap();
        let dst = CorticalID::try_from_bytes(b"clted001").unwrap();
        let aux = CorticalID::try_from_bytes(b"cltea001").unwrap();

        let mut names = ahash::AHashMap::new();
        names.insert(7, src.as_base_64());
        names.insert(8, dst.as_base_64());
        names.insert(9, aux.as_base_64());

        let mut neurons = SerializableNeuronArray::new(3);
        neurons.count = 3;
        neurons.cortical_areas[0] = 7;
        neurons.cortical_areas[1] = 8;
        neurons.cortical_areas[2] = 9;
        neurons.valid_mask[0] = true;
        neurons.valid_mask[1] = true;
        neurons.valid_mask[2] = true;

        let mut synapses = SerializableSynapseArray::new(3);
        synapses.count = 3;
        synapses.source_neurons = vec![0, 2, 50_000_001];
        synapses.target_neurons = vec![1, 1, 0];
        synapses.weights = vec![0.5, 0.7, 0.9];
        synapses.postsynaptic_potentials = vec![0.0, 0.0, 0.0];
        synapses.types = vec![0, 0, 0];
        synapses.delay_bursts = vec![1, 1, 1];
        synapses.valid_mask = vec![true, true, true];
        synapses.edge_flags = vec![1, 0, 2];
        synapses.eligibility_traces = vec![0.0, 0.0, 0.3];

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons,
            synapses,
            cortical_area_names: names,
            burst_count: 10,
            power_amount: 2.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Full,
            genome_json: Some("{\"version\":\"3.0\"}".to_string()),
            memory_area_ids: vec![dst.as_base_64()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: vec![(src.as_base_64(), dst.as_base_64())],
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: vec![
                feagi_npu_neural::types::connectome::SerializableLongTermMemoryNeuron {
                    neuron_id: 50_000_001,
                    cortical_area_idx: 8,
                    cortical_id: Some(dst.as_base_64()),
                    pattern_hash: Some(1),
                    is_longterm_memory: true,
                    is_active: true,
                    lifespan_current: 10,
                    lifespan_initial: 5,
                    lifespan_growth_rate: 1.0,
                    creation_burst: 1,
                    last_activation_burst: 2,
                    activation_count: 3,
                    spatial_signature: None,
                    class_channels: Vec::new(),
                    class_channel_weights: Vec::new(),
                    change_record: None,
                    episode_members: Vec::new(),
                },
            ],
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        let lite = super::build_lite_snapshot(snapshot)?;
        assert_eq!(lite.persist_mode, ConnectomePersistMode::Lite);
        assert_eq!(lite.neurons.count, 0);
        assert_eq!(lite.synapses.count, 0);
        assert_eq!(lite.lite_synapses.len(), 3);
        assert!(lite.lite_synapses.iter().any(|synapse| {
            matches!(
                synapse.source,
                feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                    ref cortical_id,
                    x: 0,
                    y: 0,
                    z: 0,
                    neuron_index: 0,
                } if cortical_id == &src.as_base_64()
            ) && matches!(
                synapse.target,
                feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                    ref cortical_id,
                    x: 0,
                    y: 0,
                    z: 0,
                    neuron_index: 0,
                } if cortical_id == &dst.as_base_64()
            )
        }));
        Ok(())
    }

    #[test]
    fn build_lite_snapshot_skips_stale_synapse_instead_of_failing() -> ServiceResult<()> {
        // Regression test: a synapse can be marked valid while one of its endpoint
        // neurons was pruned/deactivated in the same tick (neuron and synapse validity
        // are tracked independently). Previously this aborted the entire lite snapshot
        // (and therefore the whole desktop auto-save) with "has no semantic identity".
        // The fix skips only the stale synapse and keeps every other valid edge.
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomePersistMode, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_structures::genomic::cortical_area::CorticalID;

        let src = CorticalID::try_from_bytes(b"cltes002").unwrap();
        let dst = CorticalID::try_from_bytes(b"clted002").unwrap();
        let pruned = CorticalID::try_from_bytes(b"cltep002").unwrap();

        let mut names = ahash::AHashMap::new();
        names.insert(7, src.as_base_64());
        names.insert(8, dst.as_base_64());
        names.insert(9, pruned.as_base_64());

        let mut neurons = SerializableNeuronArray::new(3);
        neurons.count = 3;
        neurons.cortical_areas[0] = 7;
        neurons.cortical_areas[1] = 8;
        neurons.cortical_areas[2] = 9;
        neurons.valid_mask[0] = true;
        neurons.valid_mask[1] = true;
        // Neuron 2 was pruned/deactivated after its synapse was created.
        neurons.valid_mask[2] = false;

        let mut synapses = SerializableSynapseArray::new(2);
        synapses.count = 2;
        // Edge 0: healthy synapse into a memory-area neuron -> must be kept.
        // Edge 1: still marked valid, but its target neuron (2) is now invalid -> skip.
        synapses.source_neurons = vec![0, 0];
        synapses.target_neurons = vec![1, 2];
        synapses.weights = vec![0.5, 0.8];
        synapses.postsynaptic_potentials = vec![0.0, 0.0];
        synapses.types = vec![0, 0];
        synapses.delay_bursts = vec![1, 1];
        synapses.valid_mask = vec![true, true];
        synapses.edge_flags = vec![0, 0];
        synapses.eligibility_traces = vec![0.0, 0.0];

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons,
            synapses,
            cortical_area_names: names,
            burst_count: 10,
            power_amount: 2.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: ConnectomePersistMode::Full,
            genome_json: Some("{\"version\":\"3.0\"}".to_string()),
            memory_area_ids: vec![dst.as_base_64()],
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };

        let lite = super::build_lite_snapshot(snapshot)?;
        assert_eq!(
            lite.lite_synapses.len(),
            1,
            "stale synapse referencing a pruned neuron must be skipped, not error"
        );
        assert!(matches!(
            lite.lite_synapses[0].source,
            feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                ref cortical_id,
                ..
            } if cortical_id == &src.as_base_64()
        ));
        assert!(matches!(
            lite.lite_synapses[0].target,
            feagi_npu_neural::types::connectome::SerializableNeuronReference::Regular {
                ref cortical_id,
                ..
            } if cortical_id == &dst.as_base_64()
        ));
        Ok(())
    }

    #[test]
    fn import_replaces_live_root_when_incoming_root_id_differs() -> ServiceResult<()> {
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};

        let live_root = BrainRegion::new(
            RegionID::new(),
            "live-root".to_string(),
            RegionType::Undefined,
        )
        .unwrap();
        let live_root_id = live_root.region_id.to_string();

        let incoming = BrainRegion::new(
            RegionID::new(),
            "incoming-root".to_string(),
            RegionType::Undefined,
        )
        .unwrap();
        let incoming_id = incoming.region_id.to_string();

        let mut manager = ConnectomeManager::new_for_testing();
        manager.add_brain_region(live_root, None).unwrap();

        let connectome = Arc::new(RwLock::new(manager));
        let current_genome = Arc::new(RwLock::new(None));
        let svc = ConnectomeServiceImpl::new(connectome.clone(), current_genome);

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "incoming".to_string(),
                genome_title: "incoming".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(incoming_id.clone()),
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::from([(incoming_id.clone(), incoming)]),
            classifiers: HashMap::new(),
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

        svc.apply_runtime_genome_to_connectome(&genome)?;

        let manager = connectome.read();
        assert!(
            manager.get_brain_region(&live_root_id).is_none(),
            "stale live root must be replaced"
        );
        assert!(manager.get_brain_region(&incoming_id).is_some());
        assert_eq!(
            manager.get_brain_region_hierarchy().get_root_id(),
            Some(&incoming_id)
        );
        Ok(())
    }

    #[test]
    fn import_applies_io_plate_scope_filter_like_genome_load() -> ServiceResult<()> {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        use feagi_structures::genomic::io_plates::{raw_io_plate_id, IoPlate};

        let id = IOCorticalAreaConfigurationFlag::Boolean.as_io_cortical_id(
            true,
            *b"imp",
            1u16.into(),
            0u8.into(),
        );
        let mut area = CorticalArea::new(
            id,
            0,
            "io".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        area.properties
            .insert("io_plate_id".to_string(), serde_json::json!("p1"));
        let plate = |scope: Option<&str>| IoPlate {
            owner_agent_uuid: uuid::Uuid::now_v7().to_string(),
            label: "a".to_string(),
            anchor: [0, 0, 0],
            reservation_scope: scope.map(str::to_string),
            index_map: Default::default(),
        };
        let build = |scope: Option<&str>| {
            let mut genome =
                feagi_evolutionary::create_genome_with_core_morphologies("g".into(), "g".into());
            genome.cortical_areas.insert(id, area.clone());
            genome.io_plates.insert("p1".to_string(), plate(scope));
            genome
        };
        for (plate_scope, current, kept) in [
            (Some("S"), Some("S"), true),
            (Some("S"), Some("T"), false),
            (None, Some("S"), false),
            (Some("S"), None, false),
        ] {
            let mut manager = ConnectomeManager::new_for_testing();
            manager.set_io_plate_scope(current.map(str::to_string));
            let connectome = Arc::new(RwLock::new(manager));
            let svc = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(None)));
            svc.apply_runtime_genome_to_connectome(&build(plate_scope))?;
            let manager = connectome.read();
            assert_eq!(manager.list_io_plates().len(), usize::from(kept));
            let live = manager.get_cortical_area(&id).expect("area kept");
            assert_eq!(raw_io_plate_id(live).is_some(), kept);
        }
        Ok(())
    }

    /// Build a manager holding one source area mapped into one memory area via
    /// `episodic_memory`, so the memory area has a live upstream index.
    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    fn memory_export_fixture() -> (
        Arc<RwLock<ConnectomeManager>>,
        feagi_structures::genomic::cortical_area::CorticalID,
        feagi_structures::genomic::cortical_area::CorticalID,
    ) {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"csrcexp1").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmemexp1").unwrap();

        let mut src = CorticalArea::new(
            src_id,
            7,
            "src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1
                }]
            }),
        );
        let mut mem = CorticalArea::new(
            mem_id,
            8,
            "memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));

        let mut manager = ConnectomeManager::new_for_testing();
        manager.add_cortical_area(src).unwrap();
        manager.add_cortical_area(mem).unwrap();
        manager.refresh_all_upstream_cortical_areas_from_mappings();

        (Arc::new(RwLock::new(manager)), src_id, mem_id)
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    fn snapshot_with_ltm_neuron(
        cortical_area_idx: u32,
        cortical_id: &str,
        replay_frames: Vec<feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame>,
    ) -> feagi_npu_neural::types::connectome::ConnectomeSnapshot {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableLongTermMemoryNeuron,
            SerializableNeuronArray, SerializableSynapseArray,
        };

        ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: vec![SerializableLongTermMemoryNeuron {
                neuron_id: 50_000_003,
                cortical_area_idx,
                cortical_id: Some(cortical_id.to_string()),
                pattern_hash: Some(42),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 100,
                lifespan_initial: 20,
                lifespan_growth_rate: 3.0,
                creation_burst: 0,
                last_activation_burst: 0,
                activation_count: 1,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            }],
            long_term_memory_replay_frames: if replay_frames.is_empty() {
                Vec::new()
            } else {
                vec![(50_000_003, replay_frames)]
            },
            lite_synapses: Vec::new(),
        }
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_rejects_ltm_neuron_outside_a_memory_area() {
        let (connectome, src_id, _mem_id) = memory_export_fixture();
        let src_idx = connectome
            .read()
            .get_cortical_idx(&src_id)
            .expect("source idx");
        let snapshot = snapshot_with_ltm_neuron(src_idx, &src_id.as_base_64(), Vec::new());

        let err = super::validate_exported_long_term_memory(&connectome, &snapshot, false)
            .expect_err("LTM rows outside a memory area must not be exported");
        let message = format!("{err}");
        assert!(
            message.contains("is not a memory area"),
            "unexpected error: {message}"
        );
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_rejects_ltm_neuron_with_unregistered_cortical_index() {
        let (connectome, _src_id, _mem_id) = memory_export_fixture();
        let snapshot = snapshot_with_ltm_neuron(4_242, "unregistered", Vec::new());

        let err = super::validate_exported_long_term_memory(&connectome, &snapshot, false)
            .expect_err("stale cortical indexes must not be exported");
        let message = format!("{err}");
        assert!(
            message.contains("is not registered"),
            "unexpected error: {message}"
        );
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_rejects_lite_ltm_neuron_without_replay_frames() {
        let (connectome, _src_id, mem_id) = memory_export_fixture();
        let mem_idx = connectome
            .read()
            .get_cortical_idx(&mem_id)
            .expect("memory idx");
        let snapshot = snapshot_with_ltm_neuron(mem_idx, &mem_id.as_base_64(), Vec::new());

        super::validate_exported_long_term_memory(&connectome, &snapshot, false)
            .expect("full export does not rehash, so missing frames are acceptable");
        let err = super::validate_exported_long_term_memory(&connectome, &snapshot, true)
            .expect_err("lite export must carry the frames the import needs to rehash");
        let message = format!("{err}");
        assert!(
            message.contains("no replay frames"),
            "unexpected error: {message}"
        );
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_accepts_lite_ltm_neuron_with_replay_frames() -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame;

        let (connectome, src_id, mem_id) = memory_export_fixture();
        let (src_idx, mem_idx) = {
            let manager = connectome.read();
            (
                manager.get_cortical_idx(&src_id).expect("source idx"),
                manager.get_cortical_idx(&mem_id).expect("memory idx"),
            )
        };
        let snapshot = snapshot_with_ltm_neuron(
            mem_idx,
            &mem_id.as_base_64(),
            vec![SerializableMemoryReplayFrame {
                offset: 0,
                upstream_area_idx: src_idx,
                upstream_cortical_id: Some(src_id.as_base_64()),
                coords: vec![(0, 0, 0)],
                membrane_potentials: None,
            }],
        );

        super::validate_exported_long_term_memory(&connectome, &snapshot, true)
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    fn offset_one_frame_snapshot(
        connectome: &Arc<RwLock<ConnectomeManager>>,
        src_id: &feagi_structures::genomic::cortical_area::CorticalID,
        mem_id: &feagi_structures::genomic::cortical_area::CorticalID,
    ) -> feagi_npu_neural::types::connectome::ConnectomeSnapshot {
        use feagi_npu_neural::types::connectome::SerializableMemoryReplayFrame;

        let (src_idx, mem_idx) = {
            let manager = connectome.read();
            (
                manager.get_cortical_idx(src_id).expect("source idx"),
                manager.get_cortical_idx(mem_id).expect("memory idx"),
            )
        };
        let frame = |offset| SerializableMemoryReplayFrame {
            offset,
            upstream_area_idx: src_idx,
            upstream_cortical_id: Some(src_id.as_base_64()),
            coords: vec![(0, 0, 0)],
            membrane_potentials: None,
        };
        snapshot_with_ltm_neuron(mem_idx, &mem_id.as_base_64(), vec![frame(0), frame(1)])
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_rejects_ltm_neuron_whose_replay_offset_exceeds_temporal_depth() {
        let (connectome, src_id, mem_id) = memory_export_fixture();
        let snapshot = offset_one_frame_snapshot(&connectome, &src_id, &mem_id);

        for require_frames in [false, true] {
            let err =
                super::validate_exported_long_term_memory(&connectome, &snapshot, require_frames)
                    .expect_err("an LTM row deeper than the area's temporal depth is refused");
            assert!(
                format!("{err}").contains("replay offset 1 exceeds temporal depth 1"),
                "unexpected error: {err}"
            );
        }
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn save_side_exclusion_drops_incompatible_row_frames_and_synapses() {
        use feagi_npu_neural::types::connectome::{
            SerializableNeuronReference, SerializableSemanticSynapse,
        };

        let (connectome, src_id, mem_id) = memory_export_fixture();
        let mut snapshot = offset_one_frame_snapshot(&connectome, &src_id, &mem_id);
        let ltm_ref = SerializableNeuronReference::LongTermMemory {
            snapshot_neuron_id: 50_000_003,
            cortical_id: mem_id.as_base_64(),
        };
        let regular_ref = SerializableNeuronReference::Regular {
            cortical_id: src_id.as_base_64(),
            x: 0,
            y: 0,
            z: 0,
            neuron_index: 0,
        };
        snapshot.lite_synapses = vec![
            SerializableSemanticSynapse {
                source: ltm_ref,
                target: regular_ref.clone(),
                weight: 1.0,
                postsynaptic_potential: 1.0,
                synapse_type: 0,
                delay_bursts: 1,
                edge_flags: 0,
                eligibility_trace: 0.0,
            },
            SerializableSemanticSynapse {
                source: regular_ref.clone(),
                target: regular_ref,
                weight: 1.0,
                postsynaptic_potential: 1.0,
                synapse_type: 0,
                delay_bursts: 1,
                edge_flags: 0,
                eligibility_trace: 0.0,
            },
        ];

        let skipped = super::skip_incompatible_long_term_memory_rows(&connectome, &mut snapshot);

        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].count, 1);
        assert_eq!(skipped[0].cortical_id, mem_id.as_base_64());
        assert!(snapshot.long_term_memory_neurons.is_empty());
        assert!(snapshot.long_term_memory_replay_frames.is_empty());
        assert_eq!(
            snapshot.lite_synapses.len(),
            1,
            "only the regular edge stays"
        );
        super::validate_exported_long_term_memory(&connectome, &snapshot, true)
            .expect("after exclusion, save and load agree");
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn export_accepts_lite_memory_to_memory_ltm_without_replay_frames() -> ServiceResult<()> {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"mmemsrc1").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"mmemdst1").unwrap();
        let mut src = CorticalArea::new(
            src_id,
            7,
            "src-memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        src.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1
                }]
            }),
        );
        let mut dst = CorticalArea::new(
            dst_id,
            8,
            "dst-memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        dst.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));

        let mut manager = ConnectomeManager::new_for_testing();
        manager.add_cortical_area(src).unwrap();
        manager.add_cortical_area(dst).unwrap();
        manager.refresh_all_upstream_cortical_areas_from_mappings();
        let connectome = Arc::new(RwLock::new(manager));
        let dst_idx = connectome
            .read()
            .get_cortical_idx(&dst_id)
            .expect("dst idx");
        let snapshot = snapshot_with_ltm_neuron(dst_idx, &dst_id.as_base_64(), Vec::new());

        super::validate_exported_long_term_memory(&connectome, &snapshot, true)
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn stale_replay_upstream_index_resolves_to_the_only_episodic_source() {
        let (connectome, src_id, _mem_id) = memory_export_fixture();
        let src_idx = connectome
            .read()
            .get_cortical_idx(&src_id)
            .expect("source idx");
        let configured = [src_idx];
        let mut id_to_idx = HashMap::new();
        id_to_idx.insert(src_id.as_base_64(), src_idx);

        let resolved =
            super::resolve_replay_upstream_index(14, None, None, &id_to_idx, &configured)
                .expect("a single episodic source accepts a stale replay index");
        assert_eq!(resolved, src_idx);

        let by_id = super::resolve_replay_upstream_index(
            14,
            Some(&src_id.as_base_64()),
            None,
            &id_to_idx,
            &configured,
        )
        .expect("cortical id resolves onto the live source");
        assert_eq!(by_id, src_idx);

        let already_live =
            super::resolve_replay_upstream_index(src_idx, None, None, &id_to_idx, &configured)
                .expect("live index stays put");
        assert_eq!(already_live, src_idx);

        let err = super::resolve_replay_upstream_index(
            14,
            None,
            None,
            &id_to_idx,
            &[src_idx, src_idx + 1],
        )
        .expect_err("multiple sources cannot accept an unknown replay index");
        assert!(format!("{err}").contains("not configured"));
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn restore_ltm_without_executor_is_ok_when_snapshot_has_none() -> ServiceResult<()> {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: Vec::new(),
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        super::restore_long_term_memory_from_snapshot(&connectome, &snapshot).map(|_| ())
    }

    #[cfg(all(feature = "connectome-io", feature = "plasticity"))]
    #[test]
    fn restore_ltm_without_executor_errors_when_snapshot_has_ltm() {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableLongTermMemoryNeuron,
            SerializableNeuronArray, SerializableSynapseArray,
        };

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: vec![SerializableLongTermMemoryNeuron {
                neuron_id: 50_000_000,
                cortical_area_idx: 1,
                cortical_id: None,
                pattern_hash: Some(1),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 100,
                lifespan_initial: 20,
                lifespan_growth_rate: 3.0,
                creation_burst: 0,
                last_activation_burst: 0,
                activation_count: 1,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            }],
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        let err = super::restore_long_term_memory_from_snapshot(&connectome, &snapshot)
            .expect_err("missing executor must fail when LTM is present");
        let msg = format!("{err}");
        assert!(msg.contains("plasticity executor"));
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn attach_and_restore_replay_frames_keep_ltm_drop_stm() -> ServiceResult<()> {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableLongTermMemoryNeuron,
            SerializableNeuronArray, SerializableSynapseArray,
        };
        use feagi_npu_runtime::StdRuntime;
        use std::collections::HashSet;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 32, 32, 8).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "ReplayNPU"));
        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.register_memory_replay_frames(
                50_000_001,
                vec![MemoryReplayFrame {
                    offset: 0,
                    upstream_area_idx: 4,
                    coords: vec![(1, 2, 3)],
                    membrane_potentials: Some(vec![0.55]),
                }],
            );
            npu.register_memory_replay_frames(
                50_000_002,
                vec![MemoryReplayFrame {
                    offset: 2,
                    upstream_area_idx: 4,
                    coords: vec![(9, 9, 9)],
                    membrane_potentials: None,
                }],
            );
        }

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));
        let mut snapshot = ConnectomeSnapshot {
            version: 1,
            neurons: SerializableNeuronArray::default(),
            synapses: SerializableSynapseArray::default(),
            cortical_area_names: Default::default(),
            burst_count: 0,
            power_amount: 1.0,
            fire_ledger_window: 20,
            metadata: ConnectomeMetadata::default(),
            persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
            genome_json: None,
            memory_area_ids: Vec::new(),
            learning_frozen_memory_areas: Vec::new(),
            learning_frozen_mappings: Vec::new(),
            plastic_mappings: Vec::new(),
            brain_region_ids: Vec::new(),
            long_term_memory_neurons: vec![SerializableLongTermMemoryNeuron {
                neuron_id: 50_000_001,
                cortical_area_idx: 1,
                cortical_id: None,
                pattern_hash: Some(11),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 100,
                lifespan_initial: 20,
                lifespan_growth_rate: 3.0,
                creation_burst: 0,
                last_activation_burst: 0,
                activation_count: 1,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            }],
            long_term_memory_replay_frames: Vec::new(),
            lite_synapses: Vec::new(),
        };
        super::attach_long_term_memory_replay_frames(
            &connectome,
            &mut snapshot,
            &HashSet::from([50_000_001]),
        )?;
        assert_eq!(snapshot.long_term_memory_replay_frames.len(), 1);
        assert_eq!(snapshot.long_term_memory_replay_frames[0].0, 50_000_001);
        assert_eq!(
            snapshot.long_term_memory_replay_frames[0].1[0].coords,
            vec![(1, 2, 3)]
        );

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.apply_connectome_snapshot(&snapshot)
                .expect("apply snapshot");
            assert!(npu.get_memory_replay_frames(50_000_001).is_none());
        }
        super::restore_memory_replay_frames_from_snapshot(&connectome, &snapshot)?;
        {
            let npu = dyn_npu.lock().unwrap();
            let frames = npu
                .get_memory_replay_frames(50_000_001)
                .expect("LTM replay frames restored");
            assert_eq!(frames[0].coords, vec![(1, 2, 3)]);
            assert_eq!(frames[0].membrane_potentials.as_deref(), Some(&[0.55][..]));
            assert!(npu.get_memory_replay_frames(50_000_002).is_none());
        }
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn rebind_restores_memory_twins_after_snapshot_apply() -> ServiceResult<()> {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, MemoryCorticalType,
        };

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 32, 32, 8).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TwinRebindNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        let upstream_id = CorticalID::try_from_bytes(b"cstwup01").expect("upstream");
        let memory_id = CorticalID::try_from_bytes(b"mmemrb01").expect("memory");
        let twin_id = CorticalID::try_from_bytes(b"cstwin01").expect("twin");

        let upstream_idx = mgr
            .add_cortical_area(
                CorticalArea::new(
                    upstream_id,
                    0,
                    "upstream".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(
                        feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
                    ),
                )
                .unwrap(),
            )
            .unwrap();
        let memory_idx = mgr
            .add_cortical_area(
                CorticalArea::new(
                    memory_id,
                    0,
                    "memory".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (1, 0, 0).into(),
                    CorticalAreaType::Memory(MemoryCorticalType::Memory),
                )
                .unwrap(),
            )
            .unwrap();
        let twin_idx = mgr
            .add_cortical_area(
                CorticalArea::new(
                    twin_id,
                    0,
                    "twin".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (2, 0, 0).into(),
                    CorticalAreaType::Custom(
                        feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
                    ),
                )
                .unwrap(),
            )
            .unwrap();
        mgr.get_cortical_area_mut(&memory_id)
            .expect("memory area")
            .properties
            .insert(
                "memory_twin_areas".to_string(),
                serde_json::json!({
                    upstream_id.as_base_64(): twin_id.as_base_64()
                }),
            );

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.register_memory_twin_mapping(memory_idx, upstream_idx, twin_idx, 1.25);
            assert!(npu
                .get_memory_twin_mapping(memory_idx, upstream_idx)
                .is_some());
            npu.apply_connectome_snapshot(&ConnectomeSnapshot {
                version: 1,
                neurons: SerializableNeuronArray::default(),
                synapses: SerializableSynapseArray::default(),
                cortical_area_names: Default::default(),
                burst_count: 0,
                power_amount: 1.0,
                fire_ledger_window: 20,
                metadata: ConnectomeMetadata::default(),
                persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
                genome_json: None,
                memory_area_ids: Vec::new(),
                learning_frozen_memory_areas: Vec::new(),
                learning_frozen_mappings: Vec::new(),
                plastic_mappings: Vec::new(),
                brain_region_ids: Vec::new(),
                long_term_memory_neurons: Vec::new(),
                long_term_memory_replay_frames: Vec::new(),
                lite_synapses: Vec::new(),
            })
            .expect("apply snapshot");
            assert!(npu
                .get_memory_twin_mapping(memory_idx, upstream_idx)
                .is_none());
        }

        mgr.rebind_npu_runtime_after_connectome_apply()
            .map_err(|error| crate::types::ServiceError::Backend(error.to_string()))?;
        {
            let npu = dyn_npu.lock().unwrap();
            let (restored_twin, _) = npu
                .get_memory_twin_mapping(memory_idx, upstream_idx)
                .expect("twin mapping restored");
            assert_eq!(restored_twin, twin_idx);
        }
        Ok(())
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn rebind_rebuilds_missing_memory_twin_index_from_replay() -> ServiceResult<()> {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, MemoryCorticalType,
        };

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 32, 32, 8).expect("npu construct");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TwinRebuildNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        let upstream_id = CorticalID::try_from_bytes(b"cstwup02").expect("upstream");
        let memory_id = CorticalID::try_from_bytes(b"mmemrb02").expect("memory");
        let twin_id = CorticalID::try_from_bytes(b"cstwin02").expect("twin");

        let mut upstream = CorticalArea::new(
            upstream_id,
            0,
            "upstream".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        upstream.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                memory_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1
                }]
            }),
        );
        let mut memory = CorticalArea::new(
            memory_id,
            0,
            "memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        memory.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                twin_id.as_base_64(): [{
                    "morphology_id": "memory_replay",
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false
                }]
            }),
        );
        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "twin".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (2, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(upstream_id.as_base_64()),
        );

        let upstream_idx = mgr.add_cortical_area(upstream).unwrap();
        let memory_idx = mgr.add_cortical_area(memory).unwrap();
        let twin_idx = mgr.add_cortical_area(twin).unwrap();

        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.apply_connectome_snapshot(&ConnectomeSnapshot {
                version: 1,
                neurons: SerializableNeuronArray::default(),
                synapses: SerializableSynapseArray::default(),
                cortical_area_names: Default::default(),
                burst_count: 0,
                power_amount: 1.0,
                fire_ledger_window: 20,
                metadata: ConnectomeMetadata::default(),
                persist_mode: feagi_npu_neural::types::connectome::ConnectomePersistMode::Full,
                genome_json: None,
                memory_area_ids: Vec::new(),
                learning_frozen_memory_areas: Vec::new(),
                learning_frozen_mappings: Vec::new(),
                plastic_mappings: Vec::new(),
                brain_region_ids: Vec::new(),
                long_term_memory_neurons: Vec::new(),
                long_term_memory_replay_frames: Vec::new(),
                lite_synapses: Vec::new(),
            })
            .expect("apply snapshot");
            assert!(npu
                .get_memory_twin_mapping(memory_idx, upstream_idx)
                .is_none());
        }

        mgr.rebind_npu_runtime_after_connectome_apply()
            .map_err(|error| crate::types::ServiceError::Backend(error.to_string()))?;
        {
            let npu = dyn_npu.lock().unwrap();
            let (restored_twin, _) = npu
                .get_memory_twin_mapping(memory_idx, upstream_idx)
                .expect("twin mapping rebuilt from replay + memory_twin_of");
            assert_eq!(restored_twin, twin_idx);
        }
        Ok(())
    }
}

#[cfg(test)]
mod raw_io_unit_name_tests {
    use super::{derive_friendly_cortical_name, is_raw_io_unit_placeholder};
    use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
    use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
        FrameChangeHandling, PercentageNeuronPositioning,
    };
    use feagi_structures::genomic::SensoryCorticalUnit;

    #[test]
    fn raw_input_id_label_becomes_template_name() {
        let vision = SensoryCorticalUnit::get_cortical_ids_array_for_vision_with_parameters(
            FrameChangeHandling::Absolute,
            CorticalUnitIndex::from(0u16),
        );
        let vision_id = &vision[0];
        assert!(is_raw_io_unit_placeholder("iimg Unit 0", vision_id));
        assert!(!is_raw_io_unit_placeholder(
            "Simple Vision Unit 0",
            vision_id
        ));
        assert!(!is_raw_io_unit_placeholder("Left camera", vision_id));
        assert_eq!(
            derive_friendly_cortical_name(vision_id).as_deref(),
            Some("Simple Vision Unit 0")
        );

        let misc = SensoryCorticalUnit::get_cortical_ids_array_for_misc_data_with_parameters(
            FrameChangeHandling::Absolute,
            CorticalUnitIndex::from(0u16),
        );
        let misc_id = &misc[0];
        assert!(is_raw_io_unit_placeholder("imis Unit 0", misc_id));
        assert_eq!(
            derive_friendly_cortical_name(misc_id).as_deref(),
            Some("Miscellaneous Input Unit 0")
        );
    }

    #[test]
    fn midi_input_areas_are_titled_like_midi_output() {
        let ids = SensoryCorticalUnit::get_cortical_ids_array_for_midi_input_with_parameters(
            FrameChangeHandling::Absolute,
            PercentageNeuronPositioning::Linear,
            CorticalUnitIndex::from(0u16),
        );
        assert_eq!(
            derive_friendly_cortical_name(&ids[0]).as_deref(),
            Some("MIDI Input (Notes) Unit 0")
        );
        assert_eq!(
            derive_friendly_cortical_name(&ids[1]).as_deref(),
            Some("MIDI Input (Expression) Unit 0")
        );
    }
}

#[cfg(test)]
mod plasticity_in_place_update_tests {
    use super::ConnectomeServiceImpl;
    use crate::traits::ConnectomeService;
    use feagi_brain_development::ConnectomeManager;
    use feagi_npu_burst_engine::backend::CPUBackend;
    use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
    use feagi_npu_neural::types::{NeuronId, SynapticWeight};
    use feagi_npu_runtime::StdRuntime;
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
    };
    use parking_lot::RwLock;
    use std::sync::Arc;

    type Npu = Arc<TracingMutex<DynamicNPU>>;

    /// 2x1x1 source and destination areas (2 neurons each) on a real NPU.
    fn fixture() -> (ConnectomeServiceImpl, Npu, CorticalID, CorticalID, Vec<u64>) {
        let npu: Npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8).unwrap()),
            "plasticity-update-npu",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(npu.clone());
        manager.setup_core_morphologies_for_testing();
        let mk = |bytes: &[u8; 8], name: &str| {
            CorticalArea::new(
                CorticalID::try_from_bytes(bytes).unwrap(),
                0,
                name.to_string(),
                CorticalAreaDimensions::new(2, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };
        let (src, dst) = (mk(b"cplssrc1", "src"), mk(b"cplsdst1", "dst"));
        let (src_id, dst_id) = (src.cortical_id, dst.cortical_id);
        manager.add_cortical_area(src).unwrap();
        manager.add_cortical_area(dst).unwrap();
        let mut srcs = Vec::new();
        for x in 0..2 {
            srcs.push(
                manager
                    .add_neuron(
                        &src_id,
                        x,
                        0,
                        0,
                        1.0,
                        f32::MAX,
                        0.0,
                        0.0,
                        0,
                        0,
                        1.0,
                        0,
                        0,
                        false,
                    )
                    .unwrap(),
            );
            manager
                .add_neuron(
                    &dst_id,
                    x,
                    0,
                    0,
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    0,
                    0,
                    false,
                )
                .unwrap();
        }
        let svc =
            ConnectomeServiceImpl::new(Arc::new(RwLock::new(manager)), Arc::new(RwLock::new(None)));
        (svc, npu, src_id, dst_id, srcs)
    }

    fn rule(morphology: &str, flag: bool, window: u64) -> serde_json::Value {
        serde_json::json!({
            "morphology_id": morphology,
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 25,
            "plasticity_flag": flag,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": window
        })
    }

    /// Sorted (source, target, weight bits) of every synapse leaving `srcs`: bit-exact compare.
    fn weights(npu: &Npu, srcs: &[u64]) -> Vec<(u64, u32, u32)> {
        let npu = npu.lock().unwrap();
        let mut out = Vec::new();
        for s in srcs {
            for (target, weight, _psp, _ty) in npu.get_outgoing_synapses(*s as u32) {
                out.push((*s, target, weight.to_bits()));
            }
        }
        out.sort();
        out
    }

    #[tokio::test]
    async fn plasticity_only_updates_keep_weights_and_morphology_change_rebuilds() {
        let (svc, npu, src_id, dst_id, srcs) = fixture();
        let (s, d) = (src_id.as_base_64(), dst_id.as_base_64());
        let n = svc
            .update_cortical_mapping(s.clone(), d.clone(), vec![rule("projector", true, 10)])
            .await
            .unwrap();
        assert_eq!(n, 2, "projector over 2 neurons");
        let initial = weights(&npu, &srcs);
        assert_eq!(initial.len(), 2);
        assert!(initial.iter().all(|(_, _, w)| f32::from_bits(*w) == 25.0));

        // Learn: give every synapse a distinct weight (0.0 included, as in the live report).
        {
            let mut npu = npu.lock().unwrap();
            for (i, (src, target, _)) in initial.iter().enumerate() {
                assert!(npu.update_synapse_weight(
                    NeuronId(*src as u32),
                    NeuronId(*target),
                    SynapticWeight(i as f32 * 3.5)
                ));
            }
        }
        let learned = weights(&npu, &srcs);
        assert!(learned.iter().any(|(_, _, w)| f32::from_bits(*w) != 25.0));

        let (src_idx, dst_idx) = {
            let m = svc.connectome.read();
            (
                m.get_cortical_idx(&src_id).unwrap(),
                m.get_cortical_idx(&dst_id).unwrap(),
            )
        };

        // (a) flag true -> false: nothing rebuilt, learning registration dropped.
        let n = svc
            .update_cortical_mapping(s.clone(), d.clone(), vec![rule("projector", false, 10)])
            .await
            .unwrap();
        assert_eq!(
            n, 2,
            "in-place update reports the existing synapse count; the unchanged weights below prove nothing was rebuilt"
        );
        assert_eq!(weights(&npu, &srcs), learned);
        assert!(
            !npu.lock()
                .unwrap()
                .unregister_stdp_mapping(src_idx, dst_idx),
            "flag off leaves no STDP registration"
        );

        // (a) flag false -> true (original rules): bit-identical, learning registered again.
        svc.update_cortical_mapping(s.clone(), d.clone(), vec![rule("projector", true, 10)])
            .await
            .unwrap();
        assert_eq!(weights(&npu, &srcs), learned);

        // (b) plasticity parameter only (window): weights kept, registration refreshed.
        svc.update_cortical_mapping(s.clone(), d.clone(), vec![rule("projector", true, 14)])
            .await
            .unwrap();
        assert_eq!(weights(&npu, &srcs), learned);
        assert!(
            npu.lock()
                .unwrap()
                .unregister_stdp_mapping(src_idx, dst_idx),
            "flag on registers STDP for the mapping"
        );

        // (c) morphology change still rebuilds: weights return to the rule's initial value.
        let n = svc
            .update_cortical_mapping(s, d, vec![rule("block_to_block", true, 14)])
            .await
            .unwrap();
        assert_eq!(n, 2, "one_to_one over 2x2 neurons");
        let rebuilt = weights(&npu, &srcs);
        assert_eq!(rebuilt.len(), 2);
        assert_ne!(rebuilt, learned, "rebuild resets learned weights");
        assert!(rebuilt.iter().all(|(_, _, w)| f32::from_bits(*w) == 25.0));
    }

    /// The reply says whether the change was applied in place or the mapping was rebuilt.
    #[tokio::test]
    async fn mapping_update_reports_apply_mode() {
        use crate::types::MappingApplyMode::{InPlace, Rebuilt};
        let (svc, _npu, src_id, dst_id, _srcs) = fixture();
        let (s, d) = (src_id.as_base_64(), dst_id.as_base_64());
        let mode = |rules: Vec<serde_json::Value>| {
            let (svc, s, d) = (&svc, s.clone(), d.clone());
            async move {
                svc.update_cortical_mapping_with_mode(s, d, rules)
                    .await
                    .unwrap()
            }
        };

        // New mapping: synapses are built.
        let first = mode(vec![rule("projector", true, 10)]).await;
        assert_eq!((first.apply_mode, first.synapse_count), (Rebuilt, 2));
        // Plasticity-only change: applied in place.
        let flag_off = mode(vec![rule("projector", false, 10)]).await;
        assert_eq!((flag_off.apply_mode, flag_off.synapse_count), (InPlace, 2));
        // Identical rules: nothing touched.
        assert_eq!(
            mode(vec![rule("projector", false, 10)]).await.apply_mode,
            InPlace
        );
        // Structural change: rebuilt.
        assert_eq!(
            mode(vec![rule("block_to_block", false, 10)])
                .await
                .apply_mode,
            Rebuilt
        );
        // Array-format rule differing from the stored one is never applied in place.
        let array_rule = serde_json::json!(["projector", 1, 25, false, 1, 1, 1, 10]);
        let arr = svc
            .update_cortical_mapping_with_mode(s.clone(), d.clone(), vec![array_rule])
            .await;
        assert_eq!(arr.unwrap().apply_mode, Rebuilt);
        // The trait's count-only method still returns the synapse count.
        let n = svc
            .update_cortical_mapping(s, d, vec![rule("projector", true, 10)])
            .await
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn classifier_rejects_structural_changes() {
        let base = vec![rule("projector", true, 10)];
        let differs = ConnectomeManager::mapping_rules_differ_only_in_plasticity;
        assert!(differs(&base, &[rule("projector", false, 10)]));
        assert!(differs(&base, &[rule("projector", true, 99)]));
        assert!(!differs(&base, &[rule("block_to_block", true, 10)]));
        let mut psc = rule("projector", true, 10);
        psc["postSynapticCurrent_multiplier"] = serde_json::json!(5);
        assert!(!differs(&base, &[psc]));
        let mut scalar = rule("projector", true, 10);
        scalar["morphology_scalar"] = serde_json::json!(2);
        assert!(!differs(&base, &[scalar]));
        assert!(!differs(
            &base,
            &[rule("projector", true, 10), rule("projector", true, 10)]
        ));
        assert!(!differs(&[], &base));
    }
}

/// Lite save and load of long-term memory neurons in change-encoded (`mp_differential` /
/// `mp_ratio`) memory areas. Names are neutral; the brain is built by the tests.
#[cfg(all(test, feature = "connectome-io", feature = "plasticity"))]
mod change_encoded_lite_tests {
    use super::{ConnectomeServiceImpl, ServiceResult};
    use crate::traits::ConnectomeService;
    use feagi_brain_development::ConnectomeManager;
    use feagi_npu_burst_engine::backend::CPUBackend;
    use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
    use feagi_npu_neural::types::connectome::{
        ConnectomePersistMode, ConnectomeSnapshot, SerializableChangeRecord,
    };
    use feagi_npu_plasticity::executor::PlasticityExecutor;
    use feagi_npu_plasticity::mp_change_encoder::{ChangeStep, MpFrame};
    use feagi_npu_plasticity::{
        AsyncPlasticityExecutor, MemoryMpMode, MemoryNeuronDetail, MpChangeEncoding,
        PlasticityConfig,
    };
    use feagi_npu_runtime::StdRuntime;
    use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        MemoryCorticalType,
    };
    use parking_lot::RwLock;
    use std::collections::HashMap;
    use std::sync::Arc;

    const LTM_ID: u32 = 50_000_000;
    const STORED_HASH: u64 = 0xDEAD;
    const UPSTREAM_A: &[u8; 8] = b"cchgupaa";
    const UPSTREAM_B: &[u8; 8] = b"cchgupbb";
    const MEMORY: &[u8; 8] = b"mchgmem1";

    /// One upstream neuron by position, with its MP in each of the three window frames.
    struct Upstream {
        area: usize,
        voxel: (u32, u32, u32),
        ordinal: u32,
        mp: [Option<f32>; 3],
    }

    /// Area A has two neurons in each of two voxels; area B has one. The first voxel of A is
    /// shared by two firing neurons, and B is silent over the first transition (an empty step).
    fn upstream_neurons() -> Vec<Upstream> {
        let n = |area, voxel, ordinal, mp| Upstream {
            area,
            voxel,
            ordinal,
            mp,
        };
        vec![
            n(0, (0, 0, 0), 0, [Some(1.0), Some(3.0), Some(4.0)]),
            n(0, (0, 0, 0), 1, [Some(2.0), Some(1.0), Some(3.0)]),
            n(0, (1, 0, 0), 0, [None, None, None]),
            n(0, (1, 0, 0), 1, [None, Some(1.0), Some(1.0)]),
            n(1, (0, 0, 0), 0, [None, None, Some(5.0)]),
        ]
    }

    fn encoding(mode: &str) -> MpChangeEncoding {
        match mode {
            "mp_differential" => MpChangeEncoding::Differential { quantization: 1.0 },
            _ => MpChangeEncoding::Ratio {
                quantization_percent: 20.0,
            },
        }
    }

    /// The window the detector would encode, for the given neuron ids and area hash order.
    fn window_steps(
        enc: &MpChangeEncoding,
        neurons: &[Upstream],
        id_of: &dyn Fn(&Upstream) -> u32,
        area_order: &[usize],
    ) -> Vec<ChangeStep> {
        let frame = |area: usize, t: usize| -> MpFrame {
            neurons
                .iter()
                .filter(|n| n.area == area)
                .filter_map(|n| n.mp[t].map(|mp| (id_of(n), mp)))
                .collect()
        };
        let mut steps = Vec::new();
        for t in 1..3 {
            for &area in area_order {
                steps.push(enc.encode_step(&frame(area, t - 1), &frame(area, t)));
            }
        }
        steps
    }

    fn genome(mode: &str) -> feagi_evolutionary::RuntimeGenome {
        let dims = |x| CorticalAreaDimensions::new(x, 1, 1).expect("dims");
        let id_a = CorticalID::try_from_bytes(UPSTREAM_A).unwrap();
        let id_b = CorticalID::try_from_bytes(UPSTREAM_B).unwrap();
        let id_m = CorticalID::try_from_bytes(MEMORY).unwrap();
        let feeds_memory = serde_json::json!({
            id_m.as_base_64(): [{
                "morphology_id": "episodic_memory",
                "postSynapticCurrent_multiplier": 1,
                "plasticity_flag": false,
                "synaptic_delay_bursts": 1
            }]
        });
        let upstream = |id, name: &str, x| {
            let mut area = CorticalArea::new(
                id,
                0,
                name.to_string(),
                dims(x),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            area.properties
                .insert("cortical_mapping_dst".to_string(), feeds_memory.clone());
            area
        };
        let mut area_a = upstream(id_a, "upstream-a", 2);
        area_a
            .properties
            .insert("neurons_per_voxel".to_string(), serde_json::json!(2));
        let area_b = upstream(id_b, "upstream-b", 1);
        let mut memory = CorticalArea::new(
            id_m,
            0,
            "change-memory".to_string(),
            dims(1),
            (3, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        memory
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        memory
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(3));
        memory
            .properties
            .insert("mp_change_mode".to_string(), serde_json::json!(mode));
        let region = BrainRegion::new(
            RegionID::new(),
            "change-region".to_string(),
            RegionType::Undefined,
        )
        .unwrap()
        .with_areas([id_a, id_b, id_m]);
        let region_id = region.region_id.to_string();
        feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "change-lite".to_string(),
                genome_title: "change-lite".to_string(),
                genome_description: String::new(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(region_id.clone()),
            },
            cortical_areas: HashMap::from([(id_a, area_a), (id_b, area_b), (id_m, memory)]),
            brain_regions: HashMap::from([(region_id, region)]),
            classifiers: HashMap::new(),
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
        }
    }

    struct Brain {
        service: ConnectomeServiceImpl,
        connectome: Arc<RwLock<ConnectomeManager>>,
        npu: Arc<TracingMutex<DynamicNPU>>,
        exec: Arc<std::sync::Mutex<AsyncPlasticityExecutor>>,
    }

    fn empty_brain(name: &'static str, genome: Option<feagi_evolutionary::RuntimeGenome>) -> Brain {
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(
                RustNPU::new(StdRuntime, CPUBackend::new(), 1024, 2048, 8).expect("npu"),
            ),
            name,
        ));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        let exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            npu.clone(),
        )));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(exec.clone());
        }
        let service = ConnectomeServiceImpl::new(connectome.clone(), Arc::new(RwLock::new(genome)));
        Brain {
            service,
            connectome,
            npu,
            exec,
        }
    }

    /// Live neuron id of an upstream neuron: its rank among the area's neurons at the voxel.
    fn live_id(brain: &Brain, neuron: &Upstream) -> u32 {
        let manager = brain.connectome.read();
        let area = [UPSTREAM_A, UPSTREAM_B][neuron.area];
        let id = CorticalID::try_from_bytes(area).unwrap();
        let mut at_voxel: Vec<u32> = manager
            .get_neurons_in_area(&id)
            .into_iter()
            .filter(|n| manager.get_neuron_coordinates(*n) == neuron.voxel)
            .map(|n| n as u32)
            .collect();
        at_voxel.sort_unstable();
        at_voxel[neuron.ordinal as usize]
    }

    fn live_area_order(brain: &Brain) -> Vec<usize> {
        let manager = brain.connectome.read();
        let idx = |bytes| manager.get_cortical_idx(&CorticalID::try_from_bytes(bytes).unwrap());
        let mut order = vec![(idx(UPSTREAM_A), 0usize), (idx(UPSTREAM_B), 1usize)];
        order.sort();
        order.into_iter().map(|(_, area)| area).collect()
    }

    /// A source brain whose neuron ids differ from any rebuilt brain, holding one long-term
    /// change-encoded neuron. Returns its lite export and the hash of the same window under
    /// the source's own neuron ids.
    async fn lite_export(
        mode: &str,
        with_record: bool,
    ) -> ServiceResult<(ConnectomeSnapshot, u64)> {
        Ok(
            export_source(mode, with_record, ConnectomePersistMode::Lite, |_| {})
                .await?
                .0,
        )
    }

    /// Same source brain as [`lite_export`], exported in `persist` mode. `tamper` edits the
    /// id-form record before it is attached. Also returns the source brain.
    async fn export_source(
        mode: &str,
        with_record: bool,
        persist: ConnectomePersistMode,
        tamper: impl FnOnce(&mut feagi_npu_plasticity::MemoryChangeRecord),
    ) -> ServiceResult<((ConnectomeSnapshot, u64), Brain)> {
        let genome = genome(mode);
        let source = empty_brain("change-lite-source-npu", Some(genome.clone()));
        let neurons = upstream_neurons();
        let enc = encoding(mode);
        let (record_steps, source_hash, a_idx, b_idx, mem_idx) = {
            let mut manager = source.connectome.write();
            let ids: HashMap<&[u8; 8], CorticalID> = [UPSTREAM_A, UPSTREAM_B, MEMORY]
                .into_iter()
                .map(|b| (b, CorticalID::try_from_bytes(b).unwrap()))
                .collect();
            for id in [UPSTREAM_A, UPSTREAM_B, MEMORY] {
                let area = genome.cortical_areas[&ids[id]].clone();
                manager.add_cortical_area(area)?;
            }
            // Dead neurons first: source neuron ids cannot equal the rebuilt ones.
            let mut dead = Vec::new();
            for _ in 0..5 {
                dead.push(manager.add_neuron(
                    &ids[UPSTREAM_B],
                    0,
                    0,
                    0,
                    1.0,
                    0.0,
                    0.1,
                    0.0,
                    0,
                    1,
                    1.0,
                    3,
                    1,
                    false,
                )?);
            }
            {
                let mut npu = source.npu.lock().expect("npu");
                for id in dead {
                    assert!(npu.delete_neuron(id as u32));
                }
            }
            let mut source_ids = Vec::new();
            for neuron in &neurons {
                let area = [UPSTREAM_A, UPSTREAM_B][neuron.area];
                let (x, y, z) = neuron.voxel;
                source_ids.push(manager.add_neuron(
                    &ids[area], x, y, z, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
                )? as u32);
            }
            let id_of = |n: &Upstream| {
                let position = neurons
                    .iter()
                    .position(|other| std::ptr::eq(other, n))
                    .expect("known neuron");
                source_ids[position]
            };
            let a_idx = manager.get_cortical_idx(&ids[UPSTREAM_A]).unwrap();
            let b_idx = manager.get_cortical_idx(&ids[UPSTREAM_B]).unwrap();
            let mem_idx = manager.get_cortical_idx(&ids[MEMORY]).unwrap();
            let order: Vec<usize> = if a_idx < b_idx {
                vec![0, 1]
            } else {
                vec![1, 0]
            };
            let steps = window_steps(&enc, &neurons, &id_of, &order);
            let source_hash = enc.pattern_hash(&steps);
            // The sidecar holds the encoded steps by neuron id, as creation takes them.
            let record_steps: Vec<Vec<Vec<feagi_npu_plasticity::ChangeEntry>>> =
                steps.chunks(2).map(<[_]>::to_vec).collect();
            (record_steps, source_hash, a_idx, b_idx, mem_idx)
        };
        {
            let exec = source.exec.lock().expect("exec");
            PlasticityExecutor::register_memory_area(
                &*exec,
                mem_idx,
                "change-memory".to_string(),
                3,
                vec![a_idx, b_idx],
                None,
                MemoryMpMode::Change(enc),
            );
            let mut upstream = vec![a_idx, b_idx];
            upstream.sort_unstable();
            exec.restore_long_term_memory_neurons(&[MemoryNeuronDetail {
                neuron_id: LTM_ID,
                cortical_area_idx: mem_idx,
                pattern_hash: Some(STORED_HASH),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 120,
                lifespan_initial: 30,
                lifespan_growth_rate: 2.5,
                creation_burst: 3,
                last_activation_burst: 4,
                activation_count: 5,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: with_record.then(|| {
                    let mut record = feagi_npu_plasticity::MemoryChangeRecord {
                        upstream_areas: upstream,
                        steps: record_steps,
                    };
                    tamper(&mut record);
                    record
                }),
                episode_members: Vec::new(),
            }])
            .map_err(crate::types::ServiceError::Backend)?;
        }
        source
            .connectome
            .write()
            .rebind_npu_runtime_after_connectome_apply()?;
        source
            .npu
            .lock()
            .expect("npu")
            .register_dynamic_neuron_mapping(LTM_ID, CorticalID::try_from_bytes(MEMORY).unwrap());
        let exported = source.service.export_connectome(persist).await?;
        Ok(((exported, source_hash), source))
    }

    /// Import into a fresh brain; returns the brain, the outcome, and the neuron's stored hash.
    async fn import(
        snapshot: ConnectomeSnapshot,
    ) -> ServiceResult<(Brain, crate::types::ConnectomeImportOutcome, u64)> {
        let target = empty_brain("change-lite-target-npu", None);
        let outcome = target.service.import_connectome(snapshot).await?;
        let hash = target
            .exec
            .lock()
            .expect("exec")
            .memory_neuron_detail(LTM_ID)
            .expect("the long-term neuron loads")
            .pattern_hash
            .expect("hash");
        Ok((target, outcome, hash))
    }

    /// What the detector would hash for the same window on the rebuilt brain.
    fn detector_hash(brain: &Brain, mode: &str) -> u64 {
        let neurons = upstream_neurons();
        let ids: Vec<u32> = neurons.iter().map(|n| live_id(brain, n)).collect();
        let id_of = |n: &Upstream| {
            ids[neurons
                .iter()
                .position(|other| std::ptr::eq(other, n))
                .unwrap()]
        };
        let enc = encoding(mode);
        enc.pattern_hash(&window_steps(
            &enc,
            &neurons,
            &id_of,
            &live_area_order(brain),
        ))
    }

    fn reverse_upstream_order(record: &mut SerializableChangeRecord) {
        record.upstream_cortical_ids.reverse();
        for step in &mut record.steps {
            step.reverse();
        }
    }

    async fn round_trip(mode: &str) -> ServiceResult<()> {
        let (exported, source_hash) = lite_export(mode, true).await?;
        let row = &exported.long_term_memory_neurons[0];
        let record = row
            .change_record
            .as_ref()
            .expect("export carries the record");
        let a_b64 = CorticalID::try_from_bytes(UPSTREAM_A).unwrap().as_base_64();
        let b_b64 = CorticalID::try_from_bytes(UPSTREAM_B).unwrap().as_base_64();
        assert_eq!(record.steps.len(), 2, "temporal depth 3 gives two steps");
        let mut named = record.upstream_cortical_ids.clone();
        named.sort();
        let mut expected_names = vec![a_b64, b_b64];
        expected_names.sort();
        assert_eq!(named, expected_names);
        assert!(
            exported.long_term_memory_replay_frames.is_empty(),
            "change modes never carry replay frames"
        );
        let voxel_with_two = record
            .steps
            .iter()
            .flatten()
            .flatten()
            .any(|(x, y, z, ordinal, _)| (*x, *y, *z) == (0, 0, 0) && *ordinal == 1);
        assert!(
            voxel_with_two,
            "the second neuron of a shared voxel is kept"
        );
        if mode == "mp_differential" {
            assert!(
                record.steps[0].iter().any(Vec::is_empty),
                "an empty step stays in the record"
            );
        }

        let (target, outcome, hash) = import(exported.clone()).await?;
        let expected = detector_hash(&target, mode);
        assert_ne!(
            expected, source_hash,
            "precondition: rebuilt neuron ids must change the hash"
        );
        assert_ne!(hash, STORED_HASH);
        assert_eq!(hash, expected, "{mode}: rehash equals the detector's hash");
        assert!(outcome.memory_neurons_without_change_record.is_empty());
        assert!(outcome.memory_neurons_skipped.is_empty());
        let restored = target
            .exec
            .lock()
            .expect("exec")
            .memory_neuron_detail(LTM_ID)
            .and_then(|detail| detail.change_record)
            .expect("the record survives the load, so the next save carries it");
        assert!(restored.upstream_areas.windows(2).all(|w| w[0] < w[1]));
        assert!(
            target
                .npu
                .lock()
                .expect("npu")
                .get_memory_replay_frames(LTM_ID)
                .is_none(),
            "no replay frames are registered for a change mode"
        );

        // The upstream areas saved in the opposite index order land on the same hash.
        let mut flipped = exported;
        reverse_upstream_order(
            flipped.long_term_memory_neurons[0]
                .change_record
                .as_mut()
                .unwrap(),
        );
        let (_, _, flipped_hash) = import(flipped).await?;
        assert_eq!(
            flipped_hash, expected,
            "{mode}: saved order must not matter"
        );
        Ok(())
    }

    #[tokio::test]
    async fn differential_round_trip_rebuilds_the_detector_hash() -> ServiceResult<()> {
        round_trip("mp_differential").await
    }

    #[tokio::test]
    async fn ratio_round_trip_rebuilds_the_detector_hash() -> ServiceResult<()> {
        round_trip("mp_ratio").await
    }

    #[tokio::test]
    async fn legacy_row_without_record_exports_and_imports_with_its_stored_hash(
    ) -> ServiceResult<()> {
        let (exported, _) = lite_export("mp_differential", false).await?;
        let row = &exported.long_term_memory_neurons[0];
        assert!(row.change_record.is_none());
        assert_eq!(row.pattern_hash, Some(STORED_HASH));

        let (_, outcome, hash) = import(exported).await?;
        assert_eq!(hash, STORED_HASH, "a legacy row keeps its stored hash");
        assert_eq!(outcome.memory_neurons_without_change_record.len(), 1);
        assert_eq!(outcome.memory_neurons_without_change_record[0].count, 1);
        assert_eq!(
            outcome.memory_neurons_without_change_record[0].cortical_id,
            CorticalID::try_from_bytes(MEMORY).unwrap().as_base_64()
        );
        assert!(outcome.memory_neurons_skipped.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn record_that_no_longer_fits_the_area_is_skipped_not_fatal() -> ServiceResult<()> {
        let (mut exported, _) = lite_export("mp_differential", true).await?;
        exported.long_term_memory_neurons[0]
            .change_record
            .as_mut()
            .unwrap()
            .steps
            .pop();
        let target = empty_brain("change-lite-skip-npu", None);
        let outcome = target.service.import_connectome(exported).await?;
        assert_eq!(outcome.total_memory_neurons_skipped(), 1);
        assert_eq!(
            outcome.memory_neurons_skipped[0]
                .reasons
                .get("change_steps_mismatch"),
            Some(&1)
        );
        assert!(target
            .exec
            .lock()
            .expect("exec")
            .memory_neuron_detail(LTM_ID)
            .is_none());
        Ok(())
    }

    /// An id that no longer resolves at export leaves a legacy row: kept with its stored hash,
    /// counted on import, and the export itself succeeds.
    #[tokio::test]
    async fn unresolvable_id_at_export_yields_a_kept_counted_legacy_row() -> ServiceResult<()> {
        let ((exported, _), _source) = export_source(
            "mp_differential",
            true,
            ConnectomePersistMode::Lite,
            |record| {
                let entry = record
                    .steps
                    .iter_mut()
                    .flatten()
                    .find_map(|entries| entries.first_mut())
                    .expect("the window has an entry");
                entry.0 = u32::MAX - 7;
            },
        )
        .await?;
        assert_eq!(exported.long_term_memory_neurons.len(), 1);
        let row = &exported.long_term_memory_neurons[0];
        assert!(row.change_record.is_none(), "the row has no record");
        assert_eq!(row.pattern_hash, Some(STORED_HASH));

        let (_, outcome, hash) = import(exported).await?;
        assert_eq!(hash, STORED_HASH, "the row keeps its stored hash");
        assert_eq!(outcome.memory_neurons_without_change_record.len(), 1);
        assert_eq!(outcome.memory_neurons_without_change_record[0].count, 1);
        assert!(outcome.memory_neurons_skipped.is_empty());
        Ok(())
    }

    /// A full load restores the record in id form, so the next full save carries it again.
    #[tokio::test]
    async fn full_save_load_save_keeps_the_record() -> ServiceResult<()> {
        let ((first, _), _source) =
            export_source("mp_differential", true, ConnectomePersistMode::Full, |_| {}).await?;
        let first_record = first.long_term_memory_neurons[0]
            .change_record
            .clone()
            .expect("the first save carries the record");
        let (target, outcome, _) = import(first).await?;
        assert!(outcome.memory_neurons_without_change_record.is_empty());
        let second = target
            .service
            .export_connectome(ConnectomePersistMode::Full)
            .await?;
        assert_eq!(
            second.long_term_memory_neurons[0].change_record.as_ref(),
            Some(&first_record),
            "the second save keeps the record"
        );
        Ok(())
    }

    /// A lite load restores the record in id form after the rehash, so the next lite save
    /// carries it and a second lite load still rebuilds the detector's hash.
    #[tokio::test]
    async fn lite_save_load_save_keeps_the_record() -> ServiceResult<()> {
        let mode = "mp_differential";
        let (first, _) = lite_export(mode, true).await?;
        let (middle, outcome, _) = import(first).await?;
        assert!(outcome.memory_neurons_without_change_record.is_empty());
        let second = middle
            .service
            .export_connectome(ConnectomePersistMode::Lite)
            .await?;
        assert!(
            second.long_term_memory_neurons[0].change_record.is_some(),
            "the second save keeps the record"
        );
        let (last, outcome, hash) = import(second).await?;
        assert!(outcome.memory_neurons_without_change_record.is_empty());
        assert_eq!(
            hash,
            detector_hash(&last, mode),
            "the hash still matches the detector after the second load"
        );
        Ok(())
    }
}
