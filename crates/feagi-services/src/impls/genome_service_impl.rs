// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Genome service implementation.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::traits::GenomeService;
use crate::types::*;
use async_trait::async_trait;
use feagi_brain_development::models::CorticalAreaExt;
use feagi_brain_development::neuroembryogenesis::Neuroembryogenesis;
use feagi_brain_development::ConnectomeManager;
use feagi_evolutionary::{get_default_neural_properties, MemoryAreaProperties};
use feagi_npu_burst_engine::{
    is_firing_threshold_increment_param, is_firing_threshold_param, json_number_as_f32,
    merge_firing_threshold_increment, should_rewrite_threshold_gradient, BurstLoopRunner,
    ParameterUpdateQueue,
};
use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, PercentageNeuronPositioning,
};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
    IOCorticalAreaConfigurationFlag,
};
use feagi_structures::genomic::{
    MotorCorticalUnit, SensoryCorticalUnit, SENSORY_HOLD_LAST_FRAME_PROPERTY,
};
use parking_lot::RwLock;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tracing::{debug, error, info, trace, warn};

use crate::genome::{ChangeType, CorticalChangeClassifier};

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

/// Reject an update whose MP encoding keys would leave the area invalid.
///
/// Merges only the MP encoding keys of `changes` over the current values so
/// that combinations (e.g. enabling MP learning while a change mode is set)
/// are checked, not just individual values.
fn validate_mp_encoding_update(
    current: &HashMap<String, Value>,
    changes: &HashMap<String, Value>,
) -> ServiceResult<()> {
    const MP_KEYS: [&str; 8] = [
        feagi_evolutionary::MP_LEARNING_ENABLED_KEY,
        feagi_evolutionary::MP_CHANGE_MODE_KEY,
        feagi_evolutionary::MP_DELTA_QUANTIZATION_KEY,
        feagi_evolutionary::MP_RATIO_QUANTIZATION_KEY,
        feagi_evolutionary::MEMORY_NEURON_CAP_KEY,
        feagi_evolutionary::LTM_EVICTION_KEY,
        feagi_evolutionary::REPLAY_TRIGGER_KEY,
        feagi_evolutionary::CAPTURE_MAX_BURSTS_KEY,
    ];
    if !changes.keys().any(|k| MP_KEYS.contains(&k.as_str())) {
        return Ok(());
    }
    let merged: HashMap<String, Value> = MP_KEYS
        .iter()
        .filter_map(|key| {
            changes
                .get(*key)
                .or_else(|| current.get(*key))
                .map(|v| (key.to_string(), v.clone()))
        })
        .collect();
    feagi_evolutionary::validate_memory_mp_properties(&merged).map_err(ServiceError::InvalidInput)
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

fn normalize_quantization_precision(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "fp32" | "f32" => "fp32".to_string(),
        "fp16" | "f16" => "fp16".to_string(),
        "int8" | "i8" => "int8".to_string(),
        _ => "unknown".to_string(),
    }
}

fn precision_import_warning_reason(
    requested_precision: &str,
    active_precision: &str,
) -> Option<&'static str> {
    if requested_precision == "unknown" {
        Some("unknown")
    } else if requested_precision != active_precision {
        Some("mismatch")
    } else {
        None
    }
}

/// Copy live connectome structure into `genome` so save/export matches runtime.
///
/// The live connectome is the source of truth for:
/// - all cortical areas (including areas created after the last genome load)
/// - all area properties (mappings, memory flags, plasticity dstmaps, geometry)
/// - morphologies
/// - brain regions and the region tree root
pub fn sync_runtime_genome_from_connectome(
    genome: &mut feagi_evolutionary::RuntimeGenome,
    manager: &ConnectomeManager,
) {
    let hierarchy = manager.get_brain_region_hierarchy();
    genome.brain_regions = hierarchy.get_all_regions();
    if let Some(root_id) = hierarchy.get_root_id().cloned() {
        genome.metadata.brain_regions_root = Some(root_id);
    }

    genome.classifiers = manager.list_classifiers();
    genome.io_plates = manager.list_io_plates();
    genome.morphologies = manager.get_morphologies().clone();

    let live_ids: HashSet<CorticalID> = manager
        .get_cortical_area_ids()
        .into_iter()
        .cloned()
        .collect();
    genome.cortical_areas.retain(|id, _| live_ids.contains(id));

    for cortical_id in manager.get_cortical_area_ids() {
        if let Some(conn_area) = manager.get_cortical_area(cortical_id) {
            let mut area = conn_area.clone();
            mirror_runtime_property_keys(&mut area.properties);
            genome.cortical_areas.insert(*cortical_id, area);
        }
    }
}

/// Copy each live-area setting to the genome name the converter reads. An area created at runtime
/// holds only the live names, so without this its export writes the converter's defaults
/// instead of the values the area runs with. The alias table is the converters' own
/// (`feagi_evolutionary::area_property_table`); the live names win.
fn mirror_runtime_property_keys(properties: &mut HashMap<String, serde_json::Value>) {
    feagi_evolutionary::area_property_table::normalize_area_aliases(properties);
}

/// Whether the area is a memory area in this genome.
fn area_is_memory(
    genome: Option<&feagi_evolutionary::RuntimeGenome>,
    cortical_id: &CorticalID,
) -> bool {
    genome
        .and_then(|genome| genome.cortical_areas.get(cortical_id))
        .is_some_and(|area| {
            matches!(area.cortical_type, CorticalAreaType::Memory(_))
                || area.properties.get("is_mem_type").and_then(|v| v.as_bool()) == Some(true)
        })
}

/// Collect architecture indexes used by connectome snapshots and completeness checks.
pub fn architecture_indexes_from_genome(
    genome: &feagi_evolutionary::RuntimeGenome,
) -> (Vec<String>, Vec<(String, String)>, Vec<String>) {
    let mut memory_area_ids = Vec::new();
    let mut plastic_mappings = Vec::new();
    for (cortical_id, area) in &genome.cortical_areas {
        let is_memory = matches!(area.cortical_type, CorticalAreaType::Memory(_))
            || area.properties.get("is_mem_type").and_then(|v| v.as_bool()) == Some(true);
        if is_memory {
            memory_area_ids.push(cortical_id.as_base_64());
        }
        if let Some(dstmap) = area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
        {
            for (dst, rules) in dstmap {
                let Some(arr) = rules.as_array() else {
                    continue;
                };
                if arr
                    .iter()
                    .any(|rule| rule.get("plasticity_flag").and_then(|v| v.as_bool()) == Some(true))
                {
                    plastic_mappings.push((cortical_id.as_base_64(), dst.clone()));
                }
            }
        }
    }
    memory_area_ids.sort();
    plastic_mappings.sort();
    let mut brain_region_ids: Vec<String> = genome.brain_regions.keys().cloned().collect();
    brain_region_ids.sort();
    (memory_area_ids, plastic_mappings, brain_region_ids)
}

/// Default implementation of GenomeService
pub struct GenomeServiceImpl {
    connectome: Arc<RwLock<ConnectomeManager>>,
    parameter_queue: Option<ParameterUpdateQueue>,
    /// Currently loaded genome (source of truth for structural changes)
    /// This is updated when genome is loaded or when cortical areas are modified
    current_genome: Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    /// Counter tracking how many genomes have been loaded (increments on each load)
    genome_load_counter: Arc<RwLock<i32>>,
    /// Timestamp of when the current genome was loaded
    genome_load_timestamp: Arc<RwLock<Option<i64>>>,
    /// Optional burst runner for refreshing cortical_id cache
    burst_runner: Option<Arc<RwLock<BurstLoopRunner>>>,
}

/// Reject out-of-range values of bounded numeric parameters. Shared by the update path and the
/// fast parameter path so neither can accept what the schema forbids.
fn validate_bounded_parameters(changes: &HashMap<String, Value>) -> ServiceResult<()> {
    // Bounded numeric parameters. `neuron_excitability`, leak and leak variability are
    // fractions in 0..=1 (Brain Visualizer shows them as percent but sends the fraction);
    // the consecutive-fire limit is an integer count. Reject out-of-range values here: the
    // NPU clamps and the fast-update path used to drop them while still returning success.
    // Bounds come from the parameter schema so schema and validation cannot drift.
    for key in [
        "neuron_excitability",
        "excitability",
        "neuron_leak_coefficient",
        "leak_coefficient",
        "leak",
        "neuron_leak_variability",
        "leak_variability",
        "neuron_constant_leak",
        "neuron_consecutive_fire_count",
        "consecutive_fire_cnt_max",
        "consecutive_fire_count",
    ] {
        if let Some(value) = changes.get(key) {
            crate::genome::area_parameter_schema::validate_hard_bounds(key, value).map_err(
                |e| {
                    let note = if key.contains("excitab") || key.contains("leak") {
                        " (fraction, not percent)"
                    } else {
                        ""
                    };
                    ServiceError::InvalidInput(format!("{e}{note}"))
                },
            )?;
        }
    }

    Ok(())
}

impl GenomeServiceImpl {
    pub fn new(connectome: Arc<RwLock<ConnectomeManager>>) -> Self {
        Self {
            connectome,
            parameter_queue: None,
            current_genome: Arc::new(RwLock::new(None)),
            genome_load_counter: Arc::new(RwLock::new(0)),
            genome_load_timestamp: Arc::new(RwLock::new(None)),
            burst_runner: None,
        }
    }

    pub fn new_with_parameter_queue(
        connectome: Arc<RwLock<ConnectomeManager>>,
        parameter_queue: ParameterUpdateQueue,
    ) -> Self {
        Self {
            connectome,
            parameter_queue: Some(parameter_queue),
            current_genome: Arc::new(RwLock::new(None)),
            genome_load_counter: Arc::new(RwLock::new(0)),
            genome_load_timestamp: Arc::new(RwLock::new(None)),
            burst_runner: None,
        }
    }

    /// Set the burst runner for cache refresh
    pub fn set_burst_runner(&mut self, burst_runner: Arc<RwLock<BurstLoopRunner>>) {
        self.burst_runner = Some(burst_runner);
    }

    /// Drop published activity that still belongs to the previous genome.
    ///
    /// The NPU fire ledger is replaced in `prepare_for_new_genome`. Visualization,
    /// motor output, and the activity monitor read the burst runner's cached
    /// sample and the global burst taps, which that reset does not touch.
    fn clear_published_activity(&self) {
        if let Some(ref burst_runner) = self.burst_runner {
            let runner = burst_runner.read();
            runner.clear_cached_fire_queue();
            // Scheduled stimuli target the previous genome's areas.
            runner.stimulus_schedules().clear_all();
        }
        feagi_npu_burst_engine::BurstTaps::instance().clear();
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

    /// Get a reference to the current genome Arc
    /// This allows other services to share access to the genome for persistence
    pub fn get_current_genome_arc(&self) -> Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>> {
        Arc::clone(&self.current_genome)
    }

    /// Share the genome-load counter so connectome import can bump `genome_num`.
    pub fn get_genome_load_counter_arc(&self) -> Arc<RwLock<i32>> {
        Arc::clone(&self.genome_load_counter)
    }

    /// Share the genome-load timestamp so connectome import can update health_check.
    pub fn get_genome_load_timestamp_arc(&self) -> Arc<RwLock<Option<i64>>> {
        Arc::clone(&self.genome_load_timestamp)
    }

    /// Increment `genome_num` and stamp `genome_timestamp` for BV reload detection.
    fn record_genome_load(&self) -> i32 {
        let genome_num = {
            let mut counter = self.genome_load_counter.write();
            *counter += 1;
            *counter
        };
        let genome_timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64);
        *self.genome_load_timestamp.write() = genome_timestamp;
        info!(target: "feagi-services", "Genome load #{}, timestamp: {:?}", genome_num, genome_timestamp);
        genome_num
    }
}

/// Record the outcome of a genome transition in the shared core state so every
/// transport's `health_check` reports `genome_state` without each caller having
/// to remember to do it.
pub(crate) fn record_genome_transition_outcome<T>(result: &ServiceResult<T>) {
    use feagi_state_manager::GenomeState;
    let state = match result {
        Ok(_) => GenomeState::Loaded,
        Err(_) => GenomeState::Error,
    };
    feagi_state_manager::StateManager::instance()
        .read()
        .set_genome_state(state);
}

impl GenomeServiceImpl {
    async fn load_genome_inner(&self, params: LoadGenomeParams) -> ServiceResult<GenomeInfo> {
        info!(target: "feagi-services", "Loading genome from JSON");

        // Parse genome using feagi-evo (this is CPU-bound, but relatively fast).
        //
        // We use `load_genome_with_report` so the chain report is
        // available to write into `genome_validity` on core state.
        // The library does NOT convert validator errors into `Err`
        // per the "validator is reporter" policy, so a `false` validity
        // is reported via the `/health` endpoint while this load still
        // succeeds. Consumers (desktop, composer) react to the flag.
        let (mut genome, chain_report) =
            feagi_evolutionary::load_genome_with_report(&params.json_str).map_err(|e| {
                ServiceError::InvalidInput(format!("Failed to parse genome: {}", e))
            })?;
        {
            let instance = feagi_state_manager::StateManager::instance();
            let manager = instance.read();
            manager
                .get_core_state()
                .set_genome_validity(Some(chain_report.is_blocking_clean()));
        }
        if !chain_report.is_blocking_clean() {
            warn!(
                target: "feagi-services",
                "Loaded genome has {} blocking validator error(s); running in degraded mode (genome_validity=false). First: {}",
                chain_report.blocking_errors.len(),
                chain_report.blocking_errors.first().map(String::as_str).unwrap_or("")
            );
        }
        let (_areas_added, morphs_added) = feagi_evolutionary::ensure_core_components(&mut genome);
        if morphs_added > 0 {
            info!(
                target: "feagi-services",
                "Added {} missing core morphologies during genome load",
                morphs_added
            );
        }

        // Extract simulation_timestep from genome physiology (will be returned in GenomeInfo)
        let simulation_timestep = genome.physiology.simulation_timestep;
        info!(target: "feagi-services", "Genome simulation_timestep: {} seconds", simulation_timestep);

        // Keep genome import deterministic and non-failing: when a genome requests a precision
        // that differs from active runtime precision, continue load and canonicalize to runtime.
        // This preserves import success while making runtime precision intent explicit in memory.
        let requested_precision =
            normalize_quantization_precision(&genome.physiology.quantization_precision);
        let active_precision = {
            let npu_arc = self
                .connectome
                .read()
                .get_npu()
                .cloned()
                .ok_or_else(|| ServiceError::Backend("NPU not initialized".to_string()))?;
            let npu_guard = npu_arc
                .lock()
                .map_err(|e| ServiceError::Backend(format!("Failed to lock NPU: {}", e)))?;
            match &*npu_guard {
                feagi_npu_burst_engine::DynamicNPU::F32(_) => "fp32",
                feagi_npu_burst_engine::DynamicNPU::INT8(_) => "int8",
            }
        };
        if let Some(reason) =
            precision_import_warning_reason(&requested_precision, active_precision)
        {
            match reason {
                "unknown" => warn!(
                    target: "feagi-services",
                    "Genome quantization precision '{}' is unknown; using active runtime precision '{}'",
                    genome.physiology.quantization_precision,
                    active_precision
                ),
                "mismatch" => warn!(
                    target: "feagi-services",
                    "Genome quantization precision '{}' does not match active runtime precision '{}'; importing with active runtime precision",
                    genome.physiology.quantization_precision,
                    active_precision
                ),
                _ => {}
            }
            genome.physiology.quantization_precision = active_precision.to_string();
        } else if genome.physiology.quantization_precision != active_precision {
            // Canonicalize aliases (e.g. f32 -> fp32) even when semantically matching.
            genome.physiology.quantization_precision = active_precision.to_string();
        }

        // The genome becomes the stored source of truth only after the connectome rebuild
        // succeeds (below). A failed rebuild leaves the previous genome, and the load counter,
        // exactly as they were instead of a genome the connectome never took.
        let genome_to_store = genome.clone();

        // Load into connectome via ConnectomeManager
        // This involves synaptogenesis which can be CPU-intensive, so run it on a blocking thread
        // CRITICAL FIX: Don't hold write lock during entire operation - let neuroembryogenesis manage locks
        // This prevents deadlock when neuroembryogenesis tries to acquire its own write locks
        let connectome_clone = self.connectome.clone();
        let blocking_handle = tokio::task::spawn_blocking(
            move || -> Result<feagi_brain_development::neuroembryogenesis::DevelopmentProgress, ServiceError> {
                // Acquire write lock only for prepare/resize operations
                let mut genome_clone = genome;
                let (prepare_result, resize_result) = {
                    let mut manager = connectome_clone.write();
                    let prepare_result = manager.prepare_for_new_genome();
                    let resize_result = prepare_result
                        .as_ref()
                        .ok()
                        .map(|_| manager.resize_for_genome(&genome_clone));
                    (prepare_result, resize_result)
                }; // Lock released here

                prepare_result.map_err(|e| {
                    tracing::error!(target: "feagi-services", "prepare_for_new_genome failed: {}", e);
                    ServiceError::from(e)
                })?;
                if let Some(resize_result) = resize_result {
                    resize_result.map_err(|e| {
                        tracing::error!(target: "feagi-services", "resize_for_genome failed: {}", e);
                        ServiceError::from(e)
                    })?;
                }

                // Failure-injection seam for tests: the connectome step fails after prepare.
                #[cfg(test)]
                if tests::FAIL_LOAD_AFTER_PREPARE.swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    return Err(ServiceError::Backend(
                        "injected connectome failure".to_string(),
                    ));
                }

                // Now call develop_from_genome without holding the lock
                // It will acquire its own locks internally
                let manager_arc = feagi_brain_development::ConnectomeManager::instance();
                let mut neuro = Neuroembryogenesis::new(manager_arc.clone());

                let develop_result = neuro.develop_from_genome(&genome_clone);
                let develop_result = match develop_result {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        let err_str = e.to_string();
                        let is_already_exists = err_str.contains("already exists");
                        if is_already_exists {
                            tracing::warn!(
                                target: "feagi-services",
                                "Neuroembryogenesis failed with 'already exists' - clearing connectome and retrying once: {}",
                                err_str
                            );
                            // Re-prepare and retry: handle stale connectome state.
                            let (retry_prepare, retry_resize) = {
                                let mut manager = connectome_clone.write();
                                let prep = manager.prepare_for_new_genome();
                                let resize = prep.as_ref().ok().map(|_| manager.resize_for_genome(&genome_clone));
                                (prep, resize)
                            };
                            retry_prepare.map_err(|e| {
                                tracing::error!(target: "feagi-services", "Retry prepare_for_new_genome failed: {}", e);
                                ServiceError::from(e)
                            })?;
                            if let Some(res) = retry_resize {
                                res.map_err(|e| {
                                    tracing::error!(target: "feagi-services", "Retry resize_for_genome failed: {}", e);
                                    ServiceError::from(e)
                                })?;
                            }
                            let mut neuro_retry = Neuroembryogenesis::new(manager_arc.clone());
                            neuro_retry.develop_from_genome(&genome_clone).map_err(|e| {
                                tracing::error!(target: "feagi-services", "Neuroembryogenesis retry failed: {}", e);
                                ServiceError::Backend(format!(
                                    "Neuroembryogenesis failed: {}. Retry after connectome reset also failed.",
                                    err_str
                                ))
                            })?;
                            neuro = neuro_retry;
                            Ok(())
                        } else {
                            tracing::error!(target: "feagi-services", "Neuroembryogenesis failed: {}", e);
                            Err(ServiceError::Backend(format!("Neuroembryogenesis failed: {}", e)))
                        }
                    }
                };
                develop_result?;

                // Failure-injection seam for tests: develop_from_genome populated the connectome,
                // then the load fails (a rebuild that fails late, not just after the wipe).
                #[cfg(test)]
                if tests::FAIL_LOAD_AFTER_DEVELOP.swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    return Err(ServiceError::Backend(
                        "injected failure after develop_from_genome".to_string(),
                    ));
                }

                // Ensure core cortical areas exist after neuroembryogenesis
                // (they may have been added during corticogenesis, but we ensure they exist)
                {
                    let mut manager = manager_arc.write();
                    manager.ensure_core_cortical_areas().map_err(|e| {
                        tracing::error!(target: "feagi-services", "ensure_core_cortical_areas failed: {}", e);
                        ServiceError::Backend(format!("Failed to ensure core cortical areas: {}", e))
                    })?;
                }

                // After neuroembryogenesis, update genome metadata with root_region_id
                let root_region_id = manager_arc.read().get_root_region_id();
                if let Some(root_id) = root_region_id {
                    genome_clone.metadata.brain_regions_root = Some(root_id);
                    info!(target: "feagi-services", "✅ Set genome brain_regions_root: {}", genome_clone.metadata.brain_regions_root.as_ref().unwrap());
                } else {
                    warn!(target: "feagi-services", "⚠️ No root region found after neuroembryogenesis");
                }

                Ok(neuro.get_progress())
            },
        );

        // Wait for the build to finish. No timeout: a spawn_blocking task cannot be cancelled,
        // so giving up would leave the build running unobserved while the caller reports the
        // load as failed and frees the way for a second load over the same connectome.
        let rebuild: ServiceResult<_> = match blocking_handle.await {
            Ok(result) => result,
            Err(e) => Err(ServiceError::Backend(format!(
                "Blocking task panicked: {}",
                e
            ))),
        };

        // The blocking task starts by discarding the connectome, so a failure from here on
        // leaves it wiped or partial. The stored genome then describes no running brain: clear
        // it (as `reset_connectome` does) rather than let a later save write a partial genome.
        // Failures before the task (parse, NPU check) returned earlier with everything intact.
        let progress = match rebuild {
            Ok(progress) => progress,
            Err(err) => {
                *self.current_genome.write() = None;
                return Err(err);
            }
        };

        // The connectome took the genome: now it is the stored genome.
        info!(target: "feagi-services", "Storing RuntimeGenome with {} cortical areas, {} morphologies",
            genome_to_store.cortical_areas.len(), genome_to_store.morphologies.iter().count());
        *self.current_genome.write() = Some(genome_to_store);

        let genome_num = self.record_genome_load();
        let genome_timestamp = *self.genome_load_timestamp.read();

        info!(
            target: "feagi-services",
            "Genome loaded: {} cortical areas, {} neurons, {} synapses created",
            progress.cortical_areas_created,
            progress.neurons_created,
            progress.synapses_created
        );

        // Connectome load drops illegal classifier auto twins and places legal
        // twins in their non-root region. Write that hierarchy back so a later
        // save does not resurrect the unloaded areas.
        {
            // Lock order (see `feagi_services::lock_order`): genome before connectome.
            let mut current_genome_guard = self.current_genome.write();
            let manager = self.connectome.read();
            if let Some(ref mut genome) = *current_genome_guard {
                sync_runtime_genome_from_connectome(genome, &manager);
            }
        }

        // Return genome info with simulation_timestep
        let (cortical_area_count, brain_region_count) = {
            let manager = self.connectome.read();
            let cortical_area_count = manager.get_cortical_area_count();
            let brain_region_ids = manager.get_brain_region_ids();
            let brain_region_count = brain_region_ids.len();
            (cortical_area_count, brain_region_count)
        };

        // Refresh burst runner cache after genome load and drop the previous
        // genome's published spikes.
        self.refresh_burst_runner_cache();
        self.clear_published_activity();

        // The genome was stored above, so its metadata is the real id and title.
        let (genome_id, genome_title) = {
            let genome_opt = self.current_genome.read();
            genome_opt
                .as_ref()
                .map(|g| {
                    (
                        g.metadata.genome_id.clone(),
                        g.metadata.genome_title.clone(),
                    )
                })
                .unwrap_or_default()
        };

        Ok(GenomeInfo {
            genome_id,
            genome_title,
            version: "2.1".to_string(),
            cortical_area_count,
            brain_region_count,
            simulation_timestep,          // From genome physiology
            genome_num: Some(genome_num), // Actual load counter
            genome_timestamp,             // Timestamp when genome was loaded
            genome_loaded: true,
        })
    }
}

/// Apply metadata-only `changes` to one area record. Every error depends on `changes` alone, so
/// a first pass on a copy of the record proves the same pass on the live record cannot fail.
/// `tag` names the record in the log lines.
fn apply_metadata_changes(
    area: &mut CorticalArea,
    changes: &HashMap<String, Value>,
    tag: &str,
) -> ServiceResult<()> {
    for (key, value) in changes {
        match key.as_str() {
            "cortical_name" | "name" => {
                if let Some(name) = value.as_str() {
                    area.name = name.to_string();
                }
            }
            "coordinates_3d" | "coordinate_3d" | "coordinates" | "position" => {
                // Parse coordinates - support both array [x, y, z] and object {"x": x, "y": y, "z": z}
                if let Some(arr) = value.as_array() {
                    // Array format: [x, y, z]
                    if arr.len() >= 3 {
                        let x = arr[0].as_i64().unwrap_or(0) as i32;
                        let y = arr[1].as_i64().unwrap_or(0) as i32;
                        let z = arr[2].as_i64().unwrap_or(0) as i32;
                        area.position = (x, y, z).into();
                        info!(target: "feagi-services", "[{tag}-UPDATE] Updated position (array format): ({}, {}, {})", x, y, z);
                    }
                } else if let Some(obj) = value.as_object() {
                    // Object format: {"x": x, "y": y, "z": z}
                    let x = obj.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let y = obj.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let z = obj.get("z").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    area.position = (x, y, z).into();
                    info!(target: "feagi-services", "[{tag}-UPDATE] Updated position (object format): ({}, {}, {})", x, y, z);
                }
            }
            "coordinate_2d" | "coordinates_2d" => {
                if let Some(arr) = value.as_array() {
                    if arr.len() >= 2 {
                        let x = arr[0].as_i64().unwrap_or(0) as i32;
                        let y = arr[1].as_i64().unwrap_or(0) as i32;
                        area.properties
                            .insert("coordinate_2d".to_string(), serde_json::json!([x, y]));
                        info!(target: "feagi-services", "[{tag}-UPDATE] Updated coordinate_2d: ({}, {})", x, y);
                    } else {
                        warn!(target: "feagi-services", "[{tag}-UPDATE] coordinate_2d array must have 2 elements, got {}", arr.len());
                    }
                } else if let Some(obj) = value.as_object() {
                    let x = obj.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let y = obj.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    area.properties
                        .insert("coordinate_2d".to_string(), serde_json::json!([x, y]));
                    info!(target: "feagi-services", "[{tag}-UPDATE] Updated coordinate_2d (object format): ({}, {})", x, y);
                } else {
                    warn!(target: "feagi-services", "[{tag}-UPDATE] coordinate_2d must be array or object, got: {:?}", value);
                }
            }
            "memory_twin_areas" => {
                let Some(map) = value.as_object() else {
                    return Err(ServiceError::InvalidInput(
                        "memory_twin_areas must be an object of field area id to twin area id"
                            .to_string(),
                    ));
                };
                area.properties.insert(
                    "memory_twin_areas".to_string(),
                    serde_json::Value::Object(map.clone()),
                );
            }
            "visualization_voxel_granularity" => {
                // Only store if != 1x1x1 (default), delete if set to 1x1x1
                info!(target: "feagi-services", "[{tag}-UPDATE] Received visualization_voxel_granularity update: {:?}", value);
                if let Some(arr) = value.as_array() {
                    if arr.len() == 3 {
                        // Try to parse as integers (u64) or floats (f64), then convert to u32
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
                            let x_u32 = x as u32;
                            let y_u32 = y as u32;
                            let z_u32 = z as u32;

                            // Default is 1x1x1 - only store if different
                            if x_u32 == 1 && y_u32 == 1 && z_u32 == 1 {
                                // Remove override (return to default)
                                area.properties.remove("visualization_voxel_granularity");
                                info!(target: "feagi-services", "[{tag}-UPDATE] Removed visualization_voxel_granularity override (returned to default 1x1x1)");
                            } else {
                                // Store override (non-default value) as integer array
                                area.properties.insert(
                                    "visualization_voxel_granularity".to_string(),
                                    serde_json::json!([x_u32, y_u32, z_u32]),
                                );
                                info!(target: "feagi-services", "[{tag}-UPDATE] Updated visualization_voxel_granularity: ({}, {}, {})", x_u32, y_u32, z_u32);
                            }
                        } else {
                            warn!(target: "feagi-services", "[{tag}-UPDATE] Failed to parse visualization_voxel_granularity array values as integers");
                        }
                    } else {
                        warn!(target: "feagi-services", "[{tag}-UPDATE] visualization_voxel_granularity array must have 3 elements, got {}", arr.len());
                    }
                } else {
                    warn!(target: "feagi-services", "[{tag}-UPDATE] visualization_voxel_granularity must be an array, got: {:?}", value);
                }
            }
            // Modulator subscriptions and spike trains are plain properties read
            // by `sync_modulators_from_genome`; store them so the push after this
            // update sees them.
            "modulators" => {
                if let Some(list) = value.as_array() {
                    let ids: Vec<serde_json::Value> =
                        list.iter().filter(|v| v.is_string()).cloned().collect();
                    if ids.is_empty() {
                        area.properties.remove("modulators");
                    } else {
                        area.properties
                            .insert("modulators".to_string(), serde_json::json!(ids));
                    }
                } else {
                    warn!(target: "feagi-services", "[{tag}-UPDATE] modulators must be an array of instance ids, got: {:?}", value);
                }
            }
            "spike_train" if value.is_boolean() => {
                area.properties
                    .insert("spike_train".to_string(), value.clone());
            }
            SENSORY_HOLD_LAST_FRAME_PROPERTY => {
                let Some(enabled) = value.as_bool() else {
                    return Err(ServiceError::InvalidInput(format!(
                        "{SENSORY_HOLD_LAST_FRAME_PROPERTY} must be a boolean, got {value}"
                    )));
                };
                area.properties.insert(
                    SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                    serde_json::json!(enabled),
                );
            }
            _ => {}
        }
    }
    Ok(())
}

/// Put `areas` into `genome` (area records and region membership). Fails, before changing
/// anything, when a new area names a parent region the genome does not have.
fn insert_new_areas_into_genome(
    genome: &mut feagi_evolutionary::RuntimeGenome,
    areas: &[CorticalArea],
) -> ServiceResult<()> {
    for area in areas {
        if let Some(parent) = area
            .properties
            .get("parent_region_id")
            .and_then(|v| v.as_str())
        {
            if !genome.brain_regions.contains_key(parent) {
                return Err(ServiceError::InvalidInput(format!(
                    "Unknown parent_region_id '{}' for new cortical area {}",
                    parent,
                    area.cortical_id.as_base_64()
                )));
            }
        }
    }
    for area in areas {
        genome.cortical_areas.insert(area.cortical_id, area.clone());
        if let Some(parent) = area
            .properties
            .get("parent_region_id")
            .and_then(|v| v.as_str())
        {
            if let Some(region) = genome.brain_regions.get_mut(parent) {
                region.cortical_areas.insert(area.cortical_id);
            }
        }
    }
    Ok(())
}

impl GenomeServiceImpl {
    /// Remove from the connectome every area of `batch` that was not there before the call.
    fn remove_batch_from_connectome(
        &self,
        batch: &[CorticalArea],
        already_in_connectome: &HashSet<CorticalID>,
    ) {
        let mut manager = self.connectome.write();
        for area in batch {
            if already_in_connectome.contains(&area.cortical_id)
                || manager.get_cortical_area(&area.cortical_id).is_none()
            {
                continue;
            }
            if let Err(e) = manager.remove_cortical_area(&area.cortical_id) {
                error!(
                    target: "feagi-services",
                    "Could not remove {} after a failed create batch: {}",
                    area.cortical_id.as_base_64(),
                    e
                );
            }
        }
    }
}

/// Genome-expressed synapse count among `cortical_ids` for a genome's `stats` block: one NPU
/// scan, memory-neuron synapses and synapses leaving the set excluded. Without a live NPU
/// there is nothing to count, so it logs and returns 0.
fn genome_synapse_count(manager: &ConnectomeManager, cortical_ids: &[CorticalID]) -> usize {
    manager
        .count_genome_synapses_within(cortical_ids)
        .unwrap_or_else(|| {
            warn!(target: "feagi-services", "No NPU available to count genome synapses; stats record 0");
            0
        })
}

/// Merge a `rate_modulated_leak` update into the stored object. Object onto object: given
/// keys override, absent keys are kept, a null key deletes it. A null update clears the whole
/// setting; anything that is not an object (rejected later by validation) passes through.
fn merge_rate_modulated_leak(existing: Option<&Value>, update: &Value) -> Value {
    let Value::Object(given) = update else {
        return update.clone();
    };
    let mut merged = match existing {
        Some(Value::Object(stored)) => stored.clone(),
        _ => serde_json::Map::new(),
    };
    for (key, value) in given {
        if value.is_null() {
            merged.remove(key);
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

#[async_trait]
impl GenomeService for GenomeServiceImpl {
    async fn load_genome(&self, params: LoadGenomeParams) -> ServiceResult<GenomeInfo> {
        let result = self.load_genome_inner(params).await;
        record_genome_transition_outcome(&result);
        result
    }

    async fn save_genome(&self, params: SaveGenomeParams) -> ServiceResult<String> {
        info!(target: "feagi-services", "Saving genome to JSON");

        // Check if we have a RuntimeGenome stored (includes morphologies, physiology, etc.)
        let genome_opt = self.current_genome.read().clone();

        // Absent state, not a fault: mapped to 409 by the API layer.
        let mut genome = genome_opt.ok_or_else(|| {
            ServiceError::InvalidState(
                "No RuntimeGenome stored. Genome must be loaded via load_genome() before it can be saved.".to_string()
            )
        })?;

        info!(target: "feagi-services", "✅ RuntimeGenome loaded, exporting in flat format v3.0");

        // Update metadata if provided
        if let Some(id) = params.genome_id {
            genome.metadata.genome_id = id;
        }
        if let Some(title) = params.genome_title {
            genome.metadata.genome_title = title;
        }

        {
            let manager = self.connectome.read();
            sync_runtime_genome_from_connectome(&mut genome, &manager);
            // Stats describe what a fresh load of this genome gives: recomputed on every save
            // (never carried over from the loaded file), synapses counted live in one scan.
            let all_areas: Vec<CorticalID> = genome.cortical_areas.keys().copied().collect();
            let synapse_count = genome_synapse_count(&manager, &all_areas);
            genome.stats = feagi_evolutionary::GenomeStats::from_genome(&genome, synapse_count);
        }

        // Use the full RuntimeGenome saver (produces flat format v3.0)
        let json_str = feagi_evolutionary::save_genome_to_json(&genome)
            .map_err(|e| ServiceError::Internal(format!("Failed to save genome: {}", e)))?;

        info!(target: "feagi-services", "✅ Genome exported successfully (flat format v3.0)");
        Ok(json_str)
    }

    async fn export_region_genome(&self, region_id: String) -> ServiceResult<String> {
        let mut genome = self.current_genome.read().clone().ok_or_else(|| {
            ServiceError::InvalidState(
                "No RuntimeGenome stored. Genome must be loaded before exporting a region."
                    .to_string(),
            )
        })?;
        let manager = self.connectome.read();
        sync_runtime_genome_from_connectome(&mut genome, &manager);
        let subset = feagi_evolutionary::subset_runtime_genome_for_region_branch(
            &genome,
            &region_id,
            |exported| genome_synapse_count(&manager, exported),
        )
        .map_err(|e| match e {
            feagi_evolutionary::EvoError::InvalidRegion(msg) => ServiceError::InvalidInput(msg),
            other => ServiceError::Internal(other.to_string()),
        })?;
        drop(manager);
        feagi_evolutionary::save_genome_to_json(&subset).map_err(|e| {
            ServiceError::Internal(format!("Failed to serialize region genome: {}", e))
        })
    }

    async fn get_genome_info(&self) -> ServiceResult<GenomeInfo> {
        trace!(target: "feagi-services", "Getting genome info");

        // CRITICAL: Minimize lock scope - drop lock immediately after reading values
        let (cortical_area_count, brain_region_count) = {
            let manager = self.connectome.read();
            let cortical_area_count = manager.get_cortical_area_count();
            let brain_region_ids = manager.get_brain_region_ids();
            let brain_region_count = brain_region_ids.len();
            trace!(
                target: "feagi-services",
                "Reading genome info: {} cortical areas, {} brain regions",
                cortical_area_count,
                brain_region_count
            );
            trace!(
                target: "feagi-services",
                "Brain region IDs: {:?}",
                brain_region_ids.iter().take(10).collect::<Vec<_>>()
            );
            (cortical_area_count, brain_region_count)
        }; // Lock dropped here

        // Stored genome: its id, title and timestep. With none stored the id and title are
        // empty, `genome_loaded` is false and the timestep is a placeholder callers must not
        // report (check `genome_loaded`).
        let (genome_id, genome_title, simulation_timestep, genome_loaded) = {
            let genome_opt = self.current_genome.read();
            match genome_opt.as_ref() {
                Some(g) => (
                    g.metadata.genome_id.clone(),
                    g.metadata.genome_title.clone(),
                    g.physiology.simulation_timestep,
                    true,
                ),
                None => (String::new(), String::new(), 0.025, false),
            }
        };

        // Get actual genome load counter and timestamp
        let genome_num = {
            let counter = self.genome_load_counter.read();
            if *counter > 0 {
                Some(*counter)
            } else {
                None // No genome loaded yet
            }
        };

        let genome_timestamp = *self.genome_load_timestamp.read();

        Ok(GenomeInfo {
            genome_id,
            genome_title,
            version: "2.1".to_string(),
            cortical_area_count,
            brain_region_count,
            simulation_timestep,
            genome_num,
            genome_timestamp,
            genome_loaded,
        })
    }

    async fn validate_genome(&self, json_str: String) -> ServiceResult<bool> {
        trace!(target: "feagi-services", "Validating genome JSON");

        // Parse genome
        let genome = feagi_evolutionary::load_genome_from_json(&json_str)
            .map_err(|e| ServiceError::InvalidInput(format!("Failed to parse genome: {}", e)))?;

        // Validate genome structure
        let validation = feagi_evolutionary::validate_genome(&genome);

        if !validation.errors.is_empty() {
            return Err(ServiceError::InvalidInput(format!(
                "Genome validation failed: {} errors, {} warnings. First error: {}",
                validation.errors.len(),
                validation.warnings.len(),
                validation
                    .errors
                    .first()
                    .unwrap_or(&"Unknown error".to_string())
            )));
        }

        Ok(true)
    }

    async fn reset_connectome(&self) -> ServiceResult<()> {
        info!(target: "feagi-services", "Resetting connectome");

        // Use ConnectomeManager's prepare_for_new_genome method
        self.connectome
            .write()
            .prepare_for_new_genome()
            .map_err(ServiceError::from)?;
        self.clear_published_activity();
        // The runtime genome describes the brain that was just discarded; keeping it would
        // let `save_genome` export an empty or stale genome.
        *self.current_genome.write() = None;

        info!(target: "feagi-services", "Connectome reset complete");
        Ok(())
    }

    async fn create_cortical_areas(
        &self,
        params: Vec<CreateCorticalAreaParams>,
    ) -> ServiceResult<Vec<CorticalAreaInfo>> {
        info!(target: "feagi-services", "Creating {} new cortical areas via GenomeService", params.len());

        // IO areas (IPU/OPU) must always be in root region; get root ID for default
        let root_region_id = self.connectome.read().get_root_region_id();
        let mut occupied_positions: HashSet<(i32, i32, i32)> = {
            let genome_lock = self.current_genome.read();
            let genome = genome_lock
                .as_ref()
                .ok_or_else(|| ServiceError::Backend("No genome loaded".to_string()))?;
            genome
                .cortical_areas
                .values()
                .map(|area| (area.position.x, area.position.y, area.position.z))
                .collect()
        };

        // Step 1: Build CorticalArea structures
        let mut areas_to_add = Vec::new();
        for param in &params {
            // Convert String to CorticalID
            let cortical_id_typed = CorticalID::try_from_base_64(&param.cortical_id)
                .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

            // Get cortical area type from the cortical ID
            let area_type = cortical_id_typed.as_cortical_type().map_err(|e| {
                ServiceError::InvalidInput(format!("Failed to determine cortical area type: {}", e))
            })?;

            let requested_position = param.position;
            let resolved_position = resolve_non_overlapping_position(
                requested_position,
                param.dimensions.0,
                &mut occupied_positions,
            )?;
            if resolved_position != requested_position {
                info!(
                    target: "feagi-services",
                    "Adjusted cortical area position to avoid overlap: id={} requested=({},{},{}) resolved=({},{},{}) width={} gap_rule=20pct",
                    param.cortical_id,
                    requested_position.0,
                    requested_position.1,
                    requested_position.2,
                    resolved_position.0,
                    resolved_position.1,
                    resolved_position.2,
                    param.dimensions.0
                );
            }

            // Create CorticalArea
            let mut area = CorticalArea::new(
                cortical_id_typed,
                0, // Auto-assigned by ConnectomeManager
                param.name.clone(),
                CorticalAreaDimensions::new(
                    param.dimensions.0 as u32,
                    param.dimensions.1 as u32,
                    param.dimensions.2 as u32,
                )?,
                resolved_position.into(), // Convert (i32, i32, i32) to GenomeCoordinate3D
                area_type,
            )?;

            // Apply all neural parameters
            if let Some(visible) = param.visible {
                area.add_property_mut("visible".to_string(), serde_json::json!(visible));
            }
            if let Some(sub_group) = &param.sub_group {
                area.add_property_mut("sub_group".to_string(), serde_json::json!(sub_group));
            }
            if let Some(neurons_per_voxel) = param.neurons_per_voxel {
                area.add_property_mut(
                    "neurons_per_voxel".to_string(),
                    serde_json::json!(neurons_per_voxel),
                );
            }
            if let Some(postsynaptic_current) = param.postsynaptic_current {
                area.add_property_mut(
                    "postsynaptic_current".to_string(),
                    serde_json::json!(postsynaptic_current),
                );
            }
            if let Some(plasticity_constant) = param.plasticity_constant {
                area.add_property_mut(
                    "plasticity_constant".to_string(),
                    serde_json::json!(plasticity_constant),
                );
            }
            if let Some(degeneration) = param.degeneration {
                area.add_property_mut("degeneration".to_string(), serde_json::json!(degeneration));
            }
            if let Some(psp_uniform_distribution) = param.psp_uniform_distribution {
                area.add_property_mut(
                    "psp_uniform_distribution".to_string(),
                    serde_json::json!(psp_uniform_distribution),
                );
            }
            if let Some(firing_threshold_increment) = param.firing_threshold_increment {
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
            if let Some(firing_threshold_limit) = param.firing_threshold_limit {
                area.add_property_mut(
                    "firing_threshold_limit".to_string(),
                    serde_json::json!(firing_threshold_limit),
                );
            }
            if let Some(consecutive_fire_count) = param.consecutive_fire_count {
                area.add_property_mut(
                    "consecutive_fire_limit".to_string(),
                    serde_json::json!(consecutive_fire_count),
                );
            }
            if let Some(snooze_period) = param.snooze_period {
                area.add_property_mut(
                    "snooze_period".to_string(),
                    serde_json::json!(snooze_period),
                );
            }
            if let Some(refractory_period) = param.refractory_period {
                area.add_property_mut(
                    "refractory_period".to_string(),
                    serde_json::json!(refractory_period),
                );
            }
            if let Some(leak_coefficient) = param.leak_coefficient {
                area.add_property_mut(
                    "leak_coefficient".to_string(),
                    serde_json::json!(leak_coefficient),
                );
            }
            if let Some(leak_variability) = param.leak_variability {
                area.add_property_mut(
                    "leak_variability".to_string(),
                    serde_json::json!(leak_variability),
                );
            }
            if let Some(constant_leak) = param.neuron_constant_leak {
                area.add_property_mut(
                    "neuron_constant_leak".to_string(),
                    serde_json::json!(constant_leak),
                );
            }
            if let Some(burst_engine_active) = param.burst_engine_active {
                area.add_property_mut(
                    "burst_engine_active".to_string(),
                    serde_json::json!(burst_engine_active),
                );
            }
            if matches!(area_type, CorticalAreaType::Memory(_)) {
                let merged = merge_memory_area_properties(
                    area.properties.clone(),
                    param.properties.as_ref(),
                );
                area.properties = merged;
            } else if let Some(properties) = &param.properties {
                // Entries in `properties` win over typed params on conflicting keys; typed
                // params for keys it does not carry are kept.
                area.properties.extend(properties.clone());
            }

            // IO areas (IPU/OPU) must always be in root region; default if missing
            if matches!(
                area_type,
                CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
            ) && !area.properties.contains_key("parent_region_id")
            {
                if let Some(ref root_id) = root_region_id {
                    area.add_property_mut(
                        "parent_region_id".to_string(),
                        serde_json::Value::String(root_id.clone()),
                    );
                }
            }

            let joins_root = area
                .properties
                .get("parent_region_id")
                .and_then(|value| value.as_str())
                .is_some_and(|parent| root_region_id.as_deref() == Some(parent));
            if matches!(area_type, CorticalAreaType::Modulator) {
                if !area.properties.contains_key("modulator_instance_id") {
                    return Err(ServiceError::InvalidInput(
                        "Modulator driver areas are created with their modulator instance"
                            .to_string(),
                    ));
                }
                if param.dimensions != (1, 1, 1) {
                    return Err(ServiceError::InvalidInput(
                        "Modulator driver areas are 1x1x1".to_string(),
                    ));
                }
                if !joins_root {
                    return Err(ServiceError::InvalidInput(
                        "Modulator driver areas belong to the root region".to_string(),
                    ));
                }
            }

            let root_reserved = !matches!(
                area_type,
                CorticalAreaType::Core(_)
                    | CorticalAreaType::BrainInput(_)
                    | CorticalAreaType::BrainOutput(_)
                    | CorticalAreaType::Modulator
            );
            if joins_root && root_reserved {
                return Err(ServiceError::InvalidInput(format!(
                    "Cortical area {} cannot join root; root is reserved for core, IPU, OPU, and modulator areas",
                    param.cortical_id
                )));
            }

            areas_to_add.push(area);
        }

        // Step 2: Check the whole batch against the genome before anything is written, and build
        // the genome view neuroembryogenesis needs (current genome plus the new areas). The
        // stored genome is not touched yet: the connectome is written first, the genome after.
        let genome_clone = {
            let genome_lock = self.current_genome.read();
            let mut genome = genome_lock
                .as_ref()
                .ok_or_else(|| ServiceError::Backend("No genome loaded".to_string()))?
                .clone();
            insert_new_areas_into_genome(&mut genome, &areas_to_add)?;
            genome
        };

        // Areas of this batch that the connectome already holds are not ours to remove if the
        // batch fails part-way.
        let already_in_connectome: HashSet<CorticalID> = {
            let manager = self.connectome.read();
            areas_to_add
                .iter()
                .map(|area| area.cortical_id)
                .filter(|id| manager.get_cortical_area(id).is_some())
                .collect()
        };

        // Step 3: Call neuroembryogenesis to create structures, neurons, and synapses
        let batch = areas_to_add.clone();
        let build_result = {
            let connectome_clone = self.connectome.clone();
            tokio::task::spawn_blocking(move || {
                let mut neuro = Neuroembryogenesis::new(connectome_clone);
                neuro.add_cortical_areas(batch, &genome_clone)
            })
            .await
            .map_err(|e| ServiceError::Backend(format!("Neuroembryogenesis task failed: {}", e)))
        };
        let build_result = build_result.and_then(|result| {
            result.map_err(|e| ServiceError::Backend(format!("Neuroembryogenesis failed: {}", e)))
        });
        let (neurons_created, synapses_created) = match build_result {
            Ok(counts) => counts,
            Err(err) => {
                // The batch failed part-way: take back every area this call inserted, so the
                // connectome holds none of the batch (the genome has not been written).
                self.remove_batch_from_connectome(&areas_to_add, &already_in_connectome);
                return Err(err);
            }
        };

        // Step 4: The connectome holds the batch; now the genome records it. The batch was
        // checked against the genome in step 2; if a region vanished since, undo the connectome
        // side so the two stay in step.
        {
            let mut genome_lock = self.current_genome.write();
            let committed = match genome_lock.as_mut() {
                Some(genome) => insert_new_areas_into_genome(genome, &areas_to_add),
                None => Err(ServiceError::Backend("No genome loaded".to_string())),
            };
            if let Err(err) = committed {
                drop(genome_lock);
                self.remove_batch_from_connectome(&areas_to_add, &already_in_connectome);
                return Err(err);
            }
        }

        info!(target: "feagi-services",
              "✅ Created {} cortical areas: {} neurons, {} synapses",
              params.len(), neurons_created, synapses_created);

        // Refresh burst runner cache after creating areas
        self.refresh_burst_runner_cache();

        // Step 5: Fetch and return area information
        let mut created_areas = Vec::new();
        for param in &params {
            match self.get_cortical_area_info(&param.cortical_id).await {
                Ok(area_info) => created_areas.push(area_info),
                Err(e) => {
                    warn!(target: "feagi-services", "Created area {} but failed to fetch info: {}", param.cortical_id, e);
                    return Err(ServiceError::Backend(format!(
                        "Created areas but failed to fetch info for {}: {}",
                        param.cortical_id, e
                    )));
                }
            }
        }

        Ok(created_areas)
    }

    async fn move_io_groups(&self, moves: Vec<IoGroupMove>) -> ServiceResult<Vec<IoGroupRename>> {
        let mut parsed: Vec<(CorticalID, u16)> = Vec::with_capacity(moves.len());
        for requested in &moves {
            let cortical_id =
                CorticalID::try_from_base_64(&requested.cortical_id).map_err(|e| {
                    ServiceError::InvalidInput(format!(
                        "Invalid cortical ID '{}': {}",
                        requested.cortical_id, e
                    ))
                })?;
            parsed.push((cortical_id, requested.group_id));
        }
        let renamed = self.apply_io_group_moves(&parsed)?;
        Ok(renamed
            .into_iter()
            .map(|(old_id, new_id)| IoGroupRename {
                old_id: old_id.as_base_64(),
                new_id: new_id.as_base_64(),
            })
            .collect())
    }

    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services", "Updating cortical area: {} with {} changes", cortical_id, changes.len());

        let mut changes = changes;
        let service_owns_driver_fields = changes.remove("modulator_field_owner").is_some();
        let cortical_id_typed_for_lock = feagi_evolutionary::string_to_cortical_id(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;
        if cortical_id_typed_for_lock.is_modulator_driver() && !service_owns_driver_fields {
            let locked = feagi_evolutionary::driver_locked_property_names();
            if changes.keys().any(|key| locked.contains(&key.as_str())) {
                return Err(ServiceError::InvalidInput(
                    "consecutive_fire_limit, snooze_period, mp_driven_psp, refractory_period, and spike_train on a modulator driver are owned by the modulator instance".to_string(),
                ));
            }
        }
        if changes.contains_key(feagi_structures::genomic::io_plates::IO_PLATE_ID_PROPERTY) {
            // Only the IO plate operations (assign, unlock) may set it.
            return Err(ServiceError::InvalidInput(
                "io_plate_id cannot be written through an area update; use the IO plate operations"
                    .to_string(),
            ));
        }
        if let Some(list) = changes.get("modulators").and_then(|value| value.as_array()) {
            // Area subscriptions take `neuro.*` modulators only; synaptic ones belong on mapping
            // rules. Unknown ids would be stored and then ignored by the burst engine.
            let genome = self.current_genome.read();
            for id in list.iter().filter_map(|value| value.as_str()) {
                let kind = genome
                    .as_ref()
                    .and_then(|genome| genome.modulators.get(id))
                    .map(|instance| instance.kind);
                match kind {
                    None => {
                        return Err(ServiceError::InvalidInput(format!(
                            "modulator '{id}' on area {cortical_id} is not defined in \
                             genome.modulators"
                        )));
                    }
                    Some(kind) if !kind.is_area_level() => {
                        return Err(ServiceError::InvalidInput(format!(
                            "modulator '{id}' ({}) on area {cortical_id} is synaptic; areas \
                             subscribe to `neuro.*`, `memory.formation`, `memory.freeze`, `memory.capture` and `memory.forget` modulators only. Put it \
                             on a mapping rule instead.",
                            kind.as_str()
                        )));
                    }
                    Some(
                        feagi_structures::genomic::ModulatorKind::MemoryFormation
                        | feagi_structures::genomic::ModulatorKind::MemoryFreeze
                        | feagi_structures::genomic::ModulatorKind::MemoryCapture
                        | feagi_structures::genomic::ModulatorKind::MemoryForget,
                    ) if !area_is_memory(genome.as_ref(), &cortical_id_typed_for_lock) => {
                        return Err(ServiceError::InvalidInput(format!(
                            "modulator '{id}' ({}) cannot subscribe area \
                             {cortical_id}: it is not a memory area",
                            kind.map(|k| k.as_str()).unwrap_or_default()
                        )));
                    }
                    Some(_) => {}
                }
            }
        }
        if let Some(enabled) = changes.get("spike_train").and_then(|value| value.as_bool()) {
            let limit = spike_train_limit_from_changes(&changes).or_else(|| {
                let genome = self.current_genome.read();
                genome.as_ref().and_then(|genome| {
                    genome
                        .cortical_areas
                        .get(&cortical_id_typed_for_lock)
                        .and_then(|area| spike_train_limit_from_properties(&area.properties))
                })
            });
            if enabled {
                let limit = limit.ok_or_else(|| {
                    ServiceError::InvalidInput(
                        "spike_train requires consecutive_fire_limit >= 1".to_string(),
                    )
                })?;
                feagi_structures::genomic::validate_spike_train(true, limit)
                    .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
            }
        }

        validate_bounded_parameters(&changes)?;

        // Reject a malformed homeostat config before anything is applied; null clears it.
        // An object update merges into the stored one (given keys override, absent keys are
        // kept, a null key deletes it), so a partial update such as only `arm_epoch` keeps
        // the other fields. A null value clears the whole setting. Validation and apply both
        // see the merged object.
        if let Some(update) = changes.get("rate_modulated_leak").cloned() {
            let merged = {
                let manager = self.connectome.read();
                let existing = manager
                    .get_cortical_area(&cortical_id_typed_for_lock)
                    .and_then(|area| area.properties.get("rate_modulated_leak"));
                merge_rate_modulated_leak(existing, &update)
            };
            changes.insert("rate_modulated_leak".to_string(), merged);
        }
        if let Some(value) = changes.get("rate_modulated_leak") {
            if !value.is_null() {
                feagi_npu_burst_engine::rate_modulated_leak::RateModulatedLeakConfig::validate(
                    value,
                )
                .map_err(ServiceError::InvalidInput)?;
            }
        }
        let needs_modulator_sync = changes.contains_key("modulators")
            || changes.contains_key("spike_train")
            || changes.contains_key("rate_modulated_leak");

        // Convert String to CorticalID (supports legacy core aliases)
        let cortical_id_typed = cortical_id_typed_for_lock;

        let mut effective_cortical_id = cortical_id_typed;
        let mut effective_cortical_id_str = cortical_id.to_string();

        // Verify cortical area exists.
        // If not found, best-effort resolve IO cortical IDs that were recently remapped
        // by coding changes (Absolute/Incremental, Linear/Fractional), where bytes 4-5
        // change but the unit identifier + group/subunit stay the same.
        {
            let manager = self.connectome.read();
            if !manager.has_cortical_area(&effective_cortical_id) {
                let target_bytes = effective_cortical_id.as_bytes();
                let mut candidates: Vec<_> = manager
                    .get_cortical_area_ids()
                    .iter()
                    .map(|c| **c)
                    .filter(|candidate| {
                        let c = candidate.as_bytes();
                        c[0] == target_bytes[0] // i/o namespace
                            && c[1] == target_bytes[1]
                            && c[2] == target_bytes[2]
                            && c[3] == target_bytes[3] // cortical unit identifier
                            && candidate.io_cortical_sub_unit_index()
                                == effective_cortical_id.io_cortical_sub_unit_index()
                            && candidate.io_cortical_unit_index()
                                == effective_cortical_id.io_cortical_unit_index()
                    })
                    .collect();
                if candidates.len() == 1 {
                    let resolved = candidates.remove(0);
                    info!(
                        target: "feagi-services",
                        "[GENOME-UPDATE] Resolved remapped cortical ID '{}' -> '{}'",
                        cortical_id,
                        resolved.as_base_64()
                    );
                    effective_cortical_id = resolved;
                    effective_cortical_id_str = resolved.as_base_64();
                } else {
                    return Err(ServiceError::NotFound {
                        resource: "CorticalArea".to_string(),
                        id: cortical_id.to_string(),
                    });
                }
            }
        }

        if changes.contains_key("group_id") {
            let new_id = self.apply_unit_index_update(
                &effective_cortical_id,
                &effective_cortical_id_str,
                &changes,
            )?;
            effective_cortical_id_str = new_id.as_base_64();
            changes.remove("group_id");
            if changes.is_empty() {
                return self
                    .get_cortical_area_info(&effective_cortical_id_str)
                    .await;
            }
        }

        // Classify changes for intelligent routing
        let change_type = CorticalChangeClassifier::classify_changes(&changes);
        CorticalChangeClassifier::log_classification_result(&changes, change_type);

        // Route based on change type
        let result = match change_type {
            ChangeType::Parameter => {
                // Fast path: Direct neuron updates (~2-5ms, NO synapse rebuild)
                self.update_parameters_only(&effective_cortical_id_str, changes)
                    .await
            }
            ChangeType::Metadata => {
                // Fastest path: Metadata updates only (~1ms)
                self.update_metadata_only(&effective_cortical_id_str, changes)
                    .await
            }
            ChangeType::Structural => {
                // Structural path: Requires synapse rebuild (~100-200ms)
                self.update_with_localized_rebuild(&effective_cortical_id_str, changes)
                    .await
            }
            ChangeType::Hybrid => {
                // Hybrid path: Handle each type separately
                let separated = CorticalChangeClassifier::separate_changes_by_type(&changes);

                // Process in order: metadata first, then parameters, then structural
                if let Some(metadata_changes) = separated.get(&ChangeType::Metadata) {
                    if !metadata_changes.is_empty() {
                        self.update_metadata_only(
                            &effective_cortical_id_str,
                            metadata_changes.clone(),
                        )
                        .await?;
                    }
                }

                if let Some(param_changes) = separated.get(&ChangeType::Parameter) {
                    if !param_changes.is_empty() {
                        self.update_parameters_only(
                            &effective_cortical_id_str,
                            param_changes.clone(),
                        )
                        .await?;
                    }
                }

                if let Some(struct_changes) = separated.get(&ChangeType::Structural) {
                    if !struct_changes.is_empty() {
                        self.update_with_localized_rebuild(
                            &effective_cortical_id_str,
                            struct_changes.clone(),
                        )
                        .await?;
                    }
                }

                // Return updated info
                self.get_cortical_area_info(&effective_cortical_id_str)
                    .await
            }
        };
        // Area-level modulator subscriptions (`modulators`), spike trains and homeostatic leak
        // live in area properties and only reach the burst engine through
        // `sync_modulators_from_genome`. Without this push a `neuro.*` subscription made
        // through the API stays inert until the next genome load.
        if needs_modulator_sync && result.is_ok() {
            self.push_modulator_bindings()?;
        }
        result
    }

    async fn list_modulator_types(&self) -> ServiceResult<Vec<String>> {
        Ok(feagi_structures::genomic::ModulatorKind::all()
            .iter()
            .map(|kind| kind.as_str().to_string())
            .collect())
    }

    async fn list_modulators(&self) -> ServiceResult<Value> {
        let genome = self.current_genome.read();
        let genome = genome
            .as_ref()
            .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
        Ok(genome.modulators.to_json())
    }

    async fn get_modulator(&self, id: &str) -> ServiceResult<Value> {
        let genome = self.current_genome.read();
        let genome = genome
            .as_ref()
            .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
        let instance = genome
            .modulators
            .get(id)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "modulator".to_string(),
                id: id.to_string(),
            })?;
        Ok(instance.to_json())
    }

    async fn create_modulator(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<Value> {
        if id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "modulator id must not be empty".to_string(),
            ));
        }
        if let Some(adopted) = write.driver_cortical_id.clone() {
            return self.create_adopting_modulator(id, adopted, write).await;
        }
        self.create_modulator_new_driver(id, write, None).await
    }

    async fn create_modulator_with_driver(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
        driver_cortical_id: &str,
    ) -> ServiceResult<Value> {
        if id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "modulator id must not be empty".to_string(),
            ));
        }
        if write.driver_cortical_id.is_some() {
            return Err(ServiceError::InvalidInput(
                "create_modulator_with_driver makes a new driver; the write must not name one"
                    .to_string(),
            ));
        }
        let driver = CorticalID::try_from_base_64(driver_cortical_id.trim())
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid driver id: {e}")))?;
        if !driver.is_modulator_driver() {
            return Err(ServiceError::InvalidInput(format!(
                "'{driver_cortical_id}' is not a modulator driver id"
            )));
        }
        self.create_modulator_new_driver(id, write, Some(driver))
            .await
    }

    async fn update_modulator(
        &self,
        id: &str,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<Value> {
        let (driver_id, changes) = {
            let genome = self.current_genome.read();
            let genome = genome
                .as_ref()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            let current = genome
                .modulators
                .get(id)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "modulator".to_string(),
                    id: id.to_string(),
                })?;
            if write
                .driver_cortical_id
                .as_deref()
                .is_some_and(|driver| driver != current.driver_cortical_id.as_base_64())
            {
                return Err(ServiceError::InvalidInput(format!(
                    "modulator '{id}' driver cannot change"
                )));
            }
            if current.adopts_driver() {
                write
                    .validate_adopted_timing()
                    .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
            }
            let updated = write
                .into_instance(current.driver_cortical_id)
                .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
            if updated.kind != current.kind && !usage_is_empty(&modulator_usage_of(genome, id)) {
                return Err(ServiceError::Conflict(format!(
                    "modulator '{id}' type cannot change while subscribers exist"
                )));
            }
            // An adopted driver keeps its own neuron properties.
            let changes = if updated.adopts_driver() {
                None
            } else {
                let mut changes = feagi_evolutionary::driver_locked_properties(&updated);
                changes.insert("modulator_field_owner".to_string(), serde_json::json!(true));
                Some(changes)
            };
            (current.driver_cortical_id.as_base_64(), (updated, changes))
        };
        let (updated, changes) = changes;
        if let Some(changes) = changes {
            self.update_cortical_area(&driver_id, changes).await?;
        }
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            genome.modulators.insert(id.to_string(), updated);
        }
        self.push_modulator_bindings()?;
        self.get_modulator(id).await
    }

    async fn set_simulation_timestep(&self, timestep_s: f64) -> ServiceResult<f64> {
        if !timestep_s.is_finite() || timestep_s <= 0.0 || !(1.0 / timestep_s).is_finite() {
            return Err(ServiceError::InvalidInput(format!(
                "simulation_timestep must be finite and > 0 seconds, got {timestep_s}"
            )));
        }
        let mut genome = self.current_genome.write();
        let genome = genome
            .as_mut()
            .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
        genome.physiology.simulation_timestep = timestep_s;
        Ok(genome.physiology.simulation_timestep)
    }

    async fn rename_modulator(&self, old_id: &str, new_id: String) -> ServiceResult<()> {
        if new_id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "modulator id must not be empty".to_string(),
            ));
        }
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            if genome.modulators.contains(&new_id) {
                return Err(ServiceError::Conflict(format!(
                    "modulator '{new_id}' already exists"
                )));
            }
            if !genome.modulators.rename(old_id, new_id.clone()) {
                return Err(ServiceError::NotFound {
                    resource: "modulator".to_string(),
                    id: old_id.to_string(),
                });
            }
            rewrite_modulator_id(genome, old_id, &new_id);
        }
        {
            let mut manager = self.connectome.write();
            rewrite_runtime_classifier_sources(&mut manager, old_id, Some(&new_id));
            rewrite_runtime_area_modulator_ids(&mut manager, old_id, Some(&new_id));
        }
        // Registered mappings hold the old id in the engine's group table; rewrite it so they
        // stay modulated, then push the renamed bindings and area subscriptions.
        self.connectome
            .read()
            .rename_modulator_in_runtime(old_id, &new_id)
            .map_err(|err| ServiceError::Backend(err.to_string()))?;
        self.push_modulator_bindings()?;
        Ok(())
    }

    async fn modulator_usage(&self, id: &str) -> ServiceResult<Value> {
        let genome = self.current_genome.read();
        let genome = genome
            .as_ref()
            .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
        if !genome.modulators.contains(id) {
            return Err(ServiceError::NotFound {
                resource: "modulator".to_string(),
                id: id.to_string(),
            });
        }
        Ok(modulator_usage_of(genome, id))
    }

    async fn delete_modulator(&self, id: &str, force: bool) -> ServiceResult<()> {
        let snapshot = {
            let genome = self.current_genome.read();
            genome
                .as_ref()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?
                .clone()
        };
        let instance = snapshot
            .modulators
            .get(id)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "modulator".to_string(),
                id: id.to_string(),
            })?;
        let driver = instance.driver_cortical_id;
        let adopted = instance.adopts_driver();
        let usage = modulator_usage_of(&snapshot, id);
        if !force && !usage_is_empty(&usage) {
            return Err(ServiceError::Conflict(
                serde_json::json!({
                    "message": format!("modulator '{id}' is in use"),
                    "usage": usage,
                })
                .to_string(),
            ));
        }
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            if force {
                strip_modulator_subscriptions(genome, id);
            }
            genome.modulators.remove(id);
        }
        if force {
            let mut manager = self.connectome.write();
            rewrite_runtime_classifier_sources(&mut manager, id, None);
            rewrite_runtime_area_modulator_ids(&mut manager, id, None);
        }
        if adopted {
            // The adopted area belongs to someone else and stays.
            self.connectome
                .read()
                .remove_modulator_from_runtime(id)
                .map_err(|err| ServiceError::Backend(err.to_string()))?;
            self.push_modulator_bindings()?;
            return Ok(());
        }
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            genome.cortical_areas.remove(&driver);
            for region in genome.brain_regions.values_mut() {
                region.cortical_areas.remove(&driver);
            }
        }
        // The driver is a real cortical area: clear every mapping into or out of it and prune
        // those synapses before the thin dictionary delete, otherwise other areas keep
        // `cortical_mapping_dst` entries pointing at an id with no cortical idx, and the next
        // delete that walks those entries fails with "No cortical idx for destination".
        let removed = {
            let mut manager = self.connectome.write();
            manager
                .detach_cortical_area_mappings(&driver)
                .and_then(|_| manager.remove_cortical_area(&driver))
        };
        if let Err(err) = removed {
            *self.current_genome.write() = Some(snapshot);
            return Err(ServiceError::Backend(err.to_string()));
        }
        {
            let driver_b64 = driver.as_base_64();
            let mut genome = self.current_genome.write();
            if let Some(genome) = genome.as_mut() {
                for area in genome.cortical_areas.values_mut() {
                    if let Some(mapping) = area
                        .properties
                        .get_mut("cortical_mapping_dst")
                        .and_then(|value| value.as_object_mut())
                    {
                        mapping.remove(&driver_b64);
                    }
                }
            }
        }
        // Mappings registered earlier keep the deleted id in the engine's group table.
        self.connectome
            .read()
            .remove_modulator_from_runtime(id)
            .map_err(|err| ServiceError::Backend(err.to_string()))?;
        self.push_modulator_bindings()?;
        Ok(())
    }
}

fn json_as_u16(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .or_else(|| value.as_f64().map(|number| number as u64))
        .and_then(|number| u16::try_from(number).ok())
}

fn spike_train_limit_from_changes(changes: &HashMap<String, Value>) -> Option<u16> {
    for key in [
        "consecutive_fire_limit",
        "consecutive_fire_cnt_max",
        "neuron_consecutive_fire_count",
        "consecutive_fire_count",
    ] {
        if let Some(limit) = changes.get(key).and_then(json_as_u16) {
            return Some(limit);
        }
    }
    None
}

fn spike_train_limit_from_properties(properties: &HashMap<String, Value>) -> Option<u16> {
    for key in ["consecutive_fire_limit", "consecutive_fire_cnt_max"] {
        if let Some(limit) = properties.get(key).and_then(json_as_u16) {
            return Some(limit);
        }
    }
    None
}

fn next_modulator_serial(genome: &feagi_evolutionary::RuntimeGenome) -> u32 {
    let mut next = 0u32;
    let mut consider = |id: CorticalID| {
        if !id.is_modulator_driver() {
            return;
        }
        let bytes = id.as_bytes();
        let serial = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        next = next.max(serial.saturating_add(1));
    };
    for id in genome.cortical_areas.keys() {
        consider(*id);
    }
    for (_, instance) in genome.modulators.iter() {
        consider(instance.driver_cortical_id);
    }
    next
}

fn modulator_usage_of(genome: &feagi_evolutionary::RuntimeGenome, id: &str) -> Value {
    let mut areas = Vec::new();
    let mut mappings = Vec::new();
    for (area_id, area) in &genome.cortical_areas {
        if property_lists_modulator(&area.properties, "modulators", id) {
            areas.push(area_id.as_base_64());
        }
        let Some(dst) = area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|value| value.as_object())
        else {
            continue;
        };
        for (dst_id, rules) in dst {
            let rules = rules
                .as_array()
                .map(|rules| rules.as_slice())
                .unwrap_or(&[]);
            for rule in rules {
                let Some(rule) = rule.as_object() else {
                    continue;
                };
                if property_list_contains(rule.get("modulators"), id) {
                    mappings.push(serde_json::json!({
                        "src": area_id.as_base_64(),
                        "dst": dst_id,
                    }));
                }
            }
        }
    }
    serde_json::json!({ "areas": areas, "mappings": mappings })
}

fn usage_is_empty(usage: &Value) -> bool {
    usage
        .get("areas")
        .and_then(|value| value.as_array())
        .map(|list| list.is_empty())
        .unwrap_or(true)
        && usage
            .get("mappings")
            .and_then(|value| value.as_array())
            .map(|list| list.is_empty())
            .unwrap_or(true)
}

fn property_lists_modulator(properties: &HashMap<String, Value>, key: &str, id: &str) -> bool {
    property_list_contains(properties.get(key), id)
}

fn property_list_contains(value: Option<&Value>, id: &str) -> bool {
    value
        .and_then(|value| value.as_array())
        .map(|list| list.iter().any(|entry| entry.as_str() == Some(id)))
        .unwrap_or(false)
}

fn rewrite_modulator_id(
    genome: &mut feagi_evolutionary::RuntimeGenome,
    old_id: &str,
    new_id: &str,
) {
    for classifier in genome.classifiers.values_mut() {
        rewrite_classifier_source(classifier, old_id, Some(new_id));
    }
    for area in genome.cortical_areas.values_mut() {
        rewrite_area_modulator_ids(&mut area.properties, old_id, Some(new_id));
    }
}

/// Renames (`Some`) or removes (`None`) a modulator id in one area's subscriptions and in the
/// modulator lists of its outgoing mapping rules. Shared by the genome and the live areas so
/// both stay equal.
pub(crate) fn rewrite_area_modulator_ids(
    properties: &mut HashMap<String, Value>,
    old_id: &str,
    new_id: Option<&str>,
) {
    let apply = |value: Option<&mut Value>| match new_id {
        Some(new_id) => rewrite_id_list(value, old_id, new_id),
        None => strip_id_list(value, old_id),
    };
    apply(properties.get_mut("modulators"));
    if let Some(dst) = properties
        .get_mut("cortical_mapping_dst")
        .and_then(|value| value.as_object_mut())
    {
        for rules in dst.values_mut() {
            let Some(rules) = rules.as_array_mut() else {
                continue;
            };
            for rule in rules {
                let Some(rule) = rule.as_object_mut() else {
                    continue;
                };
                apply(rule.get_mut("modulators"));
            }
        }
    }
}

/// Applies the same rename or removal to the live connectome areas, which `save_genome` copies
/// back into the genome.
pub(crate) fn rewrite_runtime_area_modulator_ids(
    manager: &mut feagi_brain_development::ConnectomeManager,
    old_id: &str,
    new_id: Option<&str>,
) {
    let ids: Vec<CorticalID> = manager
        .get_cortical_area_ids()
        .into_iter()
        .copied()
        .collect();
    for id in ids {
        if let Some(area) = manager.get_cortical_area_mut(&id) {
            rewrite_area_modulator_ids(&mut area.properties, old_id, new_id);
        }
    }
}

/// Renames (`Some`) or removes (`None`) `old_id` in a classifier's reward sources.
/// Returns true when the list changed.
pub(crate) fn rewrite_classifier_source(
    classifier: &mut feagi_structures::genomic::classifiers::Classifier,
    old_id: &str,
    new_id: Option<&str>,
) -> bool {
    let before = classifier.reward_modulator_ids.clone();
    match new_id {
        Some(new_id) => {
            for id in classifier.reward_modulator_ids.iter_mut() {
                if id == old_id {
                    *id = new_id.to_string();
                }
            }
        }
        None => classifier.reward_modulator_ids.retain(|id| id != old_id),
    }
    classifier.reward_modulator_ids != before
}

/// Applies the same rename or removal to the runtime classifier records.
pub(crate) fn rewrite_runtime_classifier_sources(
    manager: &mut feagi_brain_development::ConnectomeManager,
    old_id: &str,
    new_id: Option<&str>,
) {
    for mut classifier in manager.list_classifiers().into_values() {
        if rewrite_classifier_source(&mut classifier, old_id, new_id) {
            manager.upsert_classifier(classifier);
        }
    }
}

fn rewrite_id_list(value: Option<&mut Value>, old_id: &str, new_id: &str) {
    let Some(list) = value.and_then(|value| value.as_array_mut()) else {
        return;
    };
    for entry in list {
        if entry.as_str() == Some(old_id) {
            *entry = serde_json::json!(new_id);
        }
    }
}

pub(crate) fn strip_modulator_subscriptions(
    genome: &mut feagi_evolutionary::RuntimeGenome,
    id: &str,
) {
    for classifier in genome.classifiers.values_mut() {
        rewrite_classifier_source(classifier, id, None);
    }
    for area in genome.cortical_areas.values_mut() {
        rewrite_area_modulator_ids(&mut area.properties, id, None);
    }
}

fn strip_id_list(value: Option<&mut Value>, id: &str) {
    let Some(list) = value.and_then(|value| value.as_array_mut()) else {
        return;
    };
    list.retain(|entry| entry.as_str() != Some(id));
}

impl GenomeServiceImpl {
    /// Registers `id` on an existing area. No driver area is created.
    async fn create_adopting_modulator(
        &self,
        id: String,
        driver: String,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<Value> {
        write
            .validate_adopted_timing()
            .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
        let driver_id = CorticalID::try_from_base_64(driver.trim())
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid driver id: {e}")))?;
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            if genome.modulators.contains(&id) {
                return Err(ServiceError::Conflict(format!(
                    "modulator '{id}' already exists"
                )));
            }
            if driver_id.is_modulator_driver() || !genome.cortical_areas.contains_key(&driver_id) {
                return Err(ServiceError::InvalidInput(format!(
                    "driver '{driver}' must be an existing area that is not a modulator driver"
                )));
            }
            if let Some((other, _)) = genome
                .modulators
                .iter()
                .find(|(_, instance)| instance.driver_cortical_id == driver_id)
            {
                return Err(ServiceError::Conflict(format!(
                    "area '{driver}' already drives modulator '{other}'"
                )));
            }
            let instance = write
                .into_instance(driver_id)
                .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
            genome.modulators.insert(id.clone(), instance);
        }
        self.push_modulator_bindings()?;
        self.get_modulator(&id).await
    }

    /// Create an instance with a new driver area. `requested_driver` pins the driver id (replay);
    /// `None` takes the next free serial.
    async fn create_modulator_new_driver(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
        requested_driver: Option<CorticalID>,
    ) -> ServiceResult<Value> {
        let (driver, instance) = {
            let genome = self.current_genome.read();
            let genome = genome
                .as_ref()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            if genome.modulators.contains(&id) {
                return Err(ServiceError::Conflict(format!(
                    "modulator '{id}' already exists"
                )));
            }
            let driver = match requested_driver {
                Some(driver) => {
                    let taken = genome.cortical_areas.contains_key(&driver)
                        || genome
                            .modulators
                            .iter()
                            .any(|(_, m)| m.driver_cortical_id == driver);
                    if taken {
                        return Err(ServiceError::Conflict(format!(
                            "driver area '{}' is already taken on this instance; the recorded \
                             create expected it free (next free driver here would be '{}')",
                            driver.as_base_64(),
                            CorticalID::modulator_driver(next_modulator_serial(genome))
                                .as_base_64()
                        )));
                    }
                    driver
                }
                None => CorticalID::modulator_driver(next_modulator_serial(genome)),
            };
            let instance = write
                .into_instance(driver)
                .map_err(|err| ServiceError::InvalidInput(err.to_string()))?;
            (driver, instance)
        };
        let root_region_id = self.connectome.read().get_root_region_id().ok_or_else(|| {
            ServiceError::InvalidInput("Root region is required for a modulator driver".to_string())
        })?;
        let mut properties = get_default_neural_properties();
        for (key, value) in feagi_evolutionary::driver_locked_properties(&instance) {
            properties.insert(key, value);
        }
        properties.insert("firing_threshold".to_string(), serde_json::json!(1.0));
        properties.insert("leak_coefficient".to_string(), serde_json::json!(0.0));
        properties.insert("excitability".to_string(), serde_json::json!(1.0));
        properties.insert("modulator_instance_id".to_string(), serde_json::json!(id));
        properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(root_region_id),
        );
        self.create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: driver.as_base_64(),
            name: id.clone(),
            dimensions: (1, 1, 1),
            position: (0, 0, 0),
            area_type: "MODULATOR".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: Some(u32::from(instance.effect_duration_bursts)),
            snooze_period: Some(u32::from(instance.rest_bursts)),
            refractory_period: Some(0),
            leak_coefficient: Some(0.0),
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: Some(true),
            properties: Some(properties),
        }])
        .await?;
        {
            let mut genome = self.current_genome.write();
            let genome = genome
                .as_mut()
                .ok_or_else(|| ServiceError::InvalidInput("No genome is loaded".to_string()))?;
            genome.modulators.insert(id.clone(), instance);
        }
        self.push_modulator_bindings()?;
        self.get_modulator(&id).await
    }

    fn push_modulator_bindings(&self) -> ServiceResult<()> {
        let genome = self.current_genome.read();
        let Some(genome) = genome.as_ref() else {
            return Ok(());
        };
        self.connectome
            .read()
            .sync_modulators_from_genome(genome)
            .map_err(|err| ServiceError::Backend(err.to_string()))
    }

    /// Fast path: Update only neuron parameters without synapse rebuild
    ///
    /// Performance: ~1-2µs to queue (non-blocking), applied in next burst cycle
    async fn update_parameters_only(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services", "[FAST-UPDATE] Parameter-only update for {}", cortical_id);
        validate_bounded_parameters(&changes)?;

        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;
        // Get cortical index for NPU updates
        let cortical_idx = {
            let manager = self.connectome.read();
            let idx = manager
                .get_cortical_idx(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;
            if let Some(area) = manager.get_cortical_area(&cortical_id_typed) {
                validate_mp_encoding_update(&area.properties, &changes)?;
            }
            idx
        };

        // Queue parameter updates for burst loop to consume (non-blocking!)
        if let Some(queue) = &self.parameter_queue {
            // Resolve the static threshold rewrite once. Fire uses stored thresholds[],
            // so increment/base changes must become one [x,y,z] write with the new base.
            let (current_base, current_increment) = {
                let manager = self.connectome.read();
                match manager.get_cortical_area(&cortical_id_typed) {
                    Some(area) => (
                        Some(area.firing_threshold()),
                        Some([
                            area.firing_threshold_increment_x(),
                            area.firing_threshold_increment_y(),
                            area.firing_threshold_increment_z(),
                        ]),
                    ),
                    None => (None, None),
                }
            };

            let increment_changed = changes
                .keys()
                .any(|k| is_firing_threshold_increment_param(k));
            let threshold_changed = changes.keys().any(|k| is_firing_threshold_param(k));

            let resolved_base = if threshold_changed {
                changes
                    .get("neuron_fire_threshold")
                    .or_else(|| changes.get("firing_threshold"))
                    .and_then(json_number_as_f32)
                    .or(current_base)
            } else {
                current_base
            };

            let resolved_increment = match current_increment {
                Some(current) if increment_changed => {
                    merge_firing_threshold_increment(current, &changes)
                }
                other => other,
            };

            let apply_gradient = should_rewrite_threshold_gradient(
                increment_changed,
                threshold_changed,
                resolved_increment.unwrap_or([0.0, 0.0, 0.0]),
            );

            if increment_changed && resolved_increment.is_none() {
                warn!(
                    target: "feagi-services",
                    "[PARAM-QUEUE] Invalid firing_threshold_increment payload for area {}; NPU thresholds not rewritten",
                    cortical_id
                );
            }

            let classifier = CorticalChangeClassifier::parameter_changes();
            for (param_name, value) in &changes {
                if !classifier.contains(param_name.as_str()) {
                    continue;
                }
                if is_firing_threshold_increment_param(param_name) {
                    continue;
                }
                if apply_gradient && is_firing_threshold_param(param_name) {
                    continue;
                }

                queue.push(feagi_npu_burst_engine::ParameterUpdate {
                    cortical_idx,
                    cortical_id: cortical_id.to_string(),
                    parameter_name: param_name.clone(),
                    value: value.clone(),
                    dimensions: None,
                    neurons_per_voxel: None,
                    base_threshold: None,
                });
                trace!(
                    target: "feagi-services",
                    "[PARAM-QUEUE] Queued {}={} for area {}",
                    param_name,
                    value,
                    cortical_id
                );
            }

            if apply_gradient {
                if let (Some(base), Some(inc)) = (resolved_base, resolved_increment) {
                    queue.push(feagi_npu_burst_engine::ParameterUpdate {
                        cortical_idx,
                        cortical_id: cortical_id.to_string(),
                        parameter_name: "neuron_fire_threshold_increment".to_string(),
                        value: serde_json::json!([inc[0], inc[1], inc[2]]),
                        dimensions: None,
                        neurons_per_voxel: None,
                        base_threshold: Some(base),
                    });
                    trace!(
                        target: "feagi-services",
                        "[PARAM-QUEUE] Queued neuron_fire_threshold_increment={:?} base={} for area {}",
                        inc,
                        base,
                        cortical_id
                    );
                }
            }

            info!(target: "feagi-services", "[FAST-UPDATE] Queued parameter updates (will apply in next burst)");
        } else {
            warn!(target: "feagi-services", "Parameter queue not available - updates will not affect neurons");
        }

        // Persist parameter-only updates into the live ConnectomeManager so API reads (and BV UI)
        // reflect the same values that are applied to the NPU.
        //
        // IMPORTANT: The parameter queue updates runtime neuron state; ConnectomeManager is the
        // source-of-truth for cortical-area *reported* properties.
        {
            let mut manager = self.connectome.write();
            if let Some(area) = manager.get_cortical_area_mut(&cortical_id_typed) {
                for (key, value) in &changes {
                    match key.as_str() {
                        // Thresholds
                        "firing_threshold" | "neuron_fire_threshold" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("firing_threshold".to_string(), serde_json::json!(v));
                            }
                        }
                        "firing_threshold_limit" | "neuron_firing_threshold_limit" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_limit".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        // Spatial gradient increments
                        "firing_threshold_increment_x" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_x".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment_y" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_y".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment_z" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_z".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment" | "neuron_fire_threshold_increment" => {
                            if let Some(arr) = value.as_array() {
                                if arr.len() == 3 {
                                    if let (Some(x), Some(y), Some(z)) =
                                        (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64())
                                    {
                                        area.properties.insert(
                                            "firing_threshold_increment_x".to_string(),
                                            serde_json::json!(x),
                                        );
                                        area.properties.insert(
                                            "firing_threshold_increment_y".to_string(),
                                            serde_json::json!(y),
                                        );
                                        area.properties.insert(
                                            "firing_threshold_increment_z".to_string(),
                                            serde_json::json!(z),
                                        );
                                    }
                                }
                            } else if let Some(obj) = value.as_object() {
                                if let (Some(x), Some(y), Some(z)) = (
                                    obj.get("x").and_then(|v| v.as_f64()),
                                    obj.get("y").and_then(|v| v.as_f64()),
                                    obj.get("z").and_then(|v| v.as_f64()),
                                ) {
                                    area.properties.insert(
                                        "firing_threshold_increment_x".to_string(),
                                        serde_json::json!(x),
                                    );
                                    area.properties.insert(
                                        "firing_threshold_increment_y".to_string(),
                                        serde_json::json!(y),
                                    );
                                    area.properties.insert(
                                        "firing_threshold_increment_z".to_string(),
                                        serde_json::json!(z),
                                    );
                                }
                            } else if let Some(v) = value.as_f64() {
                                // Scalar: apply uniformly to all three axes
                                area.properties.insert(
                                    "firing_threshold_increment_x".to_string(),
                                    serde_json::json!(v),
                                );
                                area.properties.insert(
                                    "firing_threshold_increment_y".to_string(),
                                    serde_json::json!(v),
                                );
                                area.properties.insert(
                                    "firing_threshold_increment_z".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }

                        // Timing/decay
                        "refractory_period" | "neuron_refractory_period" | "refrac" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "refractory_period".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "leak_coefficient" | "neuron_leak_coefficient" | "leak" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("leak_coefficient".to_string(), serde_json::json!(v));
                            }
                        }
                        "neuron_constant_leak" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "neuron_constant_leak".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }

                        // Burst gating
                        "consecutive_fire_cnt_max"
                        | "neuron_consecutive_fire_count"
                        | "consecutive_fire_count" => {
                            if let Some(v) = value.as_u64() {
                                // ConnectomeManager getters expect `consecutive_fire_limit`.
                                area.properties.insert(
                                    "consecutive_fire_limit".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "snooze_length" | "neuron_snooze_period" | "snooze_period" => {
                            if let Some(v) = value.as_u64() {
                                // ConnectomeManager getters expect `snooze_period`.
                                area.properties.insert(
                                    "snooze_period".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }

                        // Excitability (BV uses percent UI but sends 0..=1 to the API)
                        "neuron_excitability" | "excitability" => {
                            if let Some(v) = value.as_f64() {
                                if (0.0..=1.0).contains(&v) {
                                    area.properties.insert(
                                        "neuron_excitability".to_string(),
                                        serde_json::json!(v),
                                    );
                                } else {
                                    warn!(
                                        target: "feagi-services",
                                        "[FAST-UPDATE] Ignoring neuron_excitability={} for area {} (expected 0..=1)",
                                        v,
                                        cortical_id
                                    );
                                }
                            }
                        }

                        // PSP + degeneration + plasticity
                        "postsynaptic_current" | "neuron_post_synaptic_potential" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "postsynaptic_current".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "postsynaptic_current_max" | "neuron_post_synaptic_potential_max" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "postsynaptic_current_max".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "degeneration" | "neuron_degeneracy_coefficient" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("degeneration".to_string(), serde_json::json!(v));
                            }
                        }
                        "plasticity_constant" | "neuron_plasticity_constant" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "plasticity_constant".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "psp_uniform_distribution" | "neuron_psp_uniform_distribution" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "psp_uniform_distribution".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }

                        // Memory parameters (used by plasticity registration + API display)
                        "init_lifespan" | "neuron_init_lifespan" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "init_lifespan".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "lifespan_growth_rate" | "neuron_lifespan_growth_rate" => {
                            // Accept integer and float representations.
                            if let Some(v) =
                                value.as_f64().or_else(|| value.as_u64().map(|u| u as f64))
                            {
                                area.properties.insert(
                                    "lifespan_growth_rate".to_string(),
                                    serde_json::json!(v as f32),
                                );
                            }
                        }
                        "longterm_mem_threshold" | "neuron_longterm_mem_threshold" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "longterm_mem_threshold".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "temporal_depth" => {
                            if let Some(v) = value.as_u64() {
                                if v == 0 {
                                    warn!(
                                        target: "feagi-services",
                                        "[FAST-UPDATE] Ignoring temporal_depth=0 for area {} (temporal_depth must be >= 1)",
                                        cortical_id
                                    );
                                } else {
                                    area.properties.insert(
                                        "temporal_depth".to_string(),
                                        serde_json::json!(v as u32),
                                    );
                                }
                            }
                        }
                        "mp_learning_enabled" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "mp_learning_enabled".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        // Validated up front by validate_mp_encoding_update.
                        "mp_change_mode"
                        | "mp_delta_quantization"
                        | "mp_ratio_quantization"
                        | "memory_neuron_cap"
                        | "ltm_eviction"
                        | "replay_trigger"
                        | "capture_max_bursts" => {
                            area.properties.insert(key.clone(), value.clone());
                        }

                        // Membrane potential / runtime flags
                        "mp_charge_accumulation" | "neuron_mp_charge_accumulation" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "mp_charge_accumulation".to_string(),
                                    serde_json::json!(v),
                                );
                            } else {
                                warn!(
                                    target: "feagi-services",
                                    "[FAST-UPDATE] mp_charge_accumulation not stored: value must be JSON boolean, got {:?} (area {})",
                                    value,
                                    cortical_id
                                );
                            }
                        }
                        "mp_driven_psp" | "neuron_mp_driven_psp" => {
                            if let Some(v) = value.as_bool() {
                                area.properties
                                    .insert("mp_driven_psp".to_string(), serde_json::json!(v));
                            }
                        }

                        // Burst engine
                        "burst_engine_active" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "burst_engine_active".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "rate_modulated_leak" => {
                            area.properties
                                .insert("rate_modulated_leak".to_string(), value.clone());
                        }
                        "visualization_voxel_granularity" => {
                            // Only store if != 1x1x1 (default), delete if set to 1x1x1
                            // Handle both integer and float JSON values
                            if let Some(arr) = value.as_array() {
                                if arr.len() == 3 {
                                    // Try to parse as integers (u64) or floats (f64), then convert to u32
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
                                        let x_u32 = x as u32;
                                        let y_u32 = y as u32;
                                        let z_u32 = z as u32;

                                        // Default is 1x1x1 - only store if different
                                        if x_u32 == 1 && y_u32 == 1 && z_u32 == 1 {
                                            // Remove override (return to default)
                                            area.properties
                                                .remove("visualization_voxel_granularity");
                                        } else {
                                            // Store override (non-default value) as integer array
                                            area.properties.insert(
                                                "visualization_voxel_granularity".to_string(),
                                                serde_json::json!([x_u32, y_u32, z_u32]),
                                            );
                                        }
                                    }
                                }
                            }
                        }

                        _ => {}
                    }
                }
            }
            manager.refresh_cortical_area_hashes(true, false);
        }

        if changes.contains_key("rate_modulated_leak") {
            let manager = self.connectome.write();
            if let Some(npu_arc) = manager.get_npu().cloned() {
                if let (Some(area), Ok(mut npu)) = (
                    manager.get_cortical_area(&cortical_id_typed),
                    npu_arc.lock(),
                ) {
                    if let Some(v) = area.properties.get("rate_modulated_leak") {
                        let idxs: Vec<usize> = npu
                            .get_neurons_in_cortical_area(cortical_idx)
                            .into_iter()
                            .map(|id| id as usize)
                            .collect();
                        npu.sync_rate_modulated_leak_from_cortical_property(
                            cortical_idx,
                            v,
                            area.leak_coefficient(),
                            idxs,
                        );
                    } else {
                        npu.remove_rate_modulated_leak(cortical_idx);
                    }
                }
            }
        }

        // Update RuntimeGenome if available (CRITICAL for save/load persistence!)
        if let Some(genome) = self.current_genome.write().as_mut() {
            if let Some(area) = genome.cortical_areas.get_mut(&cortical_id_typed) {
                trace!(
                    target: "feagi-services",
                    "[GENOME-UPDATE] Updating RuntimeGenome for area {}",
                    cortical_id
                );
                for (key, value) in &changes {
                    match key.as_str() {
                        "neuron_fire_threshold" | "firing_threshold" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("firing_threshold".to_string(), serde_json::json!(v));
                            }
                        }
                        "firing_threshold_limit" | "neuron_firing_threshold_limit" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_limit".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment_x" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_x".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment_y" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_y".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "firing_threshold_increment_z" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "firing_threshold_increment_z".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "leak_coefficient" | "neuron_leak_coefficient" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("leak_coefficient".to_string(), serde_json::json!(v));
                            }
                        }
                        "leak_variability" | "neuron_leak_variability" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("leak_variability".to_string(), serde_json::json!(v));
                            }
                        }
                        "neuron_constant_leak" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "neuron_constant_leak".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "refractory_period" | "neuron_refractory_period" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "refractory_period".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "snooze_period" | "neuron_snooze_period" => {
                            if let Some(v) = value.as_u64() {
                                // Converter expects "snooze_length" not "snooze_period"
                                area.properties.insert(
                                    "snooze_length".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "consecutive_fire_count" | "neuron_consecutive_fire_count" => {
                            if let Some(v) = value.as_u64() {
                                // Converter expects "consecutive_fire_cnt_max" not "consecutive_fire_count"
                                area.properties.insert(
                                    "consecutive_fire_cnt_max".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "postsynaptic_current" | "neuron_post_synaptic_potential" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "postsynaptic_current".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "postsynaptic_current_max" | "neuron_post_synaptic_potential_max" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "postsynaptic_current_max".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "plasticity_constant" | "neuron_plasticity_constant" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "plasticity_constant".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "degeneration" | "neuron_degeneracy_coefficient" => {
                            if let Some(v) = value.as_f64() {
                                area.properties
                                    .insert("degeneration".to_string(), serde_json::json!(v));
                            }
                        }
                        "psp_uniform_distribution" | "neuron_psp_uniform_distribution" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "psp_uniform_distribution".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "mp_driven_psp" | "neuron_mp_driven_psp" => {
                            if let Some(v) = value.as_bool() {
                                area.properties
                                    .insert("mp_driven_psp".to_string(), serde_json::json!(v));
                                info!(
                                    target: "feagi-services",
                                    "[GENOME-UPDATE] Updated mp_driven_psp={} in RuntimeGenome for area {}",
                                    v, cortical_id
                                );
                            } else {
                                warn!(
                                    target: "feagi-services",
                                    "[GENOME-UPDATE] Failed to update mp_driven_psp: value is not a bool (got {:?})",
                                    value
                                );
                            }
                        }
                        "mp_charge_accumulation" | "neuron_mp_charge_accumulation" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "mp_charge_accumulation".to_string(),
                                    serde_json::json!(v),
                                );
                            } else {
                                warn!(
                                    target: "feagi-services",
                                    "[GENOME-UPDATE] mp_charge_accumulation not stored: value must be JSON boolean, got {:?} (area {})",
                                    value,
                                    cortical_id
                                );
                            }
                        }
                        "neuron_excitability" => {
                            if let Some(v) = value.as_f64() {
                                area.properties.insert(
                                    "neuron_excitability".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "init_lifespan" | "neuron_init_lifespan" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "init_lifespan".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "lifespan_growth_rate" | "neuron_lifespan_growth_rate" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "lifespan_growth_rate".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "longterm_mem_threshold" | "neuron_longterm_mem_threshold" => {
                            if let Some(v) = value.as_u64() {
                                area.properties.insert(
                                    "longterm_mem_threshold".to_string(),
                                    serde_json::json!(v as u32),
                                );
                            }
                        }
                        "temporal_depth" => {
                            if let Some(v) = value.as_u64() {
                                if v == 0 {
                                    warn!(
                                        target: "feagi-services",
                                        "[GENOME-UPDATE] Ignoring temporal_depth=0 for area {} (temporal_depth must be >= 1)",
                                        cortical_id
                                    );
                                } else {
                                    area.properties.insert(
                                        "temporal_depth".to_string(),
                                        serde_json::json!(v as u32),
                                    );
                                }
                            }
                        }
                        "mp_learning_enabled" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "mp_learning_enabled".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        // Validated up front by validate_mp_encoding_update.
                        "mp_change_mode"
                        | "mp_delta_quantization"
                        | "mp_ratio_quantization"
                        | "memory_neuron_cap"
                        | "ltm_eviction"
                        | "replay_trigger"
                        | "capture_max_bursts" => {
                            area.properties.insert(key.clone(), value.clone());
                        }
                        "firing_threshold_increment" | "neuron_fire_threshold_increment" => {
                            // Converter expects separate x, y, z properties, not an array
                            if let Some(arr) = value.as_array() {
                                if arr.len() == 3 {
                                    if let (Some(x), Some(y), Some(z)) =
                                        (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64())
                                    {
                                        area.properties.insert(
                                            "firing_threshold_increment_x".to_string(),
                                            serde_json::json!(x),
                                        );
                                        area.properties.insert(
                                            "firing_threshold_increment_y".to_string(),
                                            serde_json::json!(y),
                                        );
                                        area.properties.insert(
                                            "firing_threshold_increment_z".to_string(),
                                            serde_json::json!(z),
                                        );
                                    }
                                }
                            } else if let Some(obj) = value.as_object() {
                                // Convert {x, y, z} to separate properties
                                if let (Some(x), Some(y), Some(z)) = (
                                    obj.get("x").and_then(|v| v.as_f64()),
                                    obj.get("y").and_then(|v| v.as_f64()),
                                    obj.get("z").and_then(|v| v.as_f64()),
                                ) {
                                    area.properties.insert(
                                        "firing_threshold_increment_x".to_string(),
                                        serde_json::json!(x),
                                    );
                                    area.properties.insert(
                                        "firing_threshold_increment_y".to_string(),
                                        serde_json::json!(y),
                                    );
                                    area.properties.insert(
                                        "firing_threshold_increment_z".to_string(),
                                        serde_json::json!(z),
                                    );
                                }
                            } else if let Some(v) = value.as_f64() {
                                // Scalar: apply uniformly to all three axes
                                area.properties.insert(
                                    "firing_threshold_increment_x".to_string(),
                                    serde_json::json!(v),
                                );
                                area.properties.insert(
                                    "firing_threshold_increment_y".to_string(),
                                    serde_json::json!(v),
                                );
                                area.properties.insert(
                                    "firing_threshold_increment_z".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "burst_engine_active" => {
                            if let Some(v) = value.as_bool() {
                                area.properties.insert(
                                    "burst_engine_active".to_string(),
                                    serde_json::json!(v),
                                );
                            }
                        }
                        "rate_modulated_leak" => {
                            area.properties
                                .insert("rate_modulated_leak".to_string(), value.clone());
                        }
                        "visualization_voxel_granularity" => {
                            // Only store if != 1x1x1 (default), delete if set to 1x1x1
                            // Handle both integer and float JSON values
                            if let Some(arr) = value.as_array() {
                                if arr.len() == 3 {
                                    // Try to parse as integers (u64) or floats (f64), then convert to u32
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
                                        let x_u32 = x as u32;
                                        let y_u32 = y as u32;
                                        let z_u32 = z as u32;

                                        // Default is 1x1x1 - only store if different
                                        if x_u32 == 1 && y_u32 == 1 && z_u32 == 1 {
                                            // Remove override (return to default)
                                            area.properties
                                                .remove("visualization_voxel_granularity");
                                        } else {
                                            // Store override (non-default value) as integer array
                                            area.properties.insert(
                                                "visualization_voxel_granularity".to_string(),
                                                serde_json::json!([x_u32, y_u32, z_u32]),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            } else {
                warn!(
                    target: "feagi-services",
                    "[GENOME-UPDATE] WARNING: Cortical area {} not found in RuntimeGenome - property updates will not persist to saved genome!",
                    cortical_id
                );
            }
        } else {
            warn!(
                target: "feagi-services",
                "[GENOME-UPDATE] WARNING: No RuntimeGenome loaded - property updates will not persist to saved genome!"
            );
        }

        // Update ConnectomeManager metadata for consistency
        {
            let mut manager = self.connectome.write();
            let area = manager
                .get_cortical_area_mut(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;

            // Update BDU metadata fields
            for (key, value) in &changes {
                match key.as_str() {
                    "neuron_fire_threshold" | "firing_threshold" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "firing_threshold".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "firing_threshold_limit" | "neuron_firing_threshold_limit" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "firing_threshold_limit".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "leak_coefficient" | "neuron_leak_coefficient" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "leak_coefficient".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "leak_variability" | "neuron_leak_variability" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "leak_variability".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "neuron_constant_leak" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "neuron_constant_leak".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "refractory_period" | "neuron_refractory_period" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "refractory_period".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "snooze_period" | "neuron_snooze_period" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "snooze_period".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "consecutive_fire_count" | "neuron_consecutive_fire_count" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "consecutive_fire_limit".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "plasticity_constant" | "neuron_plasticity_constant" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "plasticity_constant".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "degeneration" | "neuron_degeneracy_coefficient" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut("degeneration".to_string(), serde_json::json!(v));
                        }
                    }
                    "postsynaptic_current" | "neuron_post_synaptic_potential" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "postsynaptic_current".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "postsynaptic_current_max" | "neuron_post_synaptic_potential_max" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "postsynaptic_current_max".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "psp_uniform_distribution" | "neuron_psp_uniform_distribution" => {
                        if let Some(v) = value.as_bool() {
                            area.add_property_mut(
                                "psp_uniform_distribution".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "mp_driven_psp" | "neuron_mp_driven_psp" => {
                        if let Some(v) = value.as_bool() {
                            area.add_property_mut(
                                "mp_driven_psp".to_string(),
                                serde_json::json!(v),
                            );
                            info!(
                                target: "feagi-services",
                                "[CONNECTOME-UPDATE] Updated mp_driven_psp={} in ConnectomeManager for area {}",
                                v, cortical_id
                            );
                        }
                    }
                    "mp_charge_accumulation" | "neuron_mp_charge_accumulation" => {
                        if let Some(v) = value.as_bool() {
                            area.add_property_mut(
                                "mp_charge_accumulation".to_string(),
                                serde_json::json!(v),
                            );
                        } else {
                            warn!(
                                target: "feagi-services",
                                "[CONNECTOME-UPDATE] mp_charge_accumulation not applied: value must be JSON boolean, got {:?} (area {})",
                                value,
                                cortical_id
                            );
                        }
                    }
                    "excitability" | "neuron_excitability" => {
                        if let Some(v) = value.as_f64() {
                            area.add_property_mut(
                                "neuron_excitability".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "init_lifespan" | "neuron_init_lifespan" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "init_lifespan".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "lifespan_growth_rate" | "neuron_lifespan_growth_rate" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "lifespan_growth_rate".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "longterm_mem_threshold" | "neuron_longterm_mem_threshold" => {
                        if let Some(v) = value.as_u64() {
                            area.add_property_mut(
                                "longterm_mem_threshold".to_string(),
                                serde_json::json!(v as u32),
                            );
                        }
                    }
                    "firing_threshold_increment" | "neuron_fire_threshold_increment" => {
                        // Accept array [x, y, z], object {x, y, z}, or scalar (uniform)
                        if let Some(arr) = value.as_array() {
                            if arr.len() == 3 {
                                let x = arr[0].as_f64().unwrap_or(0.0);
                                let y = arr[1].as_f64().unwrap_or(0.0);
                                let z = arr[2].as_f64().unwrap_or(0.0);

                                area.add_property_mut(
                                    "firing_threshold_increment_x".to_string(),
                                    serde_json::json!(x),
                                );
                                area.add_property_mut(
                                    "firing_threshold_increment_y".to_string(),
                                    serde_json::json!(y),
                                );
                                area.add_property_mut(
                                    "firing_threshold_increment_z".to_string(),
                                    serde_json::json!(z),
                                );
                            }
                        } else if let Some(obj) = value.as_object() {
                            // Convert {x, y, z} to individual properties
                            let x = obj.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                            let y = obj.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                            let z = obj.get("z").and_then(|v| v.as_f64()).unwrap_or(0.0);

                            area.add_property_mut(
                                "firing_threshold_increment_x".to_string(),
                                serde_json::json!(x),
                            );
                            area.add_property_mut(
                                "firing_threshold_increment_y".to_string(),
                                serde_json::json!(y),
                            );
                            area.add_property_mut(
                                "firing_threshold_increment_z".to_string(),
                                serde_json::json!(z),
                            );
                        } else if let Some(v) = value.as_f64() {
                            // Scalar: apply uniformly to all three axes
                            area.add_property_mut(
                                "firing_threshold_increment_x".to_string(),
                                serde_json::json!(v),
                            );
                            area.add_property_mut(
                                "firing_threshold_increment_y".to_string(),
                                serde_json::json!(v),
                            );
                            area.add_property_mut(
                                "firing_threshold_increment_z".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    "burst_engine_active" => {
                        if let Some(v) = value.as_bool() {
                            area.add_property_mut(
                                "burst_engine_active".to_string(),
                                serde_json::json!(v),
                            );
                        }
                    }
                    _ => {}
                }
            }
            manager.refresh_cortical_area_hashes(true, false);
        }

        // If memory-related parameters were updated, immediately apply them to the runtime
        // plasticity subsystem (and FireLedger tracking), otherwise changes only take effect after save+reload.
        //
        // BV behavior observed:
        // - Update via API updates RuntimeGenome + ConnectomeManager
        // - PlasticityService keeps running with the old temporal_depth/lifecycle config until genome reload
        //
        // This block re-registers the memory area configuration in the live executor.
        // When the change alters the area's pattern shape, neurons that no longer fit go first.
        #[allow(unused_mut)]
        let mut memory_neurons_removed: Option<crate::types::MemoryNeuronsRemoved> = None;
        #[cfg(feature = "plasticity")]
        {
            let memory_param_changed = changes.keys().any(|k| {
                matches!(
                    k.as_str(),
                    "init_lifespan"
                        | "neuron_init_lifespan"
                        | "lifespan_growth_rate"
                        | "neuron_lifespan_growth_rate"
                        | "longterm_mem_threshold"
                        | "neuron_longterm_mem_threshold"
                        | "temporal_depth"
                        | "mp_learning_enabled"
                        | "mp_change_mode"
                        | "mp_delta_quantization"
                        | "mp_ratio_quantization"
                        | "memory_neuron_cap"
                        | "ltm_eviction"
                        | "replay_trigger"
                )
            });

            if memory_param_changed {
                use feagi_evolutionary::extract_memory_properties;
                use feagi_npu_plasticity::PlasticityExecutor;

                let mut manager = self.connectome.write();
                if let Some(area) = manager.get_cortical_area(&cortical_id_typed) {
                    if let Some(mem_props) = extract_memory_properties(&area.properties) {
                        let mp_mode =
                            feagi_brain_development::memory_mp_mode(&area.properties, &mem_props);
                        // Ensure upstream tracking is consistent with current mappings before re-registering.
                        let _ = manager
                            .refresh_upstream_cortical_areas_from_mappings(&cortical_id_typed);

                        // Update FireLedger upstream tracking for this memory area (monotonic-increase).
                        // Note: FireLedger track_area is an *exact* setting; this uses max(existing, desired)
                        // to avoid shrinking windows that may be required elsewhere (e.g., other memory areas).
                        if let Some(npu_arc) = manager.get_npu().cloned() {
                            if let Ok(mut npu) = npu_arc.lock() {
                                let upstream_areas = manager
                                    .get_episodic_memory_upstream_cortical_areas(
                                        &cortical_id_typed,
                                    );
                                let existing_configs = npu.get_all_fire_ledger_configs();
                                let desired = mem_props.temporal_depth as usize;

                                for upstream_idx in upstream_areas.iter().copied() {
                                    let existing = existing_configs
                                        .iter()
                                        .find(|(idx, _)| *idx == upstream_idx)
                                        .map(|(_, w)| *w)
                                        .unwrap_or(0);
                                    let resolved = existing.max(desired);
                                    if resolved != existing {
                                        if let Err(e) =
                                            npu.configure_fire_ledger_window(upstream_idx, resolved)
                                        {
                                            warn!(
                                                target: "feagi-services",
                                                "[GENOME-UPDATE] Failed to configure FireLedger window for upstream idx={} (requested={}): {}",
                                                upstream_idx,
                                                resolved,
                                                e
                                            );
                                        }
                                    }
                                }
                            } else {
                                warn!(target: "feagi-services", "[GENOME-UPDATE] Failed to lock NPU for FireLedger update");
                            }
                        }

                        manager.sync_memory_associative_lif_params(&cortical_id_typed);

                        // Re-register memory area config in PlasticityExecutor so temporal_depth/lifecycle changes apply immediately.
                        if let Some(executor) = manager.get_plasticity_executor() {
                            if let Ok(exec) = executor.lock() {
                                let upstream_areas = manager
                                    .get_episodic_memory_upstream_cortical_areas(
                                        &cortical_id_typed,
                                    );
                                // Re-registering replaces the area's settings only; the
                                // plasticity service keeps the area's existing neurons unless
                                // the pattern shape changed (depth, upstream set, MP mode).
                                let lifecycle_config =
                                    feagi_brain_development::memory_lifecycle_config(&mem_props);

                                if let Ok(mode) = &mp_mode {
                                    let shape = feagi_npu_plasticity::MemoryAreaShape::new(
                                        mem_props.temporal_depth,
                                        upstream_areas.clone(),
                                        *mode,
                                    );
                                    let purge = exec
                                        .purge_memory_neurons_outside_shape(cortical_idx, &shape);
                                    if purge.removed > 0 {
                                        let reason = purge
                                            .reasons
                                            .iter()
                                            .map(|(key, n)| format!("{key} x{n}"))
                                            .collect::<Vec<_>>()
                                            .join(", ");
                                        memory_neurons_removed =
                                            Some(crate::types::MemoryNeuronsRemoved {
                                                count: purge.removed,
                                                long_term: purge.removed_long_term,
                                                reasons: purge.reasons,
                                                reason: format!(
                                                    "pattern shape changed (temporal depth, upstream set or MP encoding); neurons that no longer fit were removed: {reason}"
                                                ),
                                            });
                                    }
                                }

                                match mp_mode {
                                    Ok(mp_mode) => exec.register_memory_area(
                                        cortical_idx,
                                        cortical_id.to_string(),
                                        mem_props.temporal_depth,
                                        upstream_areas,
                                        Some(lifecycle_config),
                                        mp_mode,
                                    ),
                                    Err(e) => warn!(
                                        target: "feagi-services",
                                        "[GENOME-UPDATE] Memory area {} not re-registered: {}",
                                        cortical_id,
                                        e
                                    ),
                                }
                            } else {
                                warn!(target: "feagi-services", "[GENOME-UPDATE] Failed to lock PlasticityExecutor for memory-area update");
                            }
                        }
                    }
                }
            }
        }

        info!(target: "feagi-services", "[FAST-UPDATE] Parameter update complete");

        // Return updated info
        let mut info = self.get_cortical_area_info(cortical_id).await?;
        info.memory_neurons_removed = memory_neurons_removed;
        Ok(info)
    }

    /// Update IO coding parameters and remap the cortical ID.
    ///
    /// This updates both RuntimeGenome and ConnectomeManager, preserving cortical_idx.
    fn apply_io_coding_update(
        &self,
        cortical_id: &CorticalID,
        cortical_id_str: &str,
        changes: &HashMap<String, Value>,
    ) -> ServiceResult<CorticalID> {
        let new_cortical_id_str = changes
            .get("new_cortical_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ServiceError::InvalidInput(
                    "new_cortical_id is required when updating IO coding parameters".to_string(),
                )
            })?;
        let _new_cortical_id = CorticalID::try_from_base_64(new_cortical_id_str).map_err(|e| {
            ServiceError::InvalidInput(format!(
                "Invalid new_cortical_id '{}': {}",
                new_cortical_id_str, e
            ))
        })?;

        let bytes = cortical_id.as_bytes();
        let is_input = bytes[0] == b'i';
        let is_output = bytes[0] == b'o';
        if !is_input && !is_output {
            return Err(ServiceError::InvalidInput(
                "IO coding updates only apply to IPU/OPU cortical areas".to_string(),
            ));
        }

        let current_flag = cortical_id.extract_io_data_flag().map_err(|e| {
            ServiceError::InvalidInput(format!(
                "Unable to decode IO configuration from cortical ID '{}': {}",
                cortical_id_str, e
            ))
        })?;

        let parse_frame = |raw: &str| -> Option<FrameChangeHandling> {
            let lower = raw.trim().to_ascii_lowercase();
            match lower.as_str() {
                "absolute" => Some(FrameChangeHandling::Absolute),
                "incremental" => Some(FrameChangeHandling::Incremental),
                _ => None,
            }
        };
        let parse_positioning = |raw: &str| -> Option<PercentageNeuronPositioning> {
            let lower = raw.trim().to_ascii_lowercase();
            match lower.as_str() {
                "linear" => Some(PercentageNeuronPositioning::Linear),
                "fractional" => Some(PercentageNeuronPositioning::Fractional),
                _ => None,
            }
        };
        let parse_signage = |raw: &str| -> Option<bool> {
            let lower = raw.trim().to_ascii_lowercase();
            if lower.contains("unsigned") {
                Some(false)
            } else if lower.contains("signed") {
                Some(true)
            } else {
                None
            }
        };

        let requested_signage = changes.get("coding_signage").and_then(|v| v.as_str());
        let requested_behavior = changes.get("coding_behavior").and_then(|v| v.as_str());
        let requested_type = changes.get("coding_type").and_then(|v| v.as_str());

        let new_flag = match current_flag {
            IOCorticalAreaConfigurationFlag::Percentage(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(false);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::Percentage2D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(false);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage2D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage2D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::Percentage3D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(false);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage3D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage3D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::Percentage4D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(false);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage4D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage4D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::SignedPercentage(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(true);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::SignedPercentage2D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(true);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage2D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage2D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::SignedPercentage3D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(true);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage3D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage3D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::SignedPercentage4D(frame, positioning) => {
                let signed = requested_signage.and_then(parse_signage).unwrap_or(true);
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                let new_positioning = requested_type
                    .and_then(parse_positioning)
                    .unwrap_or(positioning);
                if signed {
                    IOCorticalAreaConfigurationFlag::SignedPercentage4D(new_frame, new_positioning)
                } else {
                    IOCorticalAreaConfigurationFlag::Percentage4D(new_frame, new_positioning)
                }
            }
            IOCorticalAreaConfigurationFlag::CartesianPlane(frame) => {
                if let Some(signage) = requested_signage {
                    if !signage.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_signage not supported for CartesianPlane".to_string(),
                        ));
                    }
                }
                if let Some(coding_type) = requested_type {
                    if !coding_type.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_type not supported for CartesianPlane".to_string(),
                        ));
                    }
                }
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                IOCorticalAreaConfigurationFlag::CartesianPlane(new_frame)
            }
            IOCorticalAreaConfigurationFlag::Misc(frame) => {
                if let Some(signage) = requested_signage {
                    if !signage.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_signage not supported for Misc".to_string(),
                        ));
                    }
                }
                if let Some(coding_type) = requested_type {
                    if !coding_type.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_type not supported for Misc".to_string(),
                        ));
                    }
                }
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                IOCorticalAreaConfigurationFlag::Misc(new_frame)
            }
            IOCorticalAreaConfigurationFlag::PoseEstimation(frame, schema) => {
                if let Some(signage) = requested_signage {
                    if !signage.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_signage not supported for PoseEstimation".to_string(),
                        ));
                    }
                }
                if let Some(coding_type) = requested_type {
                    if !coding_type.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_type not supported for PoseEstimation".to_string(),
                        ));
                    }
                }
                let new_frame = requested_behavior.and_then(parse_frame).unwrap_or(frame);
                IOCorticalAreaConfigurationFlag::PoseEstimation(new_frame, schema)
            }
            IOCorticalAreaConfigurationFlag::Boolean => {
                if let Some(signage) = requested_signage {
                    if !signage.trim().eq_ignore_ascii_case("boolean")
                        && !signage.trim().eq_ignore_ascii_case("not applicable")
                    {
                        return Err(ServiceError::InvalidInput(
                            "coding_signage not supported for Boolean".to_string(),
                        ));
                    }
                }
                if let Some(coding_type) = requested_type {
                    if !coding_type.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_type not supported for Boolean".to_string(),
                        ));
                    }
                }
                if let Some(behavior) = requested_behavior {
                    if !behavior.trim().eq_ignore_ascii_case("not applicable") {
                        return Err(ServiceError::InvalidInput(
                            "coding_behavior not supported for Boolean".to_string(),
                        ));
                    }
                }
                IOCorticalAreaConfigurationFlag::Boolean
            }
        };

        let unit_identifier = [bytes[1], bytes[2], bytes[3]];
        let cortical_subunit_index = cortical_id.io_cortical_sub_unit_index();
        let cortical_unit_index = cortical_id.io_cortical_unit_index();
        let computed_id = new_flag.as_io_cortical_id(
            is_input,
            unit_identifier,
            cortical_unit_index,
            cortical_subunit_index,
        );

        if computed_id.as_base_64() != new_cortical_id_str {
            return Err(ServiceError::InvalidInput(format!(
                "new_cortical_id '{}' does not match computed ID '{}'",
                new_cortical_id_str,
                computed_id.as_base_64()
            )));
        }
        info!(
            target: "feagi-services",
            "[IO-CODING] Remapping cortical ID {} -> {}",
            cortical_id.as_base_64(),
            computed_id.as_base_64()
        );

        let new_cortical_type = if is_input {
            CorticalAreaType::BrainInput(new_flag)
        } else {
            CorticalAreaType::BrainOutput(new_flag)
        };

        // Update RuntimeGenome if available
        if let Some(genome) = self.current_genome.write().as_mut() {
            let mut area = genome.cortical_areas.remove(cortical_id).ok_or_else(|| {
                ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.as_base_64(),
                }
            })?;
            area.cortical_id = computed_id;
            area.cortical_type = new_cortical_type;
            genome.cortical_areas.insert(computed_id, area);

            for region in genome.brain_regions.values_mut() {
                if region.cortical_areas.remove(cortical_id) {
                    region.cortical_areas.insert(computed_id);
                }
            }

            let old_id_str = cortical_id.as_base_64();
            let new_id_str = computed_id.as_base_64();
            for area in genome.cortical_areas.values_mut() {
                if let Some(mapping) = area
                    .properties
                    .get_mut("cortical_mapping_dst")
                    .and_then(|v| v.as_object_mut())
                {
                    if let Some(value) = mapping.remove(&old_id_str) {
                        mapping.insert(new_id_str.clone(), value);
                    }
                }
            }
        }

        // Update ConnectomeManager (runtime only; keep NPU registry unchanged)
        {
            let mut manager = self.connectome.write();
            manager.rename_cortical_area_id_with_options(
                cortical_id,
                computed_id,
                new_cortical_type,
                false,
            )?;
        }

        // Refresh burst runner cache to propagate updated cortical_id mapping.
        self.refresh_burst_runner_cache();

        Ok(computed_id)
    }

    /// Update the unit index (group_id) for an IO cortical area and remap the cortical ID.
    ///
    /// This updates both RuntimeGenome and ConnectomeManager, preserving cortical_idx.
    fn apply_unit_index_update(
        &self,
        cortical_id: &CorticalID,
        cortical_id_str: &str,
        changes: &HashMap<String, Value>,
    ) -> ServiceResult<CorticalID> {
        let new_group_id_value = changes.get("group_id").ok_or_else(|| {
            ServiceError::InvalidInput("group_id is required for unit index update".to_string())
        })?;
        let new_group_id: u16 = if let Some(value) = new_group_id_value.as_u64() {
            value
                .try_into()
                .map_err(|_| ServiceError::InvalidInput("group_id out of range".to_string()))?
        } else if let Some(value) = new_group_id_value.as_f64() {
            if value.fract() != 0.0 {
                return Err(ServiceError::InvalidInput(
                    "group_id must be an integer".to_string(),
                ));
            }
            let as_u64 = value as u64;
            as_u64
                .try_into()
                .map_err(|_| ServiceError::InvalidInput("group_id out of range".to_string()))?
        } else if let Some(raw) = new_group_id_value.as_str() {
            raw.parse::<u16>().map_err(|_| {
                ServiceError::InvalidInput("group_id must be an integer".to_string())
            })?
        } else {
            return Err(ServiceError::InvalidInput(
                "group_id must be an integer".to_string(),
            ));
        };

        let renamed = self.apply_io_group_moves(&[(*cortical_id, new_group_id)])?;
        let _ = cortical_id_str;
        Ok(renamed
            .first()
            .map(|(_, new_id)| *new_id)
            .unwrap_or(*cortical_id))
    }

    /// The cortical id an IO area takes when it moves to `new_group_id`. Only the unit index
    /// changes; the unit identifier, data flag and sub-unit index stay.
    fn io_id_for_group(cortical_id: &CorticalID, new_group_id: u16) -> ServiceResult<CorticalID> {
        let bytes = cortical_id.as_bytes();
        let is_input = bytes[0] == b'i';
        let is_output = bytes[0] == b'o';
        if !is_input && !is_output {
            return Err(ServiceError::Conflict(format!(
                "Cortical area {} is not an IPU/OPU area; only IO areas have a group number",
                cortical_id.as_base_64()
            )));
        }
        let current_flag = cortical_id.extract_io_data_flag().map_err(|e| {
            ServiceError::Conflict(format!(
                "Unable to decode IO configuration from cortical ID '{}': {}",
                cortical_id.as_base_64(),
                e
            ))
        })?;
        Ok(current_flag.as_io_cortical_id(
            is_input,
            [bytes[1], bytes[2], bytes[3]],
            CorticalUnitIndex::from(new_group_id),
            cortical_id.io_cortical_sub_unit_index(),
        ))
    }

    /// Move IO cortical areas to new group (unit) numbers atomically.
    ///
    /// `moves` is `(cortical id, new group number)`. Returns `(old id, new id)` for every area
    /// whose id changed. All checks run before any write: every source must exist (in the
    /// connectome and, when a genome is loaded, in the genome store) and be an IO area, and every
    /// new id must be free once the batch's own sources are removed, so two areas may swap groups.
    /// A failed check returns `ServiceError::Conflict` and leaves the genome, the connectome and
    /// the NPU untouched.
    ///
    /// Holds the genome and connectome write locks together (the NPU lock is taken inside the
    /// connectome call). Neuron indices do not change, so synapses, weights, plasticity and
    /// memory state stay; nothing is regrown. Every id-bearing reference follows the rename:
    /// mapping destinations and rule fields, memory twins, region membership and IO lists,
    /// classifier links, the NPU's id tables and the StateManager per-area stats.
    ///
    /// Why the old path passed `update_npu_registry=false` is not recorded in the code or its
    /// history; the NPU re-key now happens here, in the same step, so that flag is not needed.
    pub fn apply_io_group_moves(
        &self,
        moves: &[(CorticalID, u16)],
    ) -> ServiceResult<Vec<(CorticalID, CorticalID)>> {
        let mut seen: std::collections::HashSet<CorticalID> = std::collections::HashSet::new();
        let mut planned: Vec<(CorticalID, CorticalID, u16)> = Vec::with_capacity(moves.len());
        for (old_id, group) in moves {
            if !seen.insert(*old_id) {
                return Err(ServiceError::Conflict(format!(
                    "Cortical area {} appears more than once in the request",
                    old_id.as_base_64()
                )));
            }
            planned.push((*old_id, Self::io_id_for_group(old_id, *group)?, *group));
        }
        let changed: Vec<(CorticalID, CorticalID)> = planned
            .iter()
            .filter(|(old_id, new_id, _)| old_id != new_id)
            .map(|(old_id, new_id, _)| (*old_id, *new_id))
            .collect();

        // Lock order (see `feagi_services::lock_order`): genome, then connectome (which takes the
        // NPU and the state manager inside).
        let mut genome_guard = self.current_genome.write();
        let mut manager = self.connectome.write();

        // Validate everything before the first write.
        let renamed_sources: std::collections::HashSet<CorticalID> =
            changed.iter().map(|(old_id, _)| *old_id).collect();
        let mut targets: std::collections::HashSet<CorticalID> = std::collections::HashSet::new();
        for (old_id, _, _) in &planned {
            if manager.get_cortical_area(old_id).is_none() {
                return Err(ServiceError::Conflict(format!(
                    "Cortical area {} does not exist",
                    old_id.as_base_64()
                )));
            }
            if let Some(genome) = genome_guard.as_ref() {
                if !genome.cortical_areas.contains_key(old_id) {
                    return Err(ServiceError::Conflict(format!(
                        "Cortical area {} is not in the genome",
                        old_id.as_base_64()
                    )));
                }
            }
        }
        for (old_id, new_id) in &changed {
            if !targets.insert(*new_id) {
                return Err(ServiceError::Conflict(format!(
                    "Two areas would take id {}",
                    new_id.as_base_64()
                )));
            }
            let occupied = manager.get_cortical_area(new_id).is_some()
                || genome_guard
                    .as_ref()
                    .is_some_and(|genome| genome.cortical_areas.contains_key(new_id));
            if occupied && !renamed_sources.contains(new_id) {
                return Err(ServiceError::Conflict(format!(
                    "Group number of {} is taken: area {} already exists",
                    old_id.as_base_64(),
                    new_id.as_base_64()
                )));
            }
        }

        info!(
            target: "feagi-services",
            "[UNIT-INDEX] Moving {} IO area(s) to new group numbers",
            changed.len()
        );

        // Genome store first: it checks before it changes, and it is exactly undone by the
        // inverse rename if the live connectome then refuses.
        if let Some(genome) = genome_guard.as_mut() {
            feagi_evolutionary::rename_runtime_genome_areas(genome, &changed)
                .map_err(|e| ServiceError::Conflict(e.to_string()))?;
        }
        if let Err(error) = manager.rename_cortical_areas(&changed) {
            if let Some(genome) = genome_guard.as_mut() {
                let inverse: Vec<(CorticalID, CorticalID)> = changed
                    .iter()
                    .map(|(old_id, new_id)| (*new_id, *old_id))
                    .collect();
                if let Err(restore_error) =
                    feagi_evolutionary::rename_runtime_genome_areas(genome, &inverse)
                {
                    error!(
                        target: "feagi-services",
                        "[UNIT-INDEX] Failed to restore genome ids after a refused move: {}",
                        restore_error
                    );
                }
            }
            return Err(ServiceError::Conflict(error.to_string()));
        }
        // Pending scheduled stimuli follow their areas. Lock order: genome, connectome, burst
        // runner handle, then the schedule store's own (leaf) mutex; the burst loop takes only
        // the NPU and that leaf. A held sensor frame (one burst long) is not re-keyed: the loop
        // drops it when the hold-enabled set is refreshed below.
        if let Some(ref burst_runner) = self.burst_runner {
            burst_runner
                .read()
                .stimulus_schedules()
                .rename_areas(&changed);
        }
        for (_, new_id, group) in &planned {
            if let Some(genome) = genome_guard.as_mut() {
                if let Some(area) = genome.cortical_areas.get_mut(new_id) {
                    area.properties
                        .insert("group_id".to_string(), serde_json::json!(group));
                }
            }
            if let Some(area) = manager.get_cortical_area_mut(new_id) {
                area.properties
                    .insert("group_id".to_string(), serde_json::json!(group));
            }
        }
        drop(manager);
        drop(genome_guard);

        // Refresh burst runner cache to propagate updated cortical_id mapping.
        self.refresh_burst_runner_cache();
        Ok(changed)
    }

    /// Fastest path: Update only metadata without affecting neurons/synapses
    ///
    /// Performance: ~1ms (metadata changes only)
    async fn update_metadata_only(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services", "[METADATA-UPDATE] Metadata-only update for {}", cortical_id);
        let needs_burst_cache_refresh = changes.contains_key("visualization_voxel_granularity")
            || changes.contains_key(SENSORY_HOLD_LAST_FRAME_PROPERTY);
        let mut properties_changed = false;
        let mut geometry_changed = false;
        for key in changes.keys() {
            match key.as_str() {
                "coordinates_3d" | "coordinate_3d" | "coordinates" | "position"
                | "coordinate_2d" | "coordinates_2d" => {
                    geometry_changed = true;
                }
                "cortical_name" | "name" | "visible" | "visualization_voxel_granularity" => {
                    properties_changed = true;
                }
                _ => {
                    properties_changed = true;
                }
            }
        }

        // Convert cortical_id to CorticalID
        let cortical_id_typed =
            feagi_evolutionary::string_to_cortical_id(cortical_id).map_err(|e| {
                ServiceError::InvalidInput(format!("Invalid cortical ID '{}': {}", cortical_id, e))
            })?;
        let mut effective_cortical_id = cortical_id_typed;
        let mut effective_cortical_id_str = cortical_id.to_string();

        let has_coding_update = changes.contains_key("coding_signage")
            || changes.contains_key("coding_behavior")
            || changes.contains_key("coding_type")
            || changes.contains_key("new_cortical_id");
        if has_coding_update {
            let new_id = self.apply_io_coding_update(&cortical_id_typed, cortical_id, &changes)?;
            effective_cortical_id = new_id;
            effective_cortical_id_str = new_id.as_base_64();
        }

        // Check the changes on copies of both records before anything is written: every
        // error comes from `changes` alone, so what passes here cannot fail below. The
        // connectome is written first, the genome after.
        let genome_has_area = self
            .current_genome
            .read()
            .as_ref()
            .is_some_and(|genome| genome.cortical_areas.contains_key(&effective_cortical_id));
        {
            let manager = self.connectome.read();
            let mut area = manager
                .get_cortical_area(&effective_cortical_id)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: effective_cortical_id_str.clone(),
                })?
                .clone();
            apply_metadata_changes(&mut area, &changes, "CONNECTOME")?;
        }

        // Update ConnectomeManager metadata
        {
            let mut manager = self.connectome.write();
            let area = manager
                .get_cortical_area_mut(&effective_cortical_id)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: effective_cortical_id_str.clone(),
                })?;
            apply_metadata_changes(area, &changes, "CONNECTOME")?;
            manager.refresh_cortical_area_hashes(properties_changed, geometry_changed);
        }

        // Update RuntimeGenome if available
        if genome_has_area {
            if let Some(genome) = self.current_genome.write().as_mut() {
                if let Some(area) = genome.cortical_areas.get_mut(&effective_cortical_id) {
                    apply_metadata_changes(area, &changes, "GENOME")?;
                }
            }
        }

        // Refresh burst runner cache so the NPU aggregation path immediately uses new granularity.
        if needs_burst_cache_refresh {
            self.refresh_burst_runner_cache();
        }

        info!(target: "feagi-services", "[METADATA-UPDATE] Metadata update complete");

        // Return updated info
        self.get_cortical_area_info(&effective_cortical_id_str)
            .await
    }

    /// Structural rebuild: For dimension/density changes requiring synapse rebuild
    ///
    /// Performance: ~100-200ms (localized to one area, not full brain)
    ///
    /// CRITICAL: This requires:
    /// 1. Deleting all neurons in the area
    /// 2. Deleting all incoming/outgoing synapses (automatic via neuron deletion)
    /// 3. Recreating neurons with new dimensions/density
    /// 4. Rebuilding synapses via cortical mapping
    async fn update_with_localized_rebuild(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(target: "feagi-services", "[STRUCTURAL-REBUILD] Localized rebuild for {}", cortical_id);

        // Validate cortical ID format
        let _cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        if changes.contains_key("group_id") && changes.len() == 1 {
            let new_id =
                self.apply_unit_index_update(&_cortical_id_typed, cortical_id, &changes)?;
            return self.get_cortical_area_info(&new_id.as_base_64()).await;
        }

        // Must run on blocking thread due to heavy ConnectomeManager operations
        let connectome = Arc::clone(&self.connectome);
        let genome_store = Arc::clone(&self.current_genome);
        let cortical_id_owned = cortical_id.to_string();
        let burst_runner_clone = self.burst_runner.clone();

        tokio::task::spawn_blocking(move || {
            Self::do_localized_rebuild(
                &cortical_id_owned,
                changes,
                connectome,
                genome_store,
                burst_runner_clone,
            )
        })
        .await
        .map_err(|e| ServiceError::Backend(format!("Rebuild task panicked: {}", e)))?
    }

    /// Perform localized rebuild (blocking operation)
    fn do_localized_rebuild(
        cortical_id: &str,
        changes: HashMap<String, Value>,
        connectome: Arc<RwLock<ConnectomeManager>>,
        genome_store: Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
        burst_runner: Option<Arc<RwLock<BurstLoopRunner>>>,
    ) -> ServiceResult<CorticalAreaInfo> {
        info!(
            "[STRUCTURAL-REBUILD] Starting localized rebuild for {}",
            cortical_id
        );

        // Convert cortical_id to CorticalID
        let cortical_id_typed =
            feagi_evolutionary::string_to_cortical_id(cortical_id).map_err(|e| {
                ServiceError::InvalidInput(format!("Invalid cortical ID '{}': {}", cortical_id, e))
            })?;

        // Step 1: Update RuntimeGenome dimensions/density
        // Per-device dimensions re-derived from a plain resize of an IPU/OPU area (see below).
        //
        // The stored genome is not written here. The new record is staged on a copy, the
        // connectome is resized (step 3), and only then is the genome updated from the staged
        // copy, so a failure before that leaves the genome as it was.
        let original_area = {
            let genome_guard = genome_store.read();
            let genome = genome_guard
                .as_ref()
                .ok_or_else(|| ServiceError::Backend("No genome loaded".to_string()))?;
            genome
                .cortical_areas
                .get(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?
                .clone()
        };
        let mut staged_area = original_area.clone();
        let mut derived_per_device_dims: Option<Value> = None;
        let (old_dimensions, old_density, new_dimensions, new_density) = {
            let area = &mut staged_area;

            let old_dims = area.dimensions;
            let old_dens = area.neurons_per_voxel();

            // Apply dimensional changes.
            // For IO areas, dev_count scales the X axis only:
            // total = [per_device_x * dev_count, per_device_y, per_device_z].
            let parse_triplet = |value: &serde_json::Value| -> Option<(usize, usize, usize)> {
                if let Some(arr) = value.as_array() {
                    if arr.len() >= 3 {
                        return Some((
                            arr[0].as_u64().unwrap_or(1) as usize,
                            arr[1].as_u64().unwrap_or(1) as usize,
                            arr[2].as_u64().unwrap_or(1) as usize,
                        ));
                    }
                    return None;
                }
                value.as_object().map(|obj| {
                    (
                        obj.get("x").and_then(|v| v.as_u64()).unwrap_or(1) as usize,
                        obj.get("y").and_then(|v| v.as_u64()).unwrap_or(1) as usize,
                        obj.get("z").and_then(|v| v.as_u64()).unwrap_or(1) as usize,
                    )
                })
            };
            let parse_dev_count = |value: &serde_json::Value| -> Option<usize> {
                value
                    .as_u64()
                    .map(|n| n as usize)
                    .or_else(|| value.as_f64().map(|n| n as usize))
                    .or_else(|| value.as_str().and_then(|s| s.parse::<usize>().ok()))
                    .map(|n| n.max(1))
            };

            let has_per_device_update = changes.contains_key("cortical_dimensions_per_device");
            let has_dev_count_update = changes.contains_key("dev_count");
            if has_per_device_update || has_dev_count_update {
                let existing_dev_count = area
                    .properties
                    .get("dev_count")
                    .and_then(parse_dev_count)
                    .unwrap_or(1);
                let effective_dev_count = changes
                    .get("dev_count")
                    .and_then(parse_dev_count)
                    .unwrap_or(existing_dev_count);

                let per_device_dims = changes
                    .get("cortical_dimensions_per_device")
                    .and_then(parse_triplet)
                    .or_else(|| {
                        area.properties
                            .get("cortical_dimensions_per_device")
                            .and_then(parse_triplet)
                    })
                    .unwrap_or_else(|| {
                        let current = area.dimensions;
                        let per_x = (current.width as usize)
                            .checked_div(existing_dev_count)
                            .unwrap_or(current.width as usize);
                        (
                            per_x.max(1),
                            current.height as usize,
                            current.depth as usize,
                        )
                    });

                let total_width = per_device_dims.0.saturating_mul(effective_dev_count);
                area.dimensions = CorticalAreaDimensions::new(
                    total_width as u32,
                    per_device_dims.1 as u32,
                    per_device_dims.2 as u32,
                )?;
                info!(
                    "[STRUCTURAL-REBUILD] Per-device dimensions: [{}, {}, {}] × dev_count={} → total dimensions=[{}, {}, {}]",
                    per_device_dims.0,
                    per_device_dims.1,
                    per_device_dims.2,
                    effective_dev_count,
                    total_width,
                    per_device_dims.1,
                    per_device_dims.2
                );
            } else if let Some(dims) = changes
                .get("dimensions")
                .or_else(|| changes.get("cortical_dimensions"))
            {
                let (width, height, depth) = parse_triplet(dims).unwrap_or((1, 1, 1));
                area.dimensions =
                    CorticalAreaDimensions::new(width as u32, height as u32, depth as u32)?;

                // The caller sent total dimensions only. An IPU/OPU area keeps a per-device
                // size next to `dev_count`; re-derive it from the new total so the two agree
                // (X is split across devices, as in the per-device branch above).
                if matches!(
                    area.cortical_type,
                    CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
                ) {
                    let dev_count = area
                        .properties
                        .get("dev_count")
                        .and_then(parse_dev_count)
                        .unwrap_or(1);
                    if width % dev_count != 0 {
                        warn!(
                            "[STRUCTURAL-REBUILD] width {} is not divisible by dev_count {} for area {}; per-device width rounds down",
                            width, dev_count, cortical_id
                        );
                    }
                    let per_x = (width / dev_count).max(1);
                    let as_object = area
                        .properties
                        .get("cortical_dimensions_per_device")
                        .is_some_and(|v| v.is_object());
                    let derived = if as_object {
                        serde_json::json!({"x": per_x, "y": height, "z": depth})
                    } else {
                        serde_json::json!([per_x, height, depth])
                    };
                    area.properties.insert(
                        "cortical_dimensions_per_device".to_string(),
                        derived.clone(),
                    );
                    derived_per_device_dims = Some(derived);
                }
            }

            // Apply density changes
            // Update neurons_per_voxel from any of the legacy parameter names
            for density_param in [
                "neurons_per_voxel",
                "per_voxel_neuron_cnt",
                "neuron_density",
            ] {
                if let Some(density) = changes.get(density_param).and_then(|v| v.as_u64()) {
                    area.add_property_mut(
                        "neurons_per_voxel".to_string(),
                        serde_json::json!(density as u32),
                    );
                    break;
                }
            }

            // Store dev_count and cortical_dimensions_per_device in properties for IPU/OPU areas
            if let Some(dev_count) = changes.get("dev_count") {
                if let Some(parsed_dev_count) = parse_dev_count(dev_count) {
                    area.properties
                        .insert("dev_count".to_string(), serde_json::json!(parsed_dev_count));
                } else {
                    area.properties
                        .insert("dev_count".to_string(), dev_count.clone());
                }
            }
            if let Some(per_device_dims) = changes.get("cortical_dimensions_per_device") {
                area.properties.insert(
                    "cortical_dimensions_per_device".to_string(),
                    per_device_dims.clone(),
                );
            }

            // Update spatial gradient increment properties if changed
            // These require rebuild because thresholds must be recalculated based on position
            // Handle neuron_fire_threshold_increment as ARRAY [x, y, z] from BV
            if let Some(value) = changes.get("neuron_fire_threshold_increment") {
                if let Some(arr) = value.as_array() {
                    // Parse array [x, y, z] into separate properties
                    if arr.len() >= 3 {
                        let x = arr[0].as_f64().unwrap_or(0.0) as f32;
                        let y = arr[1].as_f64().unwrap_or(0.0) as f32;
                        let z = arr[2].as_f64().unwrap_or(0.0) as f32;

                        area.properties.insert(
                            "firing_threshold_increment_x".to_string(),
                            serde_json::json!(x),
                        );
                        area.properties.insert(
                            "firing_threshold_increment_y".to_string(),
                            serde_json::json!(y),
                        );
                        area.properties.insert(
                            "firing_threshold_increment_z".to_string(),
                            serde_json::json!(z),
                        );

                        info!(
                            "[STRUCTURAL-REBUILD] Updated firing_threshold_increment to [{}, {}, {}] for area {}",
                            x, y, z, cortical_id
                        );
                    }
                }
            }

            // Handle individual x/y/z properties if sent separately
            for increment_param in [
                "firing_threshold_increment_x",
                "firing_threshold_increment_y",
                "firing_threshold_increment_z",
            ] {
                if let Some(value) = changes.get(increment_param) {
                    area.properties
                        .insert(increment_param.to_string(), value.clone());
                    info!(
                        "[STRUCTURAL-REBUILD] Updated {} to {} for area {}",
                        increment_param, value, cortical_id
                    );
                }
            }

            // Update leak_variability if changed (also requires rebuild)
            for param in ["leak_variability", "neuron_leak_variability"] {
                if let Some(value) = changes.get(param) {
                    area.properties
                        .insert("leak_variability".to_string(), value.clone());
                    info!(
                        "[STRUCTURAL-REBUILD] Updated leak_variability to {} for area {}",
                        value, cortical_id
                    );
                    break;
                }
            }

            (
                old_dims,
                old_dens,
                area.dimensions,
                area.neurons_per_voxel(),
            )
        };

        let total_voxels = new_dimensions.width as usize
            * new_dimensions.height as usize
            * new_dimensions.depth as usize;
        let estimated_neurons = total_voxels * new_density as usize;

        info!(
            "[STRUCTURAL-REBUILD] Dimension: {:?} -> {:?}",
            old_dimensions, new_dimensions
        );
        info!(
            "[STRUCTURAL-REBUILD] Density: {} -> {} neurons/voxel",
            old_density, new_density
        );

        if estimated_neurons > 1_000_000 {
            warn!(
                "[STRUCTURAL-REBUILD] ⚠️ Large area resize: {} neurons estimated. This may take significant time and memory.",
                estimated_neurons
            );
        }

        // The connectome must hold the area before anything in it is touched.
        if connectome
            .read()
            .get_cortical_area(&cortical_id_typed)
            .is_none()
        {
            return Err(ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            });
        }

        // Step 2: Delete all neurons in the cortical area
        let neurons_to_delete = {
            let manager = connectome.read();
            manager.get_neurons_in_area(&cortical_id_typed)
        };

        let deleted_count = if !neurons_to_delete.is_empty() {
            info!(
                "[STRUCTURAL-REBUILD] Deleting {} existing neurons",
                neurons_to_delete.len()
            );
            // NPU deletion can take longer than the desktop health_check timeout.
            // A write lock here blocks that read for the whole loop. Shared
            // access is enough; the NPU mutex still excludes the burst loop.
            let manager = connectome.read();
            let count = manager
                .delete_neurons_batch(neurons_to_delete)
                .map_err(|e| ServiceError::Backend(format!("Failed to delete neurons: {}", e)))?;
            drop(manager);
            count
        } else {
            0
        };

        info!("[STRUCTURAL-REBUILD] Deleted {} neurons", deleted_count);

        // Step 3: Update cortical area dimensions and properties in ConnectomeManager
        {
            let mut manager = connectome.write();
            manager
                .resize_cortical_area(&cortical_id_typed, new_dimensions)
                .map_err(|e| ServiceError::Backend(format!("Failed to resize area: {}", e)))?;

            // Update neurons_per_voxel and properties
            if let Some(area) = manager.get_cortical_area_mut(&cortical_id_typed) {
                area.add_property_mut(
                    "neurons_per_voxel".to_string(),
                    serde_json::json!(new_density),
                );

                // Store IPU/OPU properties
                if let Some(dev_count) = changes.get("dev_count") {
                    area.properties
                        .insert("dev_count".to_string(), dev_count.clone());
                }
                if let Some(per_device_dims) = changes
                    .get("cortical_dimensions_per_device")
                    .or(derived_per_device_dims.as_ref())
                {
                    area.properties.insert(
                        "cortical_dimensions_per_device".to_string(),
                        per_device_dims.clone(),
                    );
                }

                // ✅ Sync spatial gradient increment properties to ConnectomeManager
                // This ensures BV reads back the updated values
                // Handle neuron_fire_threshold_increment as ARRAY [x, y, z] from BV
                if let Some(value) = changes.get("neuron_fire_threshold_increment") {
                    if let Some(arr) = value.as_array() {
                        if arr.len() >= 3 {
                            let x = arr[0].as_f64().unwrap_or(0.0) as f32;
                            let y = arr[1].as_f64().unwrap_or(0.0) as f32;
                            let z = arr[2].as_f64().unwrap_or(0.0) as f32;

                            area.properties.insert(
                                "firing_threshold_increment_x".to_string(),
                                serde_json::json!(x),
                            );
                            area.properties.insert(
                                "firing_threshold_increment_y".to_string(),
                                serde_json::json!(y),
                            );
                            area.properties.insert(
                                "firing_threshold_increment_z".to_string(),
                                serde_json::json!(z),
                            );
                        }
                    }
                }

                // Handle individual x/y/z properties if sent separately
                for increment_param in [
                    "firing_threshold_increment_x",
                    "firing_threshold_increment_y",
                    "firing_threshold_increment_z",
                ] {
                    if let Some(value) = changes.get(increment_param) {
                        area.properties
                            .insert(increment_param.to_string(), value.clone());
                    }
                }

                // ✅ Sync leak_variability to ConnectomeManager
                for param in ["leak_variability", "neuron_leak_variability"] {
                    if let Some(value) = changes.get(param) {
                        area.properties
                            .insert("leak_variability".to_string(), value.clone());
                        break;
                    }
                }
            }
            manager.refresh_cortical_area_hashes(true, true);
        }

        // The connectome now holds the new geometry: record it in the genome. Only what this
        // rebuild changed is written (dimensions and the properties it set), so edits made to
        // the record meanwhile are kept. Nothing here can fail.
        {
            let mut genome_guard = genome_store.write();
            if let Some(genome_area) = genome_guard
                .as_mut()
                .and_then(|genome| genome.cortical_areas.get_mut(&cortical_id_typed))
            {
                genome_area.dimensions = staged_area.dimensions;
                for (key, value) in &staged_area.properties {
                    if original_area.properties.get(key) != Some(value) {
                        genome_area.properties.insert(key.clone(), value.clone());
                    }
                }
            }
        }

        // Step 4: Recreate neurons with new dimensions/density
        // CRITICAL PERFORMANCE FIX: Extract data from connectome, release lock, then create neurons
        // This prevents blocking API requests during the multi-second neuron creation process
        let (cortical_idx, area_data) = {
            let manager = connectome.read();
            let area = manager
                .get_cortical_area(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;
            let cortical_idx = manager
                .get_cortical_idx(&cortical_id_typed)
                .ok_or_else(|| ServiceError::Backend("Cortical index not found".to_string()))?;

            // Extract all data needed for neuron creation
            use feagi_brain_development::models::CorticalAreaExt;
            (
                cortical_idx,
                (
                    area.dimensions,
                    area.neurons_per_voxel(),
                    area.firing_threshold(),
                    area.firing_threshold_increment_x(),
                    area.firing_threshold_increment_y(),
                    area.firing_threshold_increment_z(),
                    area.firing_threshold_limit(),
                    area.leak_coefficient(),
                    area.neuron_excitability(),
                    area.refractory_period(),
                    area.consecutive_fire_count() as u16,
                    area.snooze_period(),
                    area.mp_charge_accumulation(),
                    area.constant_leak(),
                ),
            )
        };

        // Release connectome lock before creating neurons (NPU lock will be held, but connectome is free for API)
        let npu_arc_for_creation = {
            let manager = connectome.read();
            manager
                .get_npu()
                .ok_or_else(|| ServiceError::Backend("NPU not connected".to_string()))?
                .clone()
        };

        // CRITICAL PERFORMANCE: Event-based lock management
        // Lock is held until create_cortical_area_neurons() completes (100% done)
        // Timing varies by hardware/topology - we measure actual time, not estimate
        // NOTE: Connectome lock is already released, so API can query connectome data
        let total_neurons =
            area_data.0.width * area_data.0.height * area_data.0.depth * area_data.1;

        if total_neurons > 1_000_000 {
            info!(
                "[STRUCTURAL-REBUILD] Creating large area ({} neurons) - NPU lock held until creation completes",
                total_neurons
            );
        }

        let creation_start = std::time::Instant::now();

        // CRITICAL PERFORMANCE: For very large areas (>1M neurons), batch by depth layers AND within layers
        // to release NPU lock frequently and allow burst loop to run
        let neurons_created = if total_neurons > 1_000_000 {
            // Batch by depth layers (z-dimension) - each layer is processed separately
            // Additionally, batch within each layer if layer is large (>100k neurons)
            let mut total_created = 0u32;
            let depth = area_data.0.depth;
            let width = area_data.0.width;
            let height = area_data.0.height;
            let neurons_per_voxel = area_data.1;
            let neurons_per_layer = (width * height * neurons_per_voxel) as usize;
            const BATCH_SIZE: usize = 10_000; // Process neurons in batches of 10k within each layer (reduces lock hold time)

            // Determine if we need to batch within layers
            let needs_inner_batching = neurons_per_layer > 50_000; // Lower threshold for inner batching

            info!(
                "[STRUCTURAL-REBUILD] Batching neuron creation: {} layers × {} neurons/layer = {} total{}",
                depth, neurons_per_layer, total_neurons,
                if needs_inner_batching { " (with inner-layer batching)" } else { "" }
            );

            for z_layer in 0..depth {
                if needs_inner_batching {
                    // Large layer: batch within the layer by processing rows in chunks
                    let mut layer_created = 0u32;
                    let neurons_per_row = (width * neurons_per_voxel) as usize;
                    let rows_per_batch = (BATCH_SIZE / neurons_per_row).max(1);
                    let total_row_batches = (height as usize).div_ceil(rows_per_batch);

                    if z_layer == 0 {
                        info!(
                            "[STRUCTURAL-REBUILD] Inner-layer batching: {} rows/layer, {} rows/batch, ~{} batches/layer",
                            height, rows_per_batch, total_row_batches
                        );
                    }

                    for (batch_idx, row_start) in (0..height).step_by(rows_per_batch).enumerate() {
                        let row_end = (row_start + rows_per_batch as u32).min(height);
                        let rows_in_batch = row_end - row_start;
                        let neurons_in_batch = (rows_in_batch * width * neurons_per_voxel) as usize;

                        let batch_start = std::time::Instant::now();

                        // Acquire lock, create batch of rows, release lock
                        let batch_created = {
                            let mut npu_lock = npu_arc_for_creation.lock().map_err(|e| {
                                ServiceError::Backend(format!("Failed to lock NPU: {}", e))
                            })?;

                            // Create neurons for this batch of rows (height=rows_in_batch, y_offset=row_start, z_offset=z_layer)
                            npu_lock
                                .create_cortical_area_neurons_with_offsets(
                                    cortical_idx,
                                    width,
                                    rows_in_batch,
                                    1, // depth=1 (single z-layer)
                                    neurons_per_voxel,
                                    area_data.2,  // default_threshold
                                    area_data.3,  // threshold_increment_x
                                    area_data.4,  // threshold_increment_y
                                    area_data.5,  // threshold_increment_z
                                    area_data.6,  // default_threshold_limit
                                    area_data.7,  // default_leak_coefficient
                                    area_data.13, // default_constant_leak
                                    0.0,          // default_resting_potential
                                    0,            // default_neuron_type
                                    area_data.9,  // default_refractory_period
                                    area_data.8,  // default_excitability
                                    area_data.10, // default_consecutive_fire_limit
                                    area_data.11, // default_snooze_period
                                    area_data.12, // default_mp_charge_accumulation
                                    row_start, // y_offset: create neurons starting at this y-coordinate
                                    z_layer,   // z_offset: create neurons at this z-coordinate
                                )
                                .map_err(|e| {
                                    ServiceError::Backend(format!(
                                        "NPU neuron creation failed for layer {} rows {}-{}: {}",
                                        z_layer, row_start, row_end, e
                                    ))
                                })?
                        };

                        let batch_duration = batch_start.elapsed();
                        layer_created += batch_created;

                        // Log if batch took too long (helps identify if batching is working)
                        if batch_duration.as_millis() > 100
                            && (batch_idx == 0 || batch_idx == total_row_batches - 1)
                        {
                            tracing::debug!(
                                "[STRUCTURAL-REBUILD] Layer {} batch {}/{}: {} neurons in {:.1}ms (rows {}-{})",
                                z_layer, batch_idx + 1, total_row_batches, neurons_in_batch,
                                batch_duration.as_millis(), row_start, row_end
                            );
                        }
                    }

                    total_created += layer_created;
                } else {
                    // Small layer: create entire layer in one batch
                    let layer_created = {
                        let mut npu_lock = npu_arc_for_creation.lock().map_err(|e| {
                            ServiceError::Backend(format!("Failed to lock NPU: {}", e))
                        })?;

                        // Create neurons for this z-layer only (depth=1, z_offset=z_layer)
                        npu_lock
                            .create_cortical_area_neurons_with_z_offset(
                                cortical_idx,
                                width,
                                height,
                                1, // depth=1 (single layer)
                                neurons_per_voxel,
                                area_data.2,  // default_threshold
                                area_data.3,  // threshold_increment_x
                                area_data.4,  // threshold_increment_y
                                area_data.5,  // threshold_increment_z
                                area_data.6,  // default_threshold_limit
                                area_data.7,  // default_leak_coefficient
                                area_data.13, // default_constant_leak
                                0.0,          // default_resting_potential
                                0,            // default_neuron_type
                                area_data.9,  // default_refractory_period
                                area_data.8,  // default_excitability
                                area_data.10, // default_consecutive_fire_limit
                                area_data.11, // default_snooze_period
                                area_data.12, // default_mp_charge_accumulation
                                z_layer,      // z_offset: create neurons at this z-coordinate
                            )
                            .map_err(|e| {
                                ServiceError::Backend(format!(
                                    "NPU neuron creation failed for layer {}: {}",
                                    z_layer, e
                                ))
                            })?
                    };

                    total_created += layer_created;
                }

                // Log progress every 5 layers or on last layer
                if (z_layer + 1) % 5 == 0 || z_layer == depth - 1 {
                    let progress = ((z_layer + 1) as f32 / depth as f32) * 100.0;
                    info!(
                        "[STRUCTURAL-REBUILD] Progress: {}/{} layers ({}%) - {} neurons created",
                        z_layer + 1,
                        depth,
                        progress as u32,
                        total_created
                    );
                }
            }

            total_created
        } else {
            // Small area: create all neurons in one batch (single lock acquisition)
            let mut npu_lock = npu_arc_for_creation
                .lock()
                .map_err(|e| ServiceError::Backend(format!("Failed to lock NPU: {}", e)))?;

            npu_lock
                .create_cortical_area_neurons(
                    cortical_idx,
                    area_data.0.width,
                    area_data.0.height,
                    area_data.0.depth,
                    area_data.1,
                    area_data.2,
                    area_data.3,
                    area_data.4,
                    area_data.5,
                    area_data.6,
                    area_data.7,
                    area_data.13,
                    0.0,
                    0,
                    area_data.9,
                    area_data.8,
                    area_data.10,
                    area_data.11,
                    area_data.12,
                )
                .map_err(|e| ServiceError::Backend(format!("NPU neuron creation failed: {}", e)))?
        };

        {
            let manager = connectome.read();
            manager.sync_cortical_ids_to_npu().map_err(|e| {
                ServiceError::Backend(format!(
                    "Failed to sync cortical IDs to NPU after rebuild: {}",
                    e
                ))
            })?;
            // The rebuild creates neurons directly on the NPU, so the per-area neuron counts
            // (cache and StateManager) are recorded here, and the per-area flags (PSP mode,
            // MP-driven PSP, degeneration) are pushed to the NPU again from the stored properties.
            manager.record_area_neurons_rebuilt(&cortical_id_typed, neurons_created as usize);
            manager.sync_cortical_area_flags_to_npu().map_err(|e| {
                ServiceError::Backend(format!(
                    "Failed to sync cortical area flags to NPU after rebuild: {}",
                    e
                ))
            })?;
        }

        let creation_duration = creation_start.elapsed();
        info!(
            "[STRUCTURAL-REBUILD] Created {} neurons in {:.2}s (NPU lock held until completion)",
            neurons_created,
            creation_duration.as_secs_f64()
        );

        if creation_duration.as_secs() > 1 {
            warn!(
                "[STRUCTURAL-REBUILD] ⚠️ Long creation time: {:.2}s - burst loop was blocked during this period",
                creation_duration.as_secs_f64()
            );
        }

        // Step 5: Rebuild outgoing synapses (this area -> others)
        let outgoing_targets = {
            let genome_guard = genome_store.read();
            let genome = genome_guard
                .as_ref()
                .ok_or_else(|| ServiceError::Backend("No genome loaded".to_string()))?;
            let area = genome
                .cortical_areas
                .get(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;
            let mut targets = Vec::new();
            if let Some(mapping) = area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            {
                for key in mapping.keys() {
                    match CorticalID::try_from_base_64(key) {
                        Ok(dst_id) => targets.push(dst_id),
                        Err(err) => warn!(
                            target: "feagi-services",
                            "Invalid cortical_mapping_dst ID '{}': {}",
                            key,
                            err
                        ),
                    }
                }
            }
            targets
        };
        let outgoing_synapses = {
            let mut manager = connectome.write();
            let mut total = 0u32;
            for dst_id in outgoing_targets {
                let count = manager
                    .regenerate_synapses_for_mapping(&cortical_id_typed, &dst_id)
                    .map_err(|e| {
                        ServiceError::Backend(format!(
                            "Failed to rebuild outgoing synapses {} -> {}: {}",
                            cortical_id,
                            dst_id.as_base_64(),
                            e
                        ))
                    })?;
                if dst_id == cortical_id_typed {
                    info!(
                        "[STRUCTURAL-REBUILD] Rebuilt {} recursive synapses in {}",
                        count, cortical_id
                    );
                }
                total = total.saturating_add(count as u32);
            }
            total
        };

        info!(
            "[STRUCTURAL-REBUILD] Rebuilt {} outgoing synapses",
            outgoing_synapses
        );

        // Step 6: Rebuild incoming synapses (others -> this area)
        let incoming_synapses = {
            let genome_guard = genome_store.read();
            let genome = genome_guard.as_ref().unwrap();

            let mut total = 0u32;
            for (src_id, src_area) in &genome.cortical_areas {
                if src_id == &cortical_id_typed {
                    // Recursive mappings are rebuilt with the outgoing targets above.
                    continue;
                }

                // Check if this area maps to our target area
                if let Some(dstmap) = src_area.properties.get("cortical_mapping_dst") {
                    if let Some(obj) = dstmap.as_object() {
                        if obj.contains_key(cortical_id) {
                            // This area has mappings to our target - rebuild them
                            let mut manager = connectome.write();
                            let count = manager
                                .regenerate_synapses_for_mapping(src_id, &cortical_id_typed)
                                .map_err(|e| {
                                    ServiceError::Backend(format!(
                                        "Failed to rebuild incoming synapses from {}: {}",
                                        src_id, e
                                    ))
                                })?;
                            total = total.saturating_add(count as u32);
                            info!(
                                "[STRUCTURAL-REBUILD] Rebuilt {} incoming synapses from {}",
                                count, src_id
                            );
                        }
                    }
                }
            }

            total
        };

        info!(
            "[STRUCTURAL-REBUILD] Rebuilt {} total incoming synapses",
            incoming_synapses
        );

        // Step 7: Rebuild synapse index to ensure all new synapses are visible to propagation engine
        // This is critical for large areas (e.g., 2M+ neurons) to prevent system hangs
        // IMPORTANT: Release connectome lock before acquiring NPU lock to avoid blocking other operations
        let npu_arc = {
            let manager = connectome.read();
            manager
                .get_npu()
                .ok_or_else(|| ServiceError::Backend("NPU not connected".to_string()))?
                .clone()
        };

        // CRITICAL PERFORMANCE: Release lock between operations to allow burst loop to run
        // Event-based: Lock held only until each operation completes, then released

        // CRITICAL PERFORMANCE: Event-based lock management - release lock after each operation completes
        // This allows burst loop to run between operations, keeping system responsive

        info!(
            "[STRUCTURAL-REBUILD] Rebuilding synapse index for {} neurons...",
            neurons_created
        );
        let index_rebuild_start = std::time::Instant::now();
        {
            let mut npu_lock = npu_arc
                .lock()
                .map_err(|e| ServiceError::Backend(format!("Failed to lock NPU: {}", e)))?;

            npu_lock.rebuild_synapse_index();
            // Lock released here when scope ends (event-based: operation 100% complete)
        }
        let index_rebuild_duration = index_rebuild_start.elapsed();
        info!(
            "[STRUCTURAL-REBUILD] Synapse index rebuild complete in {:.2}s (NPU lock released)",
            index_rebuild_duration.as_secs_f64()
        );
        if index_rebuild_duration.as_millis() > 100 {
            warn!(
                "[STRUCTURAL-REBUILD] ⚠️ Slow synapse index rebuild: {:.2}s",
                index_rebuild_duration.as_secs_f64()
            );
        }

        // No power neuron cache rebuild needed - power neuron is always neuron ID 1 (deterministic)
        // Direct O(1) access in phase1_injection_with_synapses, no cache required!

        info!(
            "[STRUCTURAL-REBUILD] ✅ Complete: {} neurons, {} outgoing, {} incoming synapses",
            neurons_created, outgoing_synapses, incoming_synapses
        );

        // Refresh burst runner cache after structural rebuild (areas may have been resized)
        if let Some(ref burst_runner) = burst_runner {
            let manager = connectome.read();
            let mappings = manager.get_all_cortical_idx_to_id_mappings();
            let hold_areas = manager.get_sensory_hold_areas();
            let mapping_count = mappings.len();
            let burst_runner_write = burst_runner.write();
            burst_runner_write.refresh_cortical_id_mappings(mappings);
            burst_runner_write.refresh_sensory_hold_areas(hold_areas);
            debug!(target: "feagi-services", "Refreshed burst runner cache with {} cortical areas", mapping_count);
        }

        // CRITICAL PERFORMANCE: For large areas, skip expensive get_synapse_count_in_area
        // which iterates through all neurons (5.7M!) holding the NPU lock for hundreds of ms
        // Use known synapse counts from rebuild instead (we just calculated them)
        if neurons_created > 100_000 {
            info!(
                "[STRUCTURAL-REBUILD] Using known counts for large area ({} neurons) to avoid expensive NPU lock",
                neurons_created
            );
            // Get area info but use known counts (avoid expensive NPU iteration)
            let manager = connectome.read();
            let area = manager
                .get_cortical_area(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;
            let cortical_idx = manager
                .get_cortical_idx(&cortical_id_typed)
                .ok_or_else(|| ServiceError::NotFound {
                    resource: "CorticalArea".to_string(),
                    id: cortical_id.to_string(),
                })?;

            // Use known counts from rebuild (no expensive NPU lock needed)
            let neuron_count = neurons_created as usize;
            let synapse_count = (outgoing_synapses + incoming_synapses) as usize;
            let incoming_synapse_count = incoming_synapses as usize;
            let outgoing_synapse_count = outgoing_synapses as usize;
            let cortical_group = area.get_cortical_group();
            let cortical_bytes = cortical_id_typed.as_bytes();
            let is_io_area = cortical_bytes[0] == b'i' || cortical_bytes[0] == b'o';
            let io_flag = if is_io_area {
                cortical_id_typed.extract_io_data_flag().ok()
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
                io_coding_options_for_unit(&cortical_id_typed)
            } else {
                None
            };
            let encoding_type = coding_behavior.clone();
            let encoding_format = coding_type.clone();

            // Build full response using area properties (same as get_cortical_area_info_blocking)
            Ok(CorticalAreaInfo {
                memory_neurons_removed: None,
                cortical_id: area.cortical_id.as_base_64(),
                cortical_id_s: area.cortical_id.to_string(),
                cortical_idx,
                name: area.name.clone(),
                dimensions: (
                    area.dimensions.width as usize,
                    area.dimensions.height as usize,
                    area.dimensions.depth as usize,
                ),
                position: area.position.into(),
                area_type: cortical_group
                    .clone()
                    .unwrap_or_else(|| "CUSTOM".to_string()),
                cortical_group: cortical_group
                    .clone()
                    .unwrap_or_else(|| "CUSTOM".to_string()),
                cortical_type: {
                    use feagi_evolutionary::extract_memory_properties;
                    if extract_memory_properties(&area.properties).is_some() {
                        "memory".to_string()
                    } else if let Some(group) = &cortical_group {
                        match group.as_str() {
                            "IPU" => "sensory".to_string(),
                            "OPU" => "motor".to_string(),
                            "CORE" => "core".to_string(),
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
                visible: area.visible(),
                sub_group: area.sub_group(),
                neurons_per_voxel: area.neurons_per_voxel(),
                postsynaptic_current: area.postsynaptic_current() as f64,
                postsynaptic_current_max: area.postsynaptic_current_max() as f64,
                plasticity_constant: area.plasticity_constant() as f64,
                degeneration: area.degeneration() as f64,
                psp_uniform_distribution: area.psp_uniform_distribution(),
                mp_driven_psp: area.mp_driven_psp(),
                firing_threshold: area.firing_threshold() as f64,
                firing_threshold_increment: [
                    area.firing_threshold_increment_x() as f64,
                    area.firing_threshold_increment_y() as f64,
                    area.firing_threshold_increment_z() as f64,
                ],
                firing_threshold_limit: area.firing_threshold_limit() as f64,
                consecutive_fire_count: area.consecutive_fire_count(),
                snooze_period: area.snooze_period() as u32,
                refractory_period: area.refractory_period() as u32,
                leak_coefficient: area.leak_coefficient() as f64,
                leak_variability: area.leak_variability() as f64,
                constant_leak: area.constant_leak() as f64,
                mp_charge_accumulation: area.mp_charge_accumulation(),
                neuron_excitability: area.neuron_excitability() as f64,
                burst_engine_active: area.burst_engine_active(),
                init_lifespan: area.init_lifespan(),
                lifespan_growth_rate: area.lifespan_growth_rate() as f64,
                longterm_mem_threshold: area.longterm_mem_threshold(),
                temporal_depth: {
                    use feagi_evolutionary::extract_memory_properties;
                    extract_memory_properties(&area.properties).map(|p| p.temporal_depth.max(1))
                },
                mp_learning_enabled: {
                    use feagi_evolutionary::extract_memory_properties;
                    extract_memory_properties(&area.properties).map(|p| p.mp_learning_enabled)
                },
                mp_change_mode: feagi_evolutionary::extract_memory_properties(&area.properties)
                    .map(|p| p.mp_change_mode.as_str().to_string()),
                mp_delta_quantization: feagi_evolutionary::extract_memory_properties(
                    &area.properties,
                )
                .map(|p| p.mp_delta_quantization),
                mp_ratio_quantization: feagi_evolutionary::extract_memory_properties(
                    &area.properties,
                )
                .map(|p| p.mp_ratio_quantization),
                memory_neuron_cap: feagi_evolutionary::extract_memory_properties(&area.properties)
                    .map(|p| p.memory_neuron_cap),
                ltm_eviction: feagi_evolutionary::extract_memory_properties(&area.properties)
                    .map(|p| p.ltm_eviction.as_str().to_string()),
                replay_trigger: feagi_evolutionary::extract_memory_properties(&area.properties)
                    .map(|p| p.replay_trigger.as_str().to_string()),
                capture_max_bursts: feagi_evolutionary::extract_memory_properties(&area.properties)
                    .and_then(|p| p.capture_max_bursts),
                properties: HashMap::new(),
                cortical_subtype,
                encoding_type,
                encoding_format,
                unit_id: cortical_unit_index,
                subunit_id,
                group_id: cortical_unit_index,
                coding_signage,
                coding_behavior,
                coding_type,
                coding_options,
                parent_region_id: manager.get_parent_region_id_for_area(&cortical_id_typed),
                dev_count: area.properties.get("dev_count").and_then(|v| {
                    v.as_u64()
                        .map(|n| n as usize)
                        .or_else(|| v.as_f64().map(|n| n as usize))
                        .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
                }),
                cortical_dimensions_per_device: area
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
                    }),
                sensory_hold_last_frame: crate::types::sensory_hold_last_frame_for_info(
                    &area.cortical_id,
                    &area.properties,
                ),
                visualization_voxel_granularity: area
                    .properties
                    .get("visualization_voxel_granularity")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        if arr.len() == 3 {
                            Some((
                                arr[0].as_u64()? as u32,
                                arr[1].as_u64()? as u32,
                                arr[2].as_u64()? as u32,
                            ))
                        } else {
                            None
                        }
                    }),
            })
        } else {
            // For smaller areas, use the full info retrieval
            Self::get_cortical_area_info_blocking(cortical_id, &connectome)
        }
    }

    /// Helper to get cortical area info (blocking version for spawn_blocking contexts)
    fn get_cortical_area_info_blocking(
        cortical_id: &str,
        connectome: &Arc<RwLock<ConnectomeManager>>,
    ) -> ServiceResult<CorticalAreaInfo> {
        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        let manager = connectome.read();

        let area = manager
            .get_cortical_area(&cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })?;

        let cortical_idx = manager
            .get_cortical_idx(&cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })?;

        let neuron_count = manager.get_neuron_count_in_area(&cortical_id_typed);
        let outgoing_synapse_count = manager.get_outgoing_synapse_count_in_area(&cortical_id_typed);
        let incoming_synapse_count = manager.get_incoming_synapse_count_in_area(&cortical_id_typed);
        let synapse_count = outgoing_synapse_count;

        let cortical_group = area.get_cortical_group();
        let cortical_bytes = cortical_id_typed.as_bytes();
        let is_io_area = cortical_bytes[0] == b'i' || cortical_bytes[0] == b'o';
        let io_flag = if is_io_area {
            cortical_id_typed.extract_io_data_flag().ok()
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
            io_coding_options_for_unit(&cortical_id_typed)
        } else {
            None
        };
        let encoding_type = coding_behavior.clone();
        let encoding_format = coding_type.clone();

        Ok(CorticalAreaInfo {
            memory_neurons_removed: None,
            cortical_id: area.cortical_id.as_base_64(),
            cortical_id_s: area.cortical_id.to_string(), // Human-readable ASCII string
            cortical_idx,
            name: area.name.clone(),
            dimensions: (
                area.dimensions.width as usize,
                area.dimensions.height as usize,
                area.dimensions.depth as usize,
            ),
            position: area.position.into(),
            area_type: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            cortical_group: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            // Determine cortical_type based on properties
            cortical_type: {
                use feagi_evolutionary::extract_memory_properties;
                if extract_memory_properties(&area.properties).is_some() {
                    "memory".to_string()
                } else if let Some(group) = &cortical_group {
                    match group.as_str() {
                        "IPU" => "sensory".to_string(),
                        "OPU" => "motor".to_string(),
                        "CORE" => "core".to_string(),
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
            visible: area.visible(),
            sub_group: area.sub_group(),
            neurons_per_voxel: area.neurons_per_voxel(),
            postsynaptic_current: area.postsynaptic_current() as f64,
            postsynaptic_current_max: area.postsynaptic_current_max() as f64,
            plasticity_constant: area.plasticity_constant() as f64,
            degeneration: area.degeneration() as f64,
            psp_uniform_distribution: area.psp_uniform_distribution(),
            mp_driven_psp: area.mp_driven_psp(),
            firing_threshold: area.firing_threshold() as f64,
            firing_threshold_increment: [
                area.firing_threshold_increment_x() as f64,
                area.firing_threshold_increment_y() as f64,
                area.firing_threshold_increment_z() as f64,
            ],
            firing_threshold_limit: area.firing_threshold_limit() as f64,
            consecutive_fire_count: area.consecutive_fire_count(),
            snooze_period: area.snooze_period() as u32,
            refractory_period: area.refractory_period() as u32,
            leak_coefficient: area.leak_coefficient() as f64,
            leak_variability: area.leak_variability() as f64,
            constant_leak: area.constant_leak() as f64,
            mp_charge_accumulation: area.mp_charge_accumulation(),
            neuron_excitability: area.neuron_excitability() as f64,
            burst_engine_active: area.burst_engine_active(),
            init_lifespan: area.init_lifespan(),
            lifespan_growth_rate: area.lifespan_growth_rate() as f64,
            longterm_mem_threshold: area.longterm_mem_threshold(),
            temporal_depth: {
                use feagi_evolutionary::extract_memory_properties;
                extract_memory_properties(&area.properties).map(|p| p.temporal_depth.max(1))
            },
            mp_learning_enabled: {
                use feagi_evolutionary::extract_memory_properties;
                extract_memory_properties(&area.properties).map(|p| p.mp_learning_enabled)
            },
            mp_change_mode: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_change_mode.as_str().to_string()),
            mp_delta_quantization: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_delta_quantization),
            mp_ratio_quantization: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_ratio_quantization),
            memory_neuron_cap: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.memory_neuron_cap),
            ltm_eviction: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.ltm_eviction.as_str().to_string()),
            replay_trigger: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.replay_trigger.as_str().to_string()),
            capture_max_bursts: feagi_evolutionary::extract_memory_properties(&area.properties)
                .and_then(|p| p.capture_max_bursts),
            properties: HashMap::new(),
            cortical_subtype,
            encoding_type,
            encoding_format,
            unit_id: cortical_unit_index,
            subunit_id,
            group_id: cortical_unit_index,
            coding_signage,
            coding_behavior,
            coding_type,
            coding_options,
            parent_region_id: manager.get_parent_region_id_for_area(&cortical_id_typed),
            // Extract dev_count and cortical_dimensions_per_device from properties for IPU/OPU
            dev_count: area.properties.get("dev_count").and_then(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .or_else(|| v.as_f64().map(|n| n as usize))
                    .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
            }),
            cortical_dimensions_per_device: area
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
                }),
            sensory_hold_last_frame: crate::types::sensory_hold_last_frame_for_info(
                &area.cortical_id,
                &area.properties,
            ),
            visualization_voxel_granularity: area
                .properties
                .get("visualization_voxel_granularity")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    if arr.len() == 3 {
                        Some((
                            arr[0].as_u64()? as u32,
                            arr[1].as_u64()? as u32,
                            arr[2].as_u64()? as u32,
                        ))
                    } else {
                        None
                    }
                }),
        })
    }

    /// Helper to get cortical area info
    async fn get_cortical_area_info(&self, cortical_id: &str) -> ServiceResult<CorticalAreaInfo> {
        // Convert String to CorticalID
        let cortical_id_typed = CorticalID::try_from_base_64(cortical_id)
            .map_err(|e| ServiceError::InvalidInput(format!("Invalid cortical ID: {}", e)))?;

        let manager = self.connectome.read();

        let area = manager
            .get_cortical_area(&cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })?;

        // DIAGNOSTIC: Log the position, dimensions, and visibility of the area being queried
        tracing::info!(target: "feagi-services",
            "get_cortical_area_info: querying {} - position {:?}, dimensions {:?}, visible: {}",
            cortical_id, area.position, area.dimensions, area.visible()
        );

        let cortical_idx = manager
            .get_cortical_idx(&cortical_id_typed)
            .ok_or_else(|| ServiceError::NotFound {
                resource: "CorticalArea".to_string(),
                id: cortical_id.to_string(),
            })?;

        let neuron_count = manager.get_neuron_count_in_area(&cortical_id_typed);
        let outgoing_synapse_count = manager.get_outgoing_synapse_count_in_area(&cortical_id_typed);
        let incoming_synapse_count = manager.get_incoming_synapse_count_in_area(&cortical_id_typed);
        let synapse_count = outgoing_synapse_count;

        // Get cortical_group from the area (uses cortical_type_new if available)
        let cortical_group = area.get_cortical_group();
        let cortical_bytes = cortical_id_typed.as_bytes();
        let is_io_area = cortical_bytes[0] == b'i' || cortical_bytes[0] == b'o';
        let io_flag = if is_io_area {
            cortical_id_typed.extract_io_data_flag().ok()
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
            io_coding_options_for_unit(&cortical_id_typed)
        } else {
            None
        };
        let encoding_type = coding_behavior.clone();
        let encoding_format = coding_type.clone();

        Ok(CorticalAreaInfo {
            memory_neurons_removed: None,
            cortical_id: area.cortical_id.as_base_64(),
            cortical_id_s: area.cortical_id.to_string(), // Human-readable ASCII string
            cortical_idx,
            name: area.name.clone(),
            dimensions: (
                area.dimensions.width as usize,
                area.dimensions.height as usize,
                area.dimensions.depth as usize,
            ),
            position: area.position.into(),
            area_type: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            cortical_group: cortical_group
                .clone()
                .unwrap_or_else(|| "CUSTOM".to_string()),
            // Determine cortical_type based on properties
            cortical_type: {
                use feagi_evolutionary::extract_memory_properties;
                if extract_memory_properties(&area.properties).is_some() {
                    "memory".to_string()
                } else if let Some(group) = &cortical_group {
                    match group.as_str() {
                        "IPU" => "sensory".to_string(),
                        "OPU" => "motor".to_string(),
                        "CORE" => "core".to_string(),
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
            visible: area.visible(),
            sub_group: area.sub_group(),
            neurons_per_voxel: area.neurons_per_voxel(),
            postsynaptic_current: area.postsynaptic_current() as f64,
            postsynaptic_current_max: area.postsynaptic_current_max() as f64,
            plasticity_constant: area.plasticity_constant() as f64,
            degeneration: area.degeneration() as f64,
            psp_uniform_distribution: area.psp_uniform_distribution(),
            mp_driven_psp: area.mp_driven_psp(),
            firing_threshold: area.firing_threshold() as f64,
            firing_threshold_increment: [
                area.firing_threshold_increment_x() as f64,
                area.firing_threshold_increment_y() as f64,
                area.firing_threshold_increment_z() as f64,
            ],
            firing_threshold_limit: area.firing_threshold_limit() as f64,
            consecutive_fire_count: area.consecutive_fire_count(),
            snooze_period: area.snooze_period() as u32,
            refractory_period: area.refractory_period() as u32,
            leak_coefficient: area.leak_coefficient() as f64,
            leak_variability: area.leak_variability() as f64,
            constant_leak: area.constant_leak() as f64,
            mp_charge_accumulation: area.mp_charge_accumulation(),
            neuron_excitability: area.neuron_excitability() as f64,
            burst_engine_active: area.burst_engine_active(),
            init_lifespan: area.init_lifespan(),
            lifespan_growth_rate: area.lifespan_growth_rate() as f64,
            longterm_mem_threshold: area.longterm_mem_threshold(),
            temporal_depth: {
                use feagi_evolutionary::extract_memory_properties;
                extract_memory_properties(&area.properties).map(|p| p.temporal_depth.max(1))
            },
            mp_learning_enabled: {
                use feagi_evolutionary::extract_memory_properties;
                extract_memory_properties(&area.properties).map(|p| p.mp_learning_enabled)
            },
            mp_change_mode: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_change_mode.as_str().to_string()),
            mp_delta_quantization: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_delta_quantization),
            mp_ratio_quantization: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.mp_ratio_quantization),
            memory_neuron_cap: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.memory_neuron_cap),
            ltm_eviction: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.ltm_eviction.as_str().to_string()),
            replay_trigger: feagi_evolutionary::extract_memory_properties(&area.properties)
                .map(|p| p.replay_trigger.as_str().to_string()),
            capture_max_bursts: feagi_evolutionary::extract_memory_properties(&area.properties)
                .and_then(|p| p.capture_max_bursts),
            properties: HashMap::new(),
            cortical_subtype,
            encoding_type,
            encoding_format,
            unit_id: cortical_unit_index,
            subunit_id,
            group_id: cortical_unit_index,
            coding_signage,
            coding_behavior,
            coding_type,
            coding_options,
            parent_region_id: manager.get_parent_region_id_for_area(&cortical_id_typed),
            // Extract dev_count and cortical_dimensions_per_device from properties for IPU/OPU
            dev_count: area.properties.get("dev_count").and_then(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .or_else(|| v.as_f64().map(|n| n as usize))
                    .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
            }),
            cortical_dimensions_per_device: area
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
                }),
            sensory_hold_last_frame: crate::types::sensory_hold_last_frame_for_info(
                &area.cortical_id,
                &area.properties,
            ),
            visualization_voxel_granularity: area
                .properties
                .get("visualization_voxel_granularity")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    if arr.len() == 3 {
                        Some((
                            arr[0].as_u64()? as u32,
                            arr[1].as_u64()? as u32,
                            arr[2].as_u64()? as u32,
                        ))
                    } else {
                        None
                    }
                }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_quantization_precision, precision_import_warning_reason};
    use std::collections::HashMap;

    #[test]
    fn export_carries_the_live_neuron_settings_of_a_runtime_created_area() {
        use feagi_brain_development::ConnectomeManager;
        use feagi_evolutionary::{
            GenomeMetadata, GenomeSignatures, GenomeStats, MorphologyRegistry, PhysiologyConfig,
            RuntimeGenome,
        };
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let id = CorticalID::try_from_bytes(b"cexport2").unwrap();
        let mut area = CorticalArea::new(
            id,
            3,
            "created".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        // The keys the create path stores.
        for (key, value) in [
            ("neurons_per_voxel", 4),
            ("consecutive_fire_limit", 3),
            ("snooze_period", 5),
        ] {
            area.properties
                .insert(key.to_string(), serde_json::json!(value));
        }
        manager.add_cortical_area(area).unwrap();
        let mut genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "g".into(),
                genome_title: "g".into(),
                genome_description: String::new(),
                version: "2.0".into(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: MorphologyRegistry::new(),
            modulators: feagi_evolutionary::ModulatorRegistry::new(),
            physiology: PhysiologyConfig::default(),
            signatures: GenomeSignatures {
                genome: "0000000000000000".into(),
                blueprint: "0000000000000000".into(),
                physiology: "0000000000000000".into(),
                morphologies: None,
            },
            stats: GenomeStats::default(),
            change_history: Vec::new(),
        };
        super::sync_runtime_genome_from_connectome(&mut genome, &manager);
        let exported = feagi_evolutionary::save_genome_to_json(&genome).unwrap();
        let flat: serde_json::Value = serde_json::from_str(&exported).unwrap();
        let blueprint = flat["blueprint"].as_object().unwrap();
        let b64 = id.as_base_64();
        assert_eq!(blueprint[&format!("_____10c-{b64}-cx-_n_cnt-i")], 4);
        assert_eq!(blueprint[&format!("_____10c-{b64}-nx-c_fr_c-i")], 3);
        assert_eq!(blueprint[&format!("_____10c-{b64}-nx-snooze-i")], 5);
    }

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

    #[test]
    fn normalize_quantization_precision_handles_aliases() {
        assert_eq!(normalize_quantization_precision("fp32"), "fp32");
        assert_eq!(normalize_quantization_precision("F32"), "fp32");
        assert_eq!(normalize_quantization_precision("int8"), "int8");
        assert_eq!(normalize_quantization_precision("i8"), "int8");
        assert_eq!(normalize_quantization_precision("fp16"), "fp16");
    }

    #[test]
    fn normalize_quantization_precision_marks_unknown_values() {
        assert_eq!(normalize_quantization_precision("weird"), "unknown");
    }

    /// `health_check` reads `genome_state` / `genome_validity` from the StateManager.
    /// Only the HTTP upload wrapper used to write `genome_state`, so a genome that
    /// reached the service by any other transport ran with `genome_state: "missing"`.
    #[tokio::test]
    async fn save_genome_recomputes_stats_instead_of_echoing_loaded_ones() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::{LoadGenomeParams, SaveGenomeParams};
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use std::sync::Arc;

        fn test_npu(name: &'static str) -> Arc<TracingMutex<DynamicNPU>> {
            let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                .expect("npu construct");
            Arc::new(TracingMutex::new(DynamicNPU::F32(npu), name))
        }

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        // Neuroembryogenesis develops into the process-wide ConnectomeManager, so the service
        // must read that same manager for the saved areas to exist.
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                singleton.set_npu(test_npu("genome-stats-test-singleton-npu"));
            }
        }
        let service = GenomeServiceImpl::new(manager);

        let mut genome = feagi_evolutionary::templates::create_genome_with_core_areas(
            "genome-stats-test".to_string(),
            "genome-stats-test".to_string(),
        );
        // Stale stats in the file being loaded.
        genome.stats = feagi_evolutionary::GenomeStats {
            innate_cortical_area_count: 999,
            innate_neuron_count: 999,
            innate_synapse_count: 999,
        };
        let expected = feagi_evolutionary::GenomeStats::from_genome(&genome, 0);
        assert!(expected.innate_cortical_area_count > 0);
        let json_str = feagi_evolutionary::save_genome_to_json(&genome).expect("genome json");
        service
            .load_genome(LoadGenomeParams { json_str })
            .await
            .expect("load genome");

        let saved = service
            .save_genome(SaveGenomeParams {
                genome_id: None,
                genome_title: None,
            })
            .await
            .expect("save genome");
        let saved: serde_json::Value = serde_json::from_str(&saved).expect("saved json");
        let stats = &saved["stats"];
        assert_eq!(
            stats["innate_cortical_area_count"],
            expected.innate_cortical_area_count
        );
        assert_eq!(stats["innate_neuron_count"], expected.innate_neuron_count);
        assert_eq!(stats["innate_synapse_count"], 0);
    }

    #[tokio::test]
    async fn genome_info_reports_loaded_and_real_title() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use std::sync::Arc;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                    .expect("npu construct");
                singleton.set_npu(Arc::new(TracingMutex::new(
                    DynamicNPU::F32(npu),
                    "genome-info-test-singleton-npu",
                )));
            }
        }
        let service = GenomeServiceImpl::new(manager);

        // Nothing stored: not loaded, empty id and title.
        let info = service.get_genome_info().await.expect("info");
        assert!(!info.genome_loaded);
        assert!(info.genome_id.is_empty());
        assert!(info.genome_title.is_empty());

        let genome = feagi_evolutionary::templates::create_genome_with_core_areas(
            "genome-info-id".to_string(),
            "Genome Info Title".to_string(),
        );
        let json_str = feagi_evolutionary::save_genome_to_json(&genome).expect("genome json");
        let loaded = service
            .load_genome(LoadGenomeParams { json_str })
            .await
            .expect("load genome");
        assert!(loaded.genome_loaded);
        assert_eq!(loaded.genome_title, "Genome Info Title");

        let info = service.get_genome_info().await.expect("info");
        assert!(info.genome_loaded);
        assert_eq!(info.genome_id, "genome-info-id");
        assert_eq!(info.genome_title, "Genome Info Title");
        assert!(info.cortical_area_count > 0);
    }

    #[tokio::test]
    async fn load_genome_marks_state_loaded_and_validity_known() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_state_manager::{GenomeState, StateManager};
        use std::sync::Arc;

        fn test_npu(name: &'static str) -> Arc<TracingMutex<DynamicNPU>> {
            let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                .expect("npu construct");
            Arc::new(TracingMutex::new(DynamicNPU::F32(npu), name))
        }

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;

        // Neuroembryogenesis develops into the process-wide ConnectomeManager, so the
        // service must prepare that same manager. A private one leaves core areas in
        // place and the load fails with "already exists".
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                singleton.set_npu(test_npu("genome-state-test-singleton-npu"));
            }
        }
        let service = GenomeServiceImpl::new(manager);

        let genome = feagi_evolutionary::templates::create_genome_with_core_areas(
            "genome-state-test".to_string(),
            "genome-state-test".to_string(),
        );
        let json_str = feagi_evolutionary::save_genome_to_json(&genome).expect("genome json");

        let info = service
            .load_genome(LoadGenomeParams { json_str })
            .await
            .expect("load genome");
        assert!(info.genome_num.is_some());

        {
            let state = StateManager::instance();
            let state = state.read();
            assert_eq!(state.get_genome_state(), GenomeState::Loaded);
            assert_eq!(state.get_core_state().get_genome_validity(), Some(true));
        }

        // A load that fails leaves the error visible instead of a stale "loaded".
        let err = service
            .load_genome(LoadGenomeParams {
                json_str: "{\"invalid\": \"payload\"}".to_string(),
            })
            .await;
        assert!(err.is_err());
        assert_eq!(
            StateManager::instance().read().get_genome_state(),
            GenomeState::Error
        );
    }

    #[tokio::test]
    async fn genome_load_and_connectome_reset_clear_stimulus_schedules() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::stimulus_schedule::{
            NewStimulusSchedule, ScheduledStimulus, StimulusScheduleLimits,
        };
        use feagi_npu_burst_engine::{
            BurstLoopRunner, DynamicNPU, MotorPublisher, RawFireQueueSnapshot, RustNPU,
            TracingMutex, VisualizationPublisher,
        };
        use feagi_npu_runtime::StdRuntime;
        use parking_lot::RwLock;
        use std::sync::Arc;

        struct NoViz;
        impl VisualizationPublisher for NoViz {
            fn publish_raw_fire_queue_for_agent(
                &self,
                _agent_id: &str,
                _fire_data: RawFireQueueSnapshot,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        struct NoMotor;
        impl MotorPublisher for NoMotor {
            fn publish_motor(&self, _agent_id: &str, _data: &[u8]) -> Result<(), String> {
                Ok(())
            }
        }
        fn test_npu(name: &'static str) -> Arc<TracingMutex<DynamicNPU>> {
            let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                .expect("npu construct");
            Arc::new(TracingMutex::new(DynamicNPU::F32(npu), name))
        }

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        // Same singleton as load_genome develops into, so a prior test's core areas
        // are cleared by prepare_for_new_genome instead of failing the load.
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                singleton.set_npu(test_npu("stimulus-clear-test-singleton-npu"));
            }
        }
        let npu = test_npu("stimulus-clear-test-npu");
        let runner = Arc::new(RwLock::new(BurstLoopRunner::new::<NoViz, NoMotor>(
            npu, None, None, 10.0,
        )));
        let mut service = GenomeServiceImpl::new(manager);
        service.set_burst_runner(Arc::clone(&runner));
        let store = runner.read().stimulus_schedules();

        let area =
            feagi_structures::genomic::cortical_area::CorticalID::try_from_bytes(b"cstm0c1r")
                .unwrap();
        let add_schedule = || {
            store
                .add_schedule(
                    NewStimulusSchedule {
                        entries: vec![ScheduledStimulus {
                            burst: 1_000,
                            areas: vec![(area, vec![(0, 0, 0, 1.0)])],
                        }],
                        repeat_period: Some(1),
                        repeat_end: None,
                        label: Some("held".to_string()),
                    },
                    &StimulusScheduleLimits {
                        max_schedules: 4,
                        max_voxels_per_schedule: 4,
                    },
                )
                .unwrap();
        };

        add_schedule();
        assert_eq!(store.list().len(), 1);
        let genome = feagi_evolutionary::templates::create_genome_with_core_areas(
            "stimulus-clear-test".to_string(),
            "stimulus-clear-test".to_string(),
        );
        let json_str = feagi_evolutionary::save_genome_to_json(&genome).expect("genome json");
        service
            .load_genome(LoadGenomeParams { json_str })
            .await
            .expect("load genome");
        assert!(store.list().is_empty(), "genome load clears schedules");

        add_schedule();
        assert_eq!(store.list().len(), 1);
        service.reset_connectome().await.expect("reset connectome");
        assert!(store.list().is_empty(), "connectome reset clears schedules");
    }

    #[test]
    fn precision_import_warning_reason_flags_unknown_and_mismatch() {
        assert_eq!(
            precision_import_warning_reason("unknown", "fp32"),
            Some("unknown")
        );
        assert_eq!(
            precision_import_warning_reason("fp16", "fp32"),
            Some("mismatch")
        );
        assert_eq!(precision_import_warning_reason("int8", "int8"), None);
    }

    #[tokio::test]
    async fn save_genome_includes_live_memory_plastic_and_regions() {
        use super::{architecture_indexes_from_genome, GenomeServiceImpl};
        use crate::traits::GenomeService;
        use crate::types::SaveGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let src_id = CorticalID::try_from_bytes(b"csrcsv01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmemsv01").unwrap();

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
        src.properties
            .insert("is_mem_type".to_string(), serde_json::json!(false));

        let mut mem = CorticalArea::new(
            mem_id,
            8,
            "memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (2, 0, 0).into(),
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
            "save-test-region".to_string(),
            RegionType::Undefined,
        )
        .unwrap()
        .with_areas([src_id, mem_id]);

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        {
            let mut manager = connectome.write();
            manager.add_brain_region(region, None).unwrap();
            manager.add_cortical_area(src).unwrap();
            manager.add_cortical_area(mem).unwrap();
        }

        let stale_genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "stale".to_string(),
                genome_title: "stale".to_string(),
                genome_description: "".to_string(),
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
        };

        let svc = GenomeServiceImpl::new(connectome);
        *svc.get_current_genome_arc().write() = Some(stale_genome);

        let json = svc
            .save_genome(SaveGenomeParams {
                genome_id: Some("saved".to_string()),
                genome_title: Some("Saved".to_string()),
            })
            .await
            .expect("save_genome");
        let loaded = feagi_evolutionary::load_genome_from_json(&json).expect("reload genome");
        assert!(loaded.cortical_areas.contains_key(&src_id));
        assert!(loaded.cortical_areas.contains_key(&mem_id));
        let (memory_ids, plastic, regions) = architecture_indexes_from_genome(&loaded);
        assert!(memory_ids.contains(&mem_id.as_base_64()));
        assert!(plastic
            .iter()
            .any(|(src, dst)| src == &src_id.as_base_64() && dst == &mem_id.as_base_64()));
        assert!(!regions.is_empty());
        assert_eq!(
            loaded.cortical_areas[&mem_id].properties["memory_twin_of"],
            serde_json::json!(src_id.as_base_64())
        );
    }

    #[tokio::test]
    async fn memory_cap_and_eviction_survive_update_and_genome_save() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::SaveGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let mem_id = CorticalID::try_from_bytes(b"mmemev01").unwrap();
        let mut mem = CorticalArea::new(
            mem_id,
            10,
            "evict-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        let region = BrainRegion::new(
            RegionID::new(),
            "evict-region".to_string(),
            RegionType::Undefined,
        )
        .unwrap()
        .with_areas([mem_id]);
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        {
            let mut manager = connectome.write();
            manager.add_brain_region(region, None).unwrap();
            manager.add_cortical_area(mem).unwrap();
        }
        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(Arc::clone(&connectome), queue);

        // Defaults before any update.
        let before = connectome
            .read()
            .get_cortical_area(&mem_id)
            .and_then(|a| feagi_evolutionary::extract_memory_properties(&a.properties))
            .unwrap();
        assert_eq!(before.memory_neuron_cap, 0);
        assert_eq!(before.ltm_eviction.as_str(), "lru");
        assert_eq!(before.replay_trigger.as_str(), "any_fire");

        let bad_trigger = svc
            .update_cortical_area(
                &mem_id.as_base_64(),
                HashMap::from([("replay_trigger".to_string(), serde_json::json!("sometimes"))]),
            )
            .await
            .expect_err("unknown replay trigger must be rejected");
        assert!(
            matches!(bad_trigger, super::ServiceError::InvalidInput(_)),
            "{bad_trigger:?}"
        );

        // A bad value is rejected and changes nothing.
        let bad = svc
            .update_cortical_area(
                &mem_id.as_base_64(),
                HashMap::from([("ltm_eviction".to_string(), serde_json::json!("oldest"))]),
            )
            .await
            .expect_err("unknown eviction mode must be rejected");
        assert!(
            matches!(bad, super::ServiceError::InvalidInput(_)),
            "{bad:?}"
        );

        let info = svc
            .update_cortical_area(
                &mem_id.as_base_64(),
                HashMap::from([
                    ("memory_neuron_cap".to_string(), serde_json::json!(120)),
                    ("ltm_eviction".to_string(), serde_json::json!("none")),
                    (
                        "replay_trigger".to_string(),
                        serde_json::json!("recall_only"),
                    ),
                ]),
            )
            .await
            .expect("update memory cap and eviction");
        assert_eq!(info.replay_trigger.as_deref(), Some("recall_only"));
        assert_eq!(info.memory_neuron_cap, Some(120));
        assert_eq!(info.ltm_eviction.as_deref(), Some("none"));
        let wire = serde_json::to_value(&info).unwrap();
        assert_eq!(wire["memory_neuron_cap"], serde_json::json!(120));
        assert_eq!(wire["ltm_eviction"], serde_json::json!("none"));

        let after = connectome
            .read()
            .get_cortical_area(&mem_id)
            .and_then(|a| feagi_evolutionary::extract_memory_properties(&a.properties))
            .unwrap();
        assert_eq!(after.memory_neuron_cap, 120);
        assert_eq!(after.ltm_eviction.as_str(), "none");
        assert_eq!(after.replay_trigger.as_str(), "recall_only");

        // Serialized back out through the genome save (it rebuilds from the live areas).
        *svc.get_current_genome_arc().write() = Some(feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "stale".to_string(),
                genome_title: "stale".to_string(),
                genome_description: "".to_string(),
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
        });
        let json = svc
            .save_genome(SaveGenomeParams {
                genome_id: Some("evict".to_string()),
                genome_title: Some("Evict".to_string()),
            })
            .await
            .expect("save_genome");
        let loaded = feagi_evolutionary::load_genome_from_json(&json).expect("reload genome");
        let reloaded = feagi_evolutionary::extract_memory_properties(
            &loaded.cortical_areas[&mem_id].properties,
        )
        .unwrap();
        assert_eq!(reloaded.memory_neuron_cap, 120);
        assert_eq!(reloaded.ltm_eviction.as_str(), "none");
        assert_eq!(reloaded.replay_trigger.as_str(), "recall_only");
    }

    #[tokio::test]
    async fn update_cortical_area_rejects_out_of_range_excitability() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cexcit01").unwrap();
        let area = CorticalArea::new(
            area_id,
            10,
            "excitability-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome, queue.clone());

        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                HashMap::from([("neuron_excitability".to_string(), serde_json::json!(25))]),
            )
            .await
            .expect_err("excitability 25 must be rejected, not silently dropped");
        assert!(
            matches!(err, super::ServiceError::InvalidInput(_)),
            "got {err:?}"
        );
        assert!(
            queue.drain_all().is_empty(),
            "rejected update must queue nothing"
        );

        svc.update_cortical_area(
            &area_id.as_base_64(),
            HashMap::from([("neuron_excitability".to_string(), serde_json::json!(0.25))]),
        )
        .await
        .expect("in-range excitability is accepted");
        assert!(queue
            .drain_all()
            .iter()
            .any(|u| u.parameter_name == "neuron_excitability"));
    }

    #[tokio::test]
    async fn update_cortical_area_rejects_out_of_range_leak_and_fire_count() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cleak001").unwrap();
        let area = CorticalArea::new(
            area_id,
            10,
            "leak-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome, queue.clone());

        for (key, bad) in [
            ("neuron_leak_coefficient", serde_json::json!(50)),
            ("leak_coefficient", serde_json::json!(-0.1)),
            ("neuron_leak_variability", serde_json::json!(1.5)),
            ("neuron_consecutive_fire_count", serde_json::json!(2.5)),
            ("neuron_consecutive_fire_count", serde_json::json!(70000)),
        ] {
            let err = svc
                .update_cortical_area(
                    &area_id.as_base_64(),
                    HashMap::from([(key.to_string(), bad.clone())]),
                )
                .await
                .expect_err("out-of-range value must be rejected");
            let msg = format!("{err:?}");
            assert!(msg.contains(key), "message must name {key}: {msg}");
            assert!(
                msg.contains("<=") || msg.contains("whole number"),
                "message must state the range: {msg}"
            );
        }
        assert!(
            queue.drain_all().is_empty(),
            "rejected updates queue nothing"
        );

        for (key, ok) in [
            ("neuron_leak_coefficient", serde_json::json!(0.25)),
            ("neuron_consecutive_fire_count", serde_json::json!(3)),
        ] {
            svc.update_cortical_area(
                &area_id.as_base_64(),
                HashMap::from([(key.to_string(), ok)]),
            )
            .await
            .unwrap_or_else(|e| panic!("{key} in range must be accepted: {e:?}"));
        }
    }

    #[tokio::test]
    async fn update_cortical_area_validates_and_stores_constant_leak() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cclk0001").unwrap();
        let area = CorticalArea::new(
            area_id,
            10,
            "constant-leak-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome.clone(), queue.clone());

        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                HashMap::from([("neuron_constant_leak".to_string(), serde_json::json!(-0.01))]),
            )
            .await
            .expect_err("a negative constant leak must be rejected");
        assert!(
            format!("{err:?}").contains("neuron_constant_leak"),
            "{err:?}"
        );
        assert!(
            queue.drain_all().is_empty(),
            "a rejected update queues nothing"
        );

        // No upper bound: a value far above any fraction is a valid charge per burst.
        svc.update_cortical_area(
            &area_id.as_base_64(),
            HashMap::from([("neuron_constant_leak".to_string(), serde_json::json!(40.0))]),
        )
        .await
        .expect("a non-negative constant leak is accepted");
        let queued = queue.drain_all();
        assert!(
            queued
                .iter()
                .any(|u| u.parameter_name == "neuron_constant_leak"),
            "an in-place update is queued for the burst engine"
        );
        let stored = connectome
            .read()
            .get_cortical_area(&area_id)
            .unwrap()
            .properties
            .get("neuron_constant_leak")
            .cloned();
        assert_eq!(stored, Some(serde_json::json!(40.0)));
    }

    #[tokio::test]
    async fn fast_update_path_rejects_out_of_range_values() {
        use super::GenomeServiceImpl;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cfast001").unwrap();
        let area = CorticalArea::new(
            area_id,
            10,
            "fast-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let svc =
            GenomeServiceImpl::new_with_parameter_queue(connectome, ParameterUpdateQueue::new());
        for (key, bad) in [
            ("neuron_excitability", serde_json::json!(25)),
            ("neuron_leak_coefficient", serde_json::json!(30)),
        ] {
            let err = svc
                .update_parameters_only(
                    &area_id.as_base_64(),
                    HashMap::from([(key.to_string(), bad)]),
                )
                .await
                .expect_err("fast path must reject out-of-range values");
            let msg = format!("{err:?}");
            assert!(msg.contains(key) && msg.contains("<= 1"), "{msg}");
        }
    }

    #[tokio::test]
    async fn update_cortical_area_rejects_invalid_rate_modulated_leak() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"crmlval1").unwrap();
        let area = CorticalArea::new(
            area_id,
            10,
            "rml-validation-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome.clone(), queue.clone());

        let bad_configs = [
            serde_json::json!({ "enabled": true, "rate_ema_tau_bursts": 0.0 }),
            serde_json::json!({ "enabled": true, "gain": -1.0 }),
            serde_json::json!({ "enabled": true, "leak_min": 0.9, "leak_max": 0.1 }),
            serde_json::json!("on"),
        ];
        for bad in bad_configs {
            let err = svc
                .update_cortical_area(
                    &area_id.as_base_64(),
                    HashMap::from([("rate_modulated_leak".to_string(), bad.clone())]),
                )
                .await
                .expect_err("invalid rate_modulated_leak must be rejected");
            assert!(
                matches!(err, super::ServiceError::InvalidInput(_)),
                "{bad}: got {err:?}"
            );
        }
        assert!(
            queue.drain_all().is_empty(),
            "rejected update must queue nothing"
        );
        assert!(
            !connectome
                .read()
                .get_cortical_area(&area_id)
                .expect("area")
                .properties
                .contains_key("rate_modulated_leak"),
            "rejected update must not touch the area"
        );

        svc.update_cortical_area(
            &area_id.as_base_64(),
            HashMap::from([(
                "rate_modulated_leak".to_string(),
                serde_json::json!({ "enabled": true, "gain": 0.1 }),
            )]),
        )
        .await
        .expect("valid rate_modulated_leak is accepted");
    }

    #[test]
    fn merge_rate_modulated_leak_overrides_keeps_and_deletes_keys() {
        use super::merge_rate_modulated_leak;
        let stored = serde_json::json!({ "enabled": true, "gain": 0.2, "arm_epoch": 1 });
        // Given keys override, absent keys are kept.
        assert_eq!(
            merge_rate_modulated_leak(Some(&stored), &serde_json::json!({ "arm_epoch": 2 })),
            serde_json::json!({ "enabled": true, "gain": 0.2, "arm_epoch": 2 })
        );
        // A null key deletes it.
        assert_eq!(
            merge_rate_modulated_leak(Some(&stored), &serde_json::json!({ "gain": null })),
            serde_json::json!({ "enabled": true, "arm_epoch": 1 })
        );
        // Nothing stored: the update (minus nulls) is the object.
        assert_eq!(
            merge_rate_modulated_leak(None, &serde_json::json!({ "enabled": true, "gain": null })),
            serde_json::json!({ "enabled": true })
        );
        // A null update clears the whole setting; a non-object passes through to validation.
        assert!(merge_rate_modulated_leak(Some(&stored), &serde_json::Value::Null).is_null());
        assert_eq!(
            merge_rate_modulated_leak(Some(&stored), &serde_json::json!("on")),
            serde_json::json!("on")
        );
    }

    #[tokio::test]
    async fn update_cortical_area_rate_modulated_leak_partial_update_merges() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::ParameterUpdateQueue;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"crmlmrg1").unwrap();
        let area = CorticalArea::new(
            area_id,
            11,
            "rml-merge-test".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        connectome.write().add_cortical_area(area).unwrap();
        let svc = GenomeServiceImpl::new_with_parameter_queue(
            connectome.clone(),
            ParameterUpdateQueue::new(),
        );
        let id = area_id.as_base_64();
        let stored = |connectome: &Arc<RwLock<ConnectomeManager>>| {
            connectome
                .read()
                .get_cortical_area(&area_id)
                .expect("area")
                .properties
                .get("rate_modulated_leak")
                .cloned()
        };
        let send = |value: serde_json::Value| {
            svc.update_cortical_area(
                &id,
                HashMap::from([("rate_modulated_leak".to_string(), value)]),
            )
        };

        // A full object still works.
        send(serde_json::json!({
            "enabled": true, "target_mode": "per_neuron", "gain": 0.3, "arm_epoch": 1
        }))
        .await
        .expect("full object");
        // Bumping only arm_epoch keeps target_mode and gain.
        send(serde_json::json!({ "arm_epoch": 2 }))
            .await
            .expect("partial");
        assert_eq!(
            stored(&connectome).unwrap(),
            serde_json::json!({
                "enabled": true, "target_mode": "per_neuron", "gain": 0.3, "arm_epoch": 2
            })
        );
        // Only `enabled` keeps the rest.
        send(serde_json::json!({ "enabled": false }))
            .await
            .expect("disable");
        assert_eq!(
            stored(&connectome).unwrap(),
            serde_json::json!({
                "enabled": false, "target_mode": "per_neuron", "gain": 0.3, "arm_epoch": 2
            })
        );
        // The merged object is validated: a bad partial is rejected and changes nothing.
        let before = stored(&connectome);
        send(serde_json::json!({ "enabled": true, "leak_min": 0.9, "leak_max": 0.1 }))
            .await
            .expect_err("merged object must validate");
        assert_eq!(stored(&connectome), before);
        // A null clears the whole setting.
        send(serde_json::Value::Null).await.expect("clear");
        assert!(stored(&connectome).is_none_or(|v| v.is_null()));
    }

    #[cfg(feature = "plasticity")]
    #[tokio::test]
    async fn lowering_temporal_depth_removes_deeper_memory_neurons_and_reports_the_count() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{AsyncPlasticityExecutor, MemoryNeuronDetail, PlasticityConfig};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "shape-update-npu"));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));
        let exec = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            feagi_npu_plasticity::create_memory_stats_cache(),
            dyn_npu.clone(),
        )));

        let src_id = CorticalID::try_from_bytes(b"cshpsrc1").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mshpmem1").unwrap();
        let dims = CorticalAreaDimensions::new(1, 1, 1).unwrap();
        let mut src = CorticalArea::new(
            src_id,
            0,
            "src".to_string(),
            dims,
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
            0,
            "mem".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(2));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.set_plasticity_executor(exec.clone());
            manager.add_cortical_area(src.clone()).unwrap();
            manager.add_cortical_area(mem.clone()).unwrap();
            manager.refresh_all_upstream_cortical_areas_from_mappings();
        }
        let (src_idx, mem_idx) = {
            let manager = connectome.read();
            (
                manager.get_cortical_idx(&src_id).unwrap(),
                manager.get_cortical_idx(&mem_id).unwrap(),
            )
        };
        let (deep_id, shallow_id) = (50_000_000u32, 50_000_001u32);
        {
            let exec = exec.lock().unwrap();
            PlasticityExecutor::register_memory_area(
                &*exec,
                mem_idx,
                mem_id.as_base_64(),
                2,
                vec![src_idx],
                None,
                feagi_npu_plasticity::MemoryMpMode::PatternOnly,
            );
            let detail = |neuron_id, hash| MemoryNeuronDetail {
                neuron_id,
                cortical_area_idx: mem_idx,
                pattern_hash: Some(hash),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 100,
                lifespan_initial: 20,
                lifespan_growth_rate: 1.0,
                creation_burst: 0,
                last_activation_burst: 0,
                activation_count: 1,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            };
            exec.restore_long_term_memory_neurons(&[detail(deep_id, 1), detail(shallow_id, 2)])
                .unwrap();
        }
        {
            let frame = |offset| MemoryReplayFrame {
                offset,
                upstream_area_idx: src_idx,
                coords: vec![(0, 0, 0)],
                membrane_potentials: None,
            };
            let mut npu = dyn_npu.lock().unwrap();
            npu.register_memory_replay_frames(deep_id, vec![frame(0), frame(1)]);
            npu.register_memory_replay_frames(shallow_id, vec![frame(0)]);
        }

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "shape".to_string(),
                genome_title: "shape".to_string(),
                genome_description: String::new(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(src_id, src), (mem_id, mem)]),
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
        let svc = GenomeServiceImpl::new(connectome.clone());
        *svc.get_current_genome_arc().write() = Some(genome);

        // A cap change keeps every neuron and reports nothing removed.
        let info = svc
            .update_cortical_area(
                &mem_id.as_base_64(),
                HashMap::from([("memory_neuron_cap".to_string(), serde_json::json!(10))]),
            )
            .await
            .expect("cap update");
        assert!(info.memory_neurons_removed.is_none());
        assert!(exec.lock().unwrap().memory_neuron_detail(deep_id).is_some());

        let info = svc
            .update_cortical_area(
                &mem_id.as_base_64(),
                HashMap::from([("temporal_depth".to_string(), serde_json::json!(1))]),
            )
            .await
            .expect("depth update");
        let removed = info
            .memory_neurons_removed
            .expect("the depth change reports the removal");
        assert_eq!(removed.count, 1);
        assert_eq!(removed.long_term, 1);
        assert_eq!(
            removed.reasons.get("replay_offset_exceeds_temporal_depth"),
            Some(&1)
        );
        let exec = exec.lock().unwrap();
        assert!(exec.memory_neuron_detail(deep_id).is_none());
        assert!(exec.memory_neuron_detail(shallow_id).is_some());
    }

    #[tokio::test]
    async fn update_cortical_area_modulators_subscription_reaches_the_npu() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "modulator-sub-npu"));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));

        let area_id = CorticalID::try_from_bytes(b"cmodsub1").unwrap();
        let driver_id = CorticalID::modulator_driver(0);
        let area = CorticalArea::new(
            area_id,
            0,
            "subscriber".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let driver = CorticalArea::new(
            driver_id,
            0,
            "damp".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Modulator,
        )
        .unwrap();
        connectome.write().add_cortical_area(area.clone()).unwrap();
        connectome
            .write()
            .add_cortical_area(driver.clone())
            .unwrap();
        let area_idx = connectome.read().get_cortical_idx(&area_id).unwrap();

        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert(
            "damp".to_string(),
            feagi_evolutionary::ModulatorInstance {
                kind: ModulatorKind::FiringProbability,
                magnitude_percent: -70.0,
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
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: String::new(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(area_id, area), (driver_id, driver)]),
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
        let svc = GenomeServiceImpl::new(connectome);
        *svc.get_current_genome_arc().write() = Some(genome);

        svc.update_cortical_area(
            &area_id.as_base_64(),
            HashMap::from([("modulators".to_string(), serde_json::json!(["damp"]))]),
        )
        .await
        .expect("subscribe area to modulator");

        let subs = dyn_npu
            .lock()
            .unwrap()
            .modulator_area_subscriptions(area_idx);
        assert_eq!(
            subs,
            vec!["damp".to_string()],
            "area modulator subscription must be pushed to the burst engine"
        );
    }

    /// `sensory_hold_last_frame` is a metadata change: stored in genome + connectome
    /// properties, visible through get, pushed to the burst runner cache, no rebuild.
    #[tokio::test]
    async fn update_cortical_area_sensory_hold_last_frame_is_metadata_and_round_trips() {
        use super::GenomeServiceImpl;
        use crate::genome::change_classifier::{ChangeType, CorticalChangeClassifier};
        use crate::traits::{ConnectomeService, GenomeService};
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{
            BurstLoopRunner, DynamicNPU, MotorPublisher, RawFireQueueSnapshot, RustNPU,
            TracingMutex, VisualizationPublisher,
        };
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use feagi_structures::genomic::{SensoryCorticalUnit, SENSORY_HOLD_LAST_FRAME_PROPERTY};
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        struct NoViz;
        impl VisualizationPublisher for NoViz {
            fn publish_raw_fire_queue_for_agent(
                &self,
                _agent_id: &str,
                _fire_data: RawFireQueueSnapshot,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        struct NoMotor;
        impl MotorPublisher for NoMotor {
            fn publish_motor(&self, _agent_id: &str, _data: &[u8]) -> Result<(), String> {
                Ok(())
            }
        }

        assert_eq!(
            CorticalChangeClassifier::classify_changes(&HashMap::from([(
                SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                serde_json::json!(true)
            )])),
            ChangeType::Metadata,
            "sensory_hold_last_frame must not trigger a structural rebuild"
        );

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "sensory-hold-npu"));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));
        let runner = Arc::new(RwLock::new(BurstLoopRunner::new::<NoViz, NoMotor>(
            dyn_npu, None, None, 10.0,
        )));

        let imu_id = SensoryCorticalUnit::RawIMU
            .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16));
        let imu = CorticalArea::new(
            imu_id,
            0,
            "imu".to_string(),
            CorticalAreaDimensions::new(1, 1, 4).unwrap(),
            (0, 0, 0).into(),
            imu_id.as_cortical_type().unwrap(),
        )
        .unwrap();
        let custom_id = CorticalID::try_from_bytes(b"cHOLDTST").unwrap();
        let custom = CorticalArea::new(
            custom_id,
            0,
            "custom".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        connectome.write().add_cortical_area(imu.clone()).unwrap();
        connectome
            .write()
            .add_cortical_area(custom.clone())
            .unwrap();
        let neurons_before = connectome.read().get_neuron_count();

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "test".to_string(),
                genome_title: "test".to_string(),
                genome_description: String::new(),
                version: "2.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(imu_id, imu), (custom_id, custom)]),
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
        let mut svc = GenomeServiceImpl::new(connectome.clone());
        svc.set_burst_runner(runner.clone());
        *svc.get_current_genome_arc().write() = Some(genome);
        let reader = crate::impls::ConnectomeServiceImpl::new(
            connectome.clone(),
            svc.get_current_genome_arc(),
        );

        // Template default: scalar IMU holds, custom area has no hold flag.
        let imu_info = reader
            .get_cortical_area(&imu_id.as_base_64())
            .await
            .unwrap();
        assert_eq!(imu_info.sensory_hold_last_frame, Some(true));
        let custom_info = reader
            .get_cortical_area(&custom_id.as_base_64())
            .await
            .unwrap();
        assert_eq!(custom_info.sensory_hold_last_frame, None);

        // Turn it off, then on again, checking storage, read-back and the runner cache.
        let off = svc
            .update_cortical_area(
                &imu_id.as_base_64(),
                HashMap::from([(
                    SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                    serde_json::json!(false),
                )]),
            )
            .await
            .expect("update sensory_hold_last_frame=false");
        assert_eq!(off.sensory_hold_last_frame, Some(false));
        assert_eq!(
            reader
                .get_cortical_area(&imu_id.as_base_64())
                .await
                .unwrap()
                .sensory_hold_last_frame,
            Some(false)
        );
        assert_eq!(
            reader
                .get_cortical_area_properties(&imu_id.as_base_64())
                .await
                .unwrap()
                .get(SENSORY_HOLD_LAST_FRAME_PROPERTY),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            svc.get_current_genome_arc()
                .read()
                .as_ref()
                .unwrap()
                .cortical_areas[&imu_id]
                .properties
                .get(SENSORY_HOLD_LAST_FRAME_PROPERTY),
            Some(&serde_json::json!(false)),
            "stored in the genome so it survives save/load"
        );
        assert!(!runner.read().sensory_hold_areas().contains(&imu_id));

        let on = svc
            .update_cortical_area(
                &imu_id.as_base_64(),
                HashMap::from([(
                    SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                    serde_json::json!(true),
                )]),
            )
            .await
            .expect("update sensory_hold_last_frame=true");
        assert_eq!(on.sensory_hold_last_frame, Some(true));
        assert!(runner.read().sensory_hold_areas().contains(&imu_id));
        assert!(!runner.read().sensory_hold_areas().contains(&custom_id));
        assert_eq!(
            connectome.read().get_neuron_count(),
            neurons_before,
            "metadata update must not rebuild neurons"
        );

        let bad = svc
            .update_cortical_area(
                &imu_id.as_base_64(),
                HashMap::from([(
                    SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                    serde_json::json!("yes"),
                )]),
            )
            .await;
        assert!(bad.is_err(), "non-boolean value must be rejected");
    }

    /// Genome with one subscriber area, a `synaptic.reward` modulator ("pleasure") and a
    /// `neuro.firing_probability` modulator ("damp"), each with a driver area, over a live NPU.
    fn modulator_runtime_fixture() -> (
        super::GenomeServiceImpl,
        std::sync::Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        feagi_structures::genomic::cortical_area::CorticalID,
        u32,
    ) {
        use super::GenomeServiceImpl;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use feagi_structures::genomic::ModulatorKind;
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "modulator-rename-npu",
        ));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));
        let mk = |id: CorticalID, name: &str, kind: CorticalAreaType| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                kind,
            )
            .unwrap()
        };
        let area_id = CorticalID::try_from_bytes(b"cmodrn01").unwrap();
        let pleasure_driver = CorticalID::modulator_driver(0);
        let damp_driver = CorticalID::modulator_driver(1);
        let area = mk(
            area_id,
            "subscriber",
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        );
        let drivers = [
            mk(pleasure_driver, "pleasure", CorticalAreaType::Modulator),
            mk(damp_driver, "damp", CorticalAreaType::Modulator),
        ];
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(area.clone()).unwrap();
            for driver in &drivers {
                manager.add_cortical_area(driver.clone()).unwrap();
            }
        }
        let area_idx = connectome.read().get_cortical_idx(&area_id).unwrap();
        let instance = |kind, driver_cortical_id| feagi_evolutionary::ModulatorInstance {
            kind,
            magnitude_percent: 100.0,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id,

            recency_window_bursts: None,
        };
        let mut modulators = feagi_evolutionary::ModulatorRegistry::new();
        modulators.insert(
            "pleasure".to_string(),
            instance(ModulatorKind::Reward, pleasure_driver),
        );
        modulators.insert(
            "damp".to_string(),
            instance(ModulatorKind::FiringProbability, damp_driver),
        );
        let mut cortical_areas = HashMap::from([(area_id, area)]);
        for driver in drivers {
            cortical_areas.insert(driver.cortical_id, driver);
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
            cortical_areas,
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
        let svc = GenomeServiceImpl::new(connectome);
        *svc.get_current_genome_arc().write() = Some(genome);
        (svc, dyn_npu, area_id, area_idx)
    }

    #[tokio::test]
    async fn modulator_rename_and_force_delete_update_runtime_groups_and_subscriptions() {
        use crate::traits::GenomeService;

        let (svc, npu, area_id, area_idx) = modulator_runtime_fixture();
        svc.update_cortical_area(
            &area_id.as_base_64(),
            std::collections::HashMap::from([(
                "modulators".to_string(),
                serde_json::json!(["damp"]),
            )]),
        )
        .await
        .expect("subscribe area to neuromodulator");
        // A mapping rule listing "pleasure" is registered by allocating its modulation group.
        let group = npu
            .lock()
            .unwrap()
            .allocate_modulation_group(&["pleasure".to_string()]);
        assert_ne!(group, 0, "pleasure must resolve to a synaptic group");

        svc.rename_modulator("pleasure", "joy".to_string())
            .await
            .expect("rename synaptic modulator");
        svc.rename_modulator("damp", "calm".to_string())
            .await
            .expect("rename neuro modulator");
        {
            let npu = npu.lock().unwrap();
            assert_eq!(
                npu.modulation_group_instance_ids(group),
                vec!["joy".to_string()],
                "group table must follow the rename"
            );
            assert_eq!(
                npu.modulator_area_subscriptions(area_idx),
                vec!["calm".to_string()],
                "area subscription must follow the rename"
            );
        }

        svc.delete_modulator("joy", true)
            .await
            .expect("force delete synaptic modulator");
        svc.delete_modulator("calm", true)
            .await
            .expect("force delete neuro modulator");
        let npu = npu.lock().unwrap();
        assert!(
            npu.modulation_group_instance_ids(group).is_empty(),
            "deleted id must leave the group table"
        );
        assert!(npu.modulator_area_subscriptions(area_idx).is_empty());
    }

    #[tokio::test]
    async fn classifier_reward_sources_follow_modulator_rename_and_delete() {
        use crate::traits::GenomeService;

        let (svc, _npu, _area_id, _area_idx) = modulator_runtime_fixture();
        let classifier = feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-src".to_string(),
            name: "src".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: "smem".to_string(),
            class_memory_id: "cmem".to_string(),
            error_area_id: "err".to_string(),
            reward_training: true,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: vec!["pleasure".to_string()],
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: std::collections::HashMap::new(),
        };
        svc.get_current_genome_arc()
            .write()
            .as_mut()
            .unwrap()
            .classifiers
            .insert(classifier.classifier_id.clone(), classifier.clone());
        svc.connectome.write().upsert_classifier(classifier);

        let sources = |svc: &super::GenomeServiceImpl| -> (Vec<String>, Vec<String>) {
            let genome = svc.get_current_genome_arc();
            let genome_ids = genome.read().as_ref().unwrap().classifiers["clf-src"]
                .reward_modulator_ids
                .clone();
            let runtime_ids = svc
                .connectome
                .read()
                .get_classifier("clf-src")
                .unwrap()
                .reward_modulator_ids
                .clone();
            (genome_ids, runtime_ids)
        };
        svc.rename_modulator("pleasure", "joy".to_string())
            .await
            .expect("rename");
        assert_eq!(
            sources(&svc),
            (vec!["joy".to_string()], vec!["joy".to_string()])
        );
        svc.delete_modulator("joy", true)
            .await
            .expect("force delete");
        assert_eq!(sources(&svc), (Vec::new(), Vec::new()));
    }

    #[tokio::test]
    async fn modulator_adopts_an_existing_area_and_leaves_it_on_delete() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _area_idx) = modulator_runtime_fixture();
        let write = |duration: u16| feagi_evolutionary::ModulatorWrite {
            kind: "synaptic.reward".to_string(),
            magnitude_percent: -100.0,
            effect_duration_bursts: duration,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: Some(area_id.as_base_64()),

            recency_window_bursts: None,
        };
        let err = svc
            .create_modulator("slow".to_string(), write(3))
            .await
            .expect_err("an adopted driver keeps its own timing");
        assert!(matches!(err, ServiceError::InvalidInput(_)), "{err:?}");

        let created = svc
            .create_modulator("ouch".to_string(), write(1))
            .await
            .expect("adopt existing area");
        assert_eq!(created["driver_cortical_id"], area_id.as_base_64());
        let err = svc
            .create_modulator("ouch2".to_string(), write(1))
            .await
            .expect_err("one modulator per adopted area");
        assert!(matches!(err, ServiceError::Conflict(_)), "{err:?}");

        svc.delete_modulator("ouch", true)
            .await
            .expect("delete adopting modulator");
        let genome = svc.get_current_genome_arc();
        let genome = genome.read();
        let genome = genome.as_ref().unwrap();
        assert!(!genome.modulators.contains("ouch"));
        assert!(
            genome.cortical_areas.contains_key(&area_id),
            "the adopted area stays"
        );
    }

    /// Gives the fixture's driver areas names that differ from the modulator ids, so a count of
    /// an id in the saved genome counts references only.
    fn rename_fixture_drivers(svc: &super::GenomeServiceImpl) {
        use feagi_structures::genomic::cortical_area::CorticalID;
        for (index, name) in [(0u32, "driver_a"), (1u32, "driver_b")] {
            let id = CorticalID::modulator_driver(index);
            svc.connectome
                .write()
                .get_cortical_area_mut(&id)
                .unwrap()
                .name = name.to_string();
            svc.get_current_genome_arc()
                .write()
                .as_mut()
                .unwrap()
                .cortical_areas
                .get_mut(&id)
                .unwrap()
                .name = name.to_string();
        }
    }

    async fn saved_genome_text(svc: &super::GenomeServiceImpl) -> String {
        use crate::traits::GenomeService;
        use crate::types::SaveGenomeParams;
        svc.save_genome(SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save genome")
    }

    #[tokio::test]
    async fn reset_connectome_clears_the_runtime_genome() {
        use crate::traits::GenomeService;
        use crate::types::SaveGenomeParams;

        let (svc, _npu, _area_id, _area_idx) = modulator_runtime_fixture();
        assert!(!saved_genome_text(&svc).await.is_empty());
        svc.reset_connectome().await.expect("reset");
        assert!(svc.get_current_genome_arc().read().is_none());
        let saved = svc
            .save_genome(SaveGenomeParams {
                genome_id: None,
                genome_title: None,
            })
            .await;
        let err = saved.expect_err("save after reset must fail");
        assert!(err.to_string().contains("No RuntimeGenome stored"), "{err}");
    }

    #[tokio::test]
    async fn saved_genome_has_no_stale_modulator_id_after_rename_or_force_delete() {
        use crate::traits::GenomeService;

        let (svc, _npu, area_id, _area_idx) = modulator_runtime_fixture();
        rename_fixture_drivers(&svc);
        svc.update_cortical_area(
            &area_id.as_base_64(),
            std::collections::HashMap::from([(
                "modulators".to_string(),
                serde_json::json!(["damp"]),
            )]),
        )
        .await
        .expect("subscribe area");
        assert!(saved_genome_text(&svc).await.contains("damp"));

        svc.rename_modulator("damp", "calm".to_string())
            .await
            .expect("rename");
        let saved = saved_genome_text(&svc).await;
        assert_eq!(saved.matches("damp").count(), 0, "stale id after rename");
        let area_modulators = svc
            .connectome
            .read()
            .get_cortical_area(&area_id)
            .unwrap()
            .properties["modulators"]
            .clone();
        assert_eq!(area_modulators, serde_json::json!(["calm"]));
        assert!(saved.contains("calm"));

        svc.delete_modulator("calm", true)
            .await
            .expect("force delete");
        let saved = saved_genome_text(&svc).await;
        assert_eq!(saved.matches("calm").count(), 0, "stale id after delete");
    }

    #[tokio::test]
    async fn saved_genome_has_no_stale_id_after_deleting_an_adopted_modulators_area() {
        use crate::impls::ConnectomeServiceImpl;
        use crate::traits::{ConnectomeService, GenomeService};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let (svc, _npu, area_id, _area_idx) = modulator_runtime_fixture();
        rename_fixture_drivers(&svc);
        svc.create_modulator(
            "adopted".to_string(),
            feagi_evolutionary::ModulatorWrite {
                kind: "synaptic.reward".to_string(),
                magnitude_percent: -100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                driver_cortical_id: Some(area_id.as_base_64()),
                recency_window_bursts: None,
            },
        )
        .await
        .expect("adopt existing area");
        // A second area lists the adopted modulator in a mapping rule and in its subscriptions.
        let other_id = CorticalID::try_from_bytes(b"cmodrn02").unwrap();
        let mut other = CorticalArea::new(
            other_id,
            0,
            "other".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (5, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        other.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ area_id.as_base_64(): [{ "modulators": ["adopted"] }] }),
        );
        other
            .properties
            .insert("modulators".to_string(), serde_json::json!(["adopted"]));
        svc.connectome
            .write()
            .add_cortical_area(other.clone())
            .unwrap();
        svc.get_current_genome_arc()
            .write()
            .as_mut()
            .unwrap()
            .cortical_areas
            .insert(other_id, other);
        assert!(saved_genome_text(&svc).await.contains("adopted"));

        let connectome_svc =
            ConnectomeServiceImpl::new(svc.connectome.clone(), svc.get_current_genome_arc());
        connectome_svc
            .delete_cortical_area(&area_id.as_base_64())
            .await
            .expect("delete adopted area");
        let saved = saved_genome_text(&svc).await;
        assert_eq!(
            saved.matches("adopted").count(),
            0,
            "stale id after area delete"
        );
    }

    /// Amalgamation creates imported areas through `create_cortical_areas`. Classifier-assembly
    /// properties must survive it, and an area subscription stored by it binds only after a
    /// later modulator sync (here the `update_cortical_area` re-apply the handler runs).
    #[tokio::test]
    async fn created_area_keeps_classifier_properties_and_binds_subscription_on_reapply() {
        use crate::traits::GenomeService;
        use crate::types::CreateCorticalAreaParams;

        let (svc, npu, _area_id, _area_idx) = modulator_runtime_fixture();
        let new_id =
            feagi_structures::genomic::cortical_area::CorticalID::try_from_bytes(b"cnewsub1")
                .unwrap();
        let id = new_id.as_base_64();
        let properties = std::collections::HashMap::from([
            (
                "classifier_role".to_string(),
                serde_json::json!("sample_memory"),
            ),
            ("classifier_assembly".to_string(), serde_json::json!(true)),
            ("modulators".to_string(), serde_json::json!(["damp"])),
        ]);
        svc.create_cortical_areas(vec![CreateCorticalAreaParams {
            cortical_id: id.clone(),
            name: "imported".to_string(),
            dimensions: (1, 1, 1),
            position: (50, 0, 0),
            area_type: "Custom".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: Some(properties),
        }])
        .await
        .expect("create imported area");
        {
            let genome = svc.get_current_genome_arc();
            let genome = genome.read();
            let props = &genome.as_ref().unwrap().cortical_areas[&new_id].properties;
            assert_eq!(props["classifier_role"], "sample_memory");
            assert_eq!(props["classifier_assembly"], true);
            assert_eq!(props["modulators"], serde_json::json!(["damp"]));
        }
        let idx = svc.connectome.read().get_cortical_idx(&new_id).unwrap();
        assert!(
            npu.lock()
                .unwrap()
                .modulator_area_subscriptions(idx)
                .is_empty(),
            "create_cortical_areas does not bind area subscriptions"
        );
        svc.update_cortical_area(
            &id,
            std::collections::HashMap::from([(
                "modulators".to_string(),
                serde_json::json!(["damp"]),
            )]),
        )
        .await
        .expect("re-apply subscription");
        assert_eq!(
            npu.lock().unwrap().modulator_area_subscriptions(idx),
            vec!["damp".to_string()]
        );
    }

    #[tokio::test]
    async fn update_cortical_area_rejects_unknown_and_synaptic_modulator_ids() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let id = area_id.as_base_64();
        for (ids, needle) in [
            (serde_json::json!(["ghost"]), "ghost"),
            (serde_json::json!(["damp", "ghost"]), "ghost"),
            (serde_json::json!(["pleasure"]), "pleasure"),
            (serde_json::json!(["damp", "pleasure"]), "pleasure"),
        ] {
            let err = svc
                .update_cortical_area(
                    &id,
                    std::collections::HashMap::from([("modulators".to_string(), ids.clone())]),
                )
                .await
                .expect_err("invalid area modulator list must be rejected");
            match err {
                ServiceError::InvalidInput(message) => {
                    assert!(message.contains(needle), "{ids}: {message}");
                }
                other => panic!("expected InvalidInput for {ids}, got {other:?}"),
            }
        }
        svc.update_cortical_area(
            &id,
            std::collections::HashMap::from([(
                "modulators".to_string(),
                serde_json::json!(["damp"]),
            )]),
        )
        .await
        .expect("a defined neuro.* id is accepted");
        svc.update_cortical_area(
            &id,
            std::collections::HashMap::from([("modulators".to_string(), serde_json::json!([]))]),
        )
        .await
        .expect("clearing subscriptions is accepted");
    }

    #[tokio::test]
    async fn memory_formation_is_listed_and_rejected_on_non_memory_areas() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let types = svc.list_modulator_types().await.unwrap();
        assert!(types.contains(&"memory.formation".to_string()), "{types:?}");
        {
            let arc = svc.get_current_genome_arc();
            let mut guard = arc.write();
            let genome = guard.as_mut().unwrap();
            genome.modulators.insert(
                "forget_none".to_string(),
                feagi_evolutionary::ModulatorInstance {
                    kind: feagi_structures::genomic::ModulatorKind::MemoryFormation,
                    magnitude_percent: -100.0,
                    effect_duration_bursts: 1,
                    rest_bursts: 0,
                    graded: false,
                    full_scale_potential: None,
                    driver_cortical_id:
                        feagi_structures::genomic::cortical_area::CorticalID::modulator_driver(1),

                    recency_window_bursts: None,
                },
            );
        }
        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                std::collections::HashMap::from([(
                    "modulators".to_string(),
                    serde_json::json!(["forget_none"]),
                )]),
            )
            .await
            .expect_err("a non-memory area must not subscribe to memory.formation");
        match err {
            ServiceError::InvalidInput(message) => {
                assert!(message.contains("not a memory area"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn memory_freeze_is_listed_and_rejected_on_non_memory_areas() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let types = svc.list_modulator_types().await.unwrap();
        assert!(types.contains(&"memory.freeze".to_string()), "{types:?}");
        {
            let arc = svc.get_current_genome_arc();
            let mut guard = arc.write();
            let genome = guard.as_mut().unwrap();
            genome.modulators.insert(
                "hold".to_string(),
                feagi_evolutionary::ModulatorInstance {
                    kind: feagi_structures::genomic::ModulatorKind::MemoryFreeze,
                    magnitude_percent: 100.0,
                    effect_duration_bursts: 1,
                    rest_bursts: 0,
                    graded: false,
                    full_scale_potential: None,
                    driver_cortical_id:
                        feagi_structures::genomic::cortical_area::CorticalID::modulator_driver(1),

                    recency_window_bursts: None,
                },
            );
        }
        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                std::collections::HashMap::from([(
                    "modulators".to_string(),
                    serde_json::json!(["hold"]),
                )]),
            )
            .await
            .expect_err("a non-memory area must not subscribe to memory.freeze");
        match err {
            ServiceError::InvalidInput(message) => {
                assert!(message.contains("not a memory area"), "{message}");
                assert!(message.contains("memory.freeze"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn memory_capture_is_listed_and_rejected_on_non_memory_areas() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let types = svc.list_modulator_types().await.unwrap();
        assert!(types.contains(&"memory.capture".to_string()), "{types:?}");
        {
            let arc = svc.get_current_genome_arc();
            let mut guard = arc.write();
            let genome = guard.as_mut().unwrap();
            genome.modulators.insert(
                "rec".to_string(),
                feagi_evolutionary::ModulatorInstance {
                    kind: feagi_structures::genomic::ModulatorKind::MemoryCapture,
                    magnitude_percent: 50.0,
                    effect_duration_bursts: 1,
                    rest_bursts: 0,
                    graded: false,
                    full_scale_potential: None,
                    driver_cortical_id:
                        feagi_structures::genomic::cortical_area::CorticalID::modulator_driver(1),

                    recency_window_bursts: None,
                },
            );
        }
        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                std::collections::HashMap::from([(
                    "modulators".to_string(),
                    serde_json::json!(["rec"]),
                )]),
            )
            .await
            .expect_err("a non-memory area must not subscribe to memory.capture");
        match err {
            ServiceError::InvalidInput(message) => {
                assert!(message.contains("not a memory area"), "{message}");
                assert!(message.contains("memory.capture"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn memory_forget_is_listed_and_rejected_on_non_memory_areas() {
        use crate::traits::GenomeService;
        use crate::types::ServiceError;

        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let types = svc.list_modulator_types().await.unwrap();
        assert!(types.contains(&"memory.forget".to_string()), "{types:?}");
        {
            let arc = svc.get_current_genome_arc();
            let mut guard = arc.write();
            let genome = guard.as_mut().unwrap();
            genome.modulators.insert(
                "fade".to_string(),
                feagi_evolutionary::ModulatorInstance {
                    kind: feagi_structures::genomic::ModulatorKind::MemoryForget,
                    magnitude_percent: 40.0,
                    effect_duration_bursts: 1,
                    rest_bursts: 0,
                    graded: false,
                    full_scale_potential: None,
                    driver_cortical_id:
                        feagi_structures::genomic::cortical_area::CorticalID::modulator_driver(1),
                    recency_window_bursts: Some(5),
                },
            );
        }
        let err = svc
            .update_cortical_area(
                &area_id.as_base_64(),
                std::collections::HashMap::from([(
                    "modulators".to_string(),
                    serde_json::json!(["fade"]),
                )]),
            )
            .await
            .expect_err("a non-memory area must not subscribe to memory.forget");
        match err {
            ServiceError::InvalidInput(message) => {
                assert!(message.contains("not a memory area"), "{message}");
                assert!(message.contains("memory.forget"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn parameter_queue_normalizes_per_axis_increment_to_full_vector() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::{increment_from_parameter_update, ParameterUpdateQueue};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cincrsv1").unwrap();
        let mut area = CorticalArea::new(
            area_id,
            10,
            "increment-test".to_string(),
            CorticalAreaDimensions::new(4, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        area.properties
            .insert("firing_threshold".to_string(), serde_json::json!(0.5));
        area.properties.insert(
            "firing_threshold_increment_x".to_string(),
            serde_json::json!(1.0),
        );
        area.properties.insert(
            "firing_threshold_increment_y".to_string(),
            serde_json::json!(2.0),
        );
        area.properties.insert(
            "firing_threshold_increment_z".to_string(),
            serde_json::json!(3.0),
        );

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(area).unwrap();
        }

        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome, queue.clone());

        let mut changes = HashMap::new();
        changes.insert(
            "firing_threshold_increment_x".to_string(),
            serde_json::json!(10),
        );
        svc.update_cortical_area(&area_id.as_base_64(), changes)
            .await
            .expect("parameter update");

        let pending = queue.drain_all();
        let increment_updates: Vec<_> = pending
            .iter()
            .filter(|u| u.parameter_name == "neuron_fire_threshold_increment")
            .collect();
        assert_eq!(increment_updates.len(), 1);
        assert_eq!(
            increment_from_parameter_update(increment_updates[0]),
            Some((0.5, [10.0, 2.0, 3.0]))
        );
        assert!(pending
            .iter()
            .all(|u| u.parameter_name != "firing_threshold_increment_x"));
    }

    #[tokio::test]
    async fn parameter_queue_rewrites_gradient_when_base_changes() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::{increment_from_parameter_update, ParameterUpdateQueue};
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"cincrsv2").unwrap();
        let mut area = CorticalArea::new(
            area_id,
            11,
            "increment-base-test".to_string(),
            CorticalAreaDimensions::new(3, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        area.properties
            .insert("firing_threshold".to_string(), serde_json::json!(1.0));
        area.properties.insert(
            "firing_threshold_increment_x".to_string(),
            serde_json::json!(100.0),
        );
        area.properties.insert(
            "firing_threshold_increment_y".to_string(),
            serde_json::json!(0.0),
        );
        area.properties.insert(
            "firing_threshold_increment_z".to_string(),
            serde_json::json!(0.0),
        );

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(area).unwrap();
        }

        let queue = ParameterUpdateQueue::new();
        let svc = GenomeServiceImpl::new_with_parameter_queue(connectome, queue.clone());

        let mut changes = HashMap::new();
        changes.insert("neuron_fire_threshold".to_string(), serde_json::json!(5));
        svc.update_cortical_area(&area_id.as_base_64(), changes)
            .await
            .expect("parameter update");

        let pending = queue.drain_all();
        let increment_updates: Vec<_> = pending
            .iter()
            .filter(|u| u.parameter_name == "neuron_fire_threshold_increment")
            .collect();
        assert_eq!(increment_updates.len(), 1);
        assert_eq!(
            increment_from_parameter_update(increment_updates[0]),
            Some((5.0, [100.0, 0.0, 0.0]))
        );
        assert!(pending
            .iter()
            .all(|u| u.parameter_name != "neuron_fire_threshold"));
    }

    /// The classifier field attach writes `memory_twin_areas` through the same
    /// cortical-area update the API uses. Scan injection reads that map, so a
    /// dropped write leaves the detection twin dark.
    #[tokio::test]
    async fn classifier_field_twin_map_survives_area_update() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use feagi_brain_development::ConnectomeManager;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let field_a = CorticalID::try_from_bytes(b"cfield01").unwrap();
        let field_b = CorticalID::try_from_bytes(b"cfield02").unwrap();
        let twin_a = CorticalID::try_from_bytes(b"ctwin001").unwrap();
        let twin_b = CorticalID::try_from_bytes(b"ctwin002").unwrap();

        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("init_lifespan".to_string(), serde_json::json!(9));
        mem.properties
            .insert("memory_twin_areas".to_string(), serde_json::json!({}));

        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing()));
        {
            let mut manager = connectome.write();
            manager.add_cortical_area(mem.clone()).unwrap();
        }
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "clf".to_string(),
                genome_title: "clf".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(mem_id, mem)]),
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
        let svc = GenomeServiceImpl::new(Arc::clone(&connectome));
        *svc.get_current_genome_arc().write() = Some(genome);

        let mut both = HashMap::new();
        both.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({
                field_a.as_base_64(): twin_a.as_base_64(),
                field_b.as_base_64(): twin_b.as_base_64(),
            }),
        );
        svc.update_cortical_area(&mem_id.as_base_64(), both)
            .await
            .expect("field twin map must be stored");

        {
            let manager = connectome.read();
            let area = manager.get_cortical_area(&mem_id).unwrap();
            let twins = area
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("memory_twin_areas must remain an object");
            assert_eq!(
                twins
                    .get(&field_a.as_base_64())
                    .and_then(|value| value.as_str()),
                Some(twin_a.as_base_64().as_str())
            );
            assert_eq!(
                twins
                    .get(&field_b.as_base_64())
                    .and_then(|value| value.as_str()),
                Some(twin_b.as_base_64().as_str())
            );
            assert_eq!(
                area.properties
                    .get("init_lifespan")
                    .and_then(|value| value.as_u64()),
                Some(9),
                "recording a twin target must not rebuild or wipe kernel memory"
            );
        }

        let mut moved = HashMap::new();
        moved.insert("coordinates_3d".to_string(), serde_json::json!([4, 5, 6]));
        svc.update_cortical_area(&mem_id.as_base_64(), moved)
            .await
            .expect("position update");
        {
            let manager = connectome.read();
            let area = manager.get_cortical_area(&mem_id).unwrap();
            let twins = area
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .expect("a position update must keep the twin map");
            assert_eq!(twins.len(), 2);
            assert_eq!(area.position.x, 4);
        }

        let mut remaining = HashMap::new();
        remaining.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({
                field_a.as_base_64(): twin_a.as_base_64(),
            }),
        );
        svc.update_cortical_area(&mem_id.as_base_64(), remaining)
            .await
            .expect("detach one field");
        {
            let manager = connectome.read();
            let twins = manager
                .get_cortical_area(&mem_id)
                .unwrap()
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .unwrap();
            assert!(twins.get(&field_b.as_base_64()).is_none());
            assert!(twins.get(&field_a.as_base_64()).is_some());
        }

        let mut invalid = HashMap::new();
        invalid.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!("not-a-map"),
        );
        let rejected = svc
            .update_cortical_area(&mem_id.as_base_64(), invalid)
            .await;
        assert!(rejected.is_err(), "a non-object twin map must be rejected");
        let manager = connectome.read();
        let twins = manager
            .get_cortical_area(&mem_id)
            .unwrap()
            .properties
            .get("memory_twin_areas")
            .and_then(|value| value.as_object())
            .unwrap();
        assert!(
            twins.get(&field_a.as_base_64()).is_some(),
            "a rejected twin-map write must leave the previous map in place"
        );
    }

    use std::sync::Arc;

    /// IPU-like area on a real NPU, present in both the connectome and the RuntimeGenome.
    struct ResizeFixture {
        area_id: feagi_structures::genomic::cortical_area::CorticalID,
        npu: Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        connectome: Arc<parking_lot::RwLock<feagi_brain_development::ConnectomeManager>>,
        genome_store: Arc<parking_lot::RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    }

    /// `id` must be unique per test: the StateManager is a process-wide singleton.
    fn resize_fixture(id: &[u8; 8], dims: (u32, u32, u32), dev_count: u64) -> ResizeFixture {
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
            IOCorticalAreaConfigurationFlag,
        };
        use parking_lot::RwLock;

        let area_id = CorticalID::try_from_bytes(id).unwrap();
        let mut area = CorticalArea::new(
            area_id,
            0,
            "input-like".to_string(),
            CorticalAreaDimensions::new(dims.0, dims.1, dims.2).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        for (k, v) in [
            ("mp_driven_psp", serde_json::json!(true)),
            ("psp_uniform_distribution", serde_json::json!(true)),
            ("firing_threshold", serde_json::json!(3.0)),
            ("leak_coefficient", serde_json::json!(0.25)),
            ("dev_count", serde_json::json!(dev_count)),
            (
                "cortical_dimensions_per_device",
                serde_json::json!([dims.0 as u64 / dev_count, dims.1, dims.2]),
            ),
        ] {
            area.properties.insert(k.to_string(), v);
        }

        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(
                RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).expect("npu"),
            ),
            "ResizeFixtureNpu",
        ));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.add_cortical_area(area.clone()).unwrap();
            manager.create_neurons_for_area(&area_id).unwrap();
            manager.sync_cortical_area_flags_to_npu().unwrap();
        }
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "resize".to_string(),
                genome_title: "resize".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(area_id, area)]),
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
        ResizeFixture {
            area_id,
            npu,
            connectome,
            genome_store: Arc::new(RwLock::new(Some(genome))),
        }
    }

    fn resize(
        f: &ResizeFixture,
        changes: HashMap<String, serde_json::Value>,
    ) -> crate::types::CorticalAreaInfo {
        super::GenomeServiceImpl::do_localized_rebuild(
            &f.area_id.as_base_64(),
            changes,
            f.connectome.clone(),
            f.genome_store.clone(),
            None,
        )
        .expect("localized rebuild")
    }

    /// A resize keeps the area's neuron parameters and PSP flags, in the connectome, the
    /// RuntimeGenome, and the NPU, and the neurons are rebuilt with the stored threshold/leak.
    #[test]
    fn resize_preserves_area_properties_in_connectome_genome_and_npu() {
        let f = resize_fixture(b"cst_rsa_", (4, 2, 1), 2);
        let changes = HashMap::from([("dimensions".to_string(), serde_json::json!([6, 2, 1]))]);
        let info = resize(&f, changes);
        assert_eq!(info.dimensions, (6, 2, 1));

        let check = |props: &HashMap<String, serde_json::Value>, place: &str| {
            assert_eq!(
                props.get("mp_driven_psp"),
                Some(&serde_json::json!(true)),
                "{place}"
            );
            assert_eq!(
                props.get("psp_uniform_distribution"),
                Some(&serde_json::json!(true)),
                "{place}"
            );
            assert_eq!(
                props.get("firing_threshold"),
                Some(&serde_json::json!(3.0)),
                "{place}"
            );
            assert_eq!(
                props.get("leak_coefficient"),
                Some(&serde_json::json!(0.25)),
                "{place}"
            );
        };
        check(
            &f.connectome
                .read()
                .get_cortical_area(&f.area_id)
                .unwrap()
                .properties,
            "connectome",
        );
        check(
            &f.genome_store
                .read()
                .as_ref()
                .unwrap()
                .cortical_areas
                .get(&f.area_id)
                .unwrap()
                .properties,
            "RuntimeGenome",
        );

        let npu = f.npu.lock().unwrap();
        assert!(
            npu.get_mp_driven_psp_for_cortical(&f.area_id),
            "NPU mp_driven_psp"
        );
        assert!(
            npu.get_psp_uniform_distribution_for_cortical(&f.area_id),
            "NPU psp_uniform_distribution"
        );
        let idx = f.connectome.read().get_cortical_idx(&f.area_id).unwrap();
        let neurons = npu.get_neurons_in_cortical_area(idx);
        assert_eq!(neurons.len(), 12);
        let first = neurons[0] as usize;
        assert_eq!(
            npu.get_neuron_property_by_index(first, "threshold"),
            Some(3.0)
        );
        assert_eq!(
            npu.get_neuron_property_by_index(first, "leak_coefficient"),
            Some(0.25)
        );
    }

    /// Two areas on a real NPU: `edited` (a custom area that is resized) and `other` (built from
    /// the given type and optional PSP uniformity property).
    fn two_area_fixture(
        other_bytes: &[u8; 8],
        other_type: feagi_structures::genomic::cortical_area::CorticalAreaType,
        other_psp: Option<bool>,
    ) -> (
        ResizeFixture,
        feagi_structures::genomic::cortical_area::CorticalID,
    ) {
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;

        let edited_id = CorticalID::try_from_bytes(b"cst_pa01").unwrap();
        let other_id = CorticalID::try_from_bytes(other_bytes).unwrap();
        let edited = CorticalArea::new(
            edited_id,
            0,
            "edited".to_string(),
            CorticalAreaDimensions::new(4, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut other = CorticalArea::new(
            other_id,
            0,
            "other".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            other_type,
        )
        .unwrap();
        if let Some(v) = other_psp {
            other.properties.insert(
                feagi_structures::genomic::cortical_area::PSP_UNIFORM_DISTRIBUTION_KEY.to_string(),
                serde_json::json!(v),
            );
        }
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(
                RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).expect("npu"),
            ),
            "TwoAreaFixtureNpu",
        ));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.add_cortical_area(edited.clone()).unwrap();
            manager.create_neurons_for_area(&edited_id).unwrap();
            manager.add_cortical_area(other.clone()).unwrap();
            manager.sync_cortical_area_flags_to_npu().unwrap();
        }
        // The stored areas carry the indices the manager assigned.
        let stored: HashMap<_, _> = {
            let manager = connectome.read();
            [edited_id, other_id]
                .into_iter()
                .map(|id| (id, manager.get_cortical_area(&id).unwrap().clone()))
                .collect()
        };
        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "two-area".to_string(),
                genome_title: "two-area".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: stored,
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
        (
            ResizeFixture {
                area_id: edited_id,
                npu,
                connectome,
                genome_store: Arc::new(RwLock::new(Some(genome))),
            },
            other_id,
        )
    }

    /// Save the genome to JSON and load it back into the genome store and the connectome's
    /// areas, then push the flags to the NPU, as a save followed by a reload does.
    fn reload_two_area_fixture(f: &ResizeFixture) {
        let json = {
            let guard = f.genome_store.read();
            feagi_evolutionary::save_genome_to_json(guard.as_ref().unwrap()).unwrap()
        };
        let (loaded, _) = feagi_evolutionary::load_genome_with_report(&json).unwrap();
        {
            let mut manager = f.connectome.write();
            for (id, area) in &loaded.cortical_areas {
                if let Some(live) = manager.get_cortical_area_mut(id) {
                    *live = area.clone();
                }
            }
            manager.sync_cortical_area_flags_to_npu().unwrap();
        }
        *f.genome_store.write() = Some(loaded);
    }

    /// Editing area A leaves area B's PSP uniformity unchanged: stored property and NPU flag,
    /// with and without a save and reload before the edit.
    #[test]
    fn editing_one_area_leaves_another_areas_psp_uniformity_unchanged() {
        use feagi_brain_development::models::CorticalAreaExt;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, CustomCorticalType, MemoryCorticalType,
        };
        let cases = [
            (
                b"cst_pb01",
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                Some(true),
                true,
            ),
            (
                b"mst_pb01",
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
                None,
                true,
            ),
            (
                b"mst_pb02",
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
                Some(true),
                true,
            ),
        ];
        let mut bad = Vec::new();
        for reload in [false, true] {
            for (bytes, ty, psp, want) in cases {
                let (f, other_id) = two_area_fixture(bytes, ty, psp);
                if reload {
                    reload_two_area_fixture(&f);
                }
                let changes =
                    HashMap::from([("dimensions".to_string(), serde_json::json!([6, 2, 1]))]);
                resize(&f, changes);
                let stored = f
                    .connectome
                    .read()
                    .get_cortical_area(&other_id)
                    .unwrap()
                    .psp_uniform_distribution();
                let in_genome = f
                    .genome_store
                    .read()
                    .as_ref()
                    .unwrap()
                    .cortical_areas
                    .get(&other_id)
                    .unwrap()
                    .psp_uniform_distribution();
                let flag = f
                    .npu
                    .lock()
                    .unwrap()
                    .get_psp_uniform_distribution_for_cortical(&other_id);
                if stored != want || in_genome != want || flag != want {
                    bad.push(format!(
                        "reload={reload} {ty:?} stored={psp:?}: want {want}, connectome {stored}, genome {in_genome}, npu {flag}"
                    ));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "area B changed after editing area A: {bad:#?}"
        );
    }

    /// A plain resize of an IPU/OPU area re-derives the per-device size from the new total.
    #[test]
    fn resize_rederives_per_device_dimensions() {
        let f = resize_fixture(b"cst_rsb_", (4, 2, 1), 2);
        let changes = HashMap::from([("dimensions".to_string(), serde_json::json!([6, 4, 1]))]);
        resize(&f, changes);
        let want = serde_json::json!([3, 4, 1]);
        assert_eq!(
            f.connectome
                .read()
                .get_cortical_area(&f.area_id)
                .unwrap()
                .properties
                .get("cortical_dimensions_per_device"),
            Some(&want),
            "connectome"
        );
        assert_eq!(
            f.genome_store
                .read()
                .as_ref()
                .unwrap()
                .cortical_areas
                .get(&f.area_id)
                .unwrap()
                .properties
                .get("cortical_dimensions_per_device"),
            Some(&want),
            "RuntimeGenome"
        );
        // A caller-sent per-device size still wins and is stored as sent.
        let changes = HashMap::from([
            (
                "cortical_dimensions_per_device".to_string(),
                serde_json::json!([5, 1, 1]),
            ),
            ("dev_count".to_string(), serde_json::json!(2)),
        ]);
        let info = resize(&f, changes);
        assert_eq!(info.dimensions, (10, 1, 1));
    }

    /// After a resize, the per-area neuron count equals the new voxel count (cache and state).
    #[test]
    fn resize_updates_neuron_count_cache() {
        let f = resize_fixture(b"cst_rsc_", (4, 2, 1), 2);
        assert_eq!(f.connectome.read().get_neuron_count_in_area(&f.area_id), 8);
        resize(
            &f,
            HashMap::from([("dimensions".to_string(), serde_json::json!([6, 4, 1]))]),
        );
        assert_eq!(
            f.connectome.read().get_neuron_count_in_area(&f.area_id),
            24,
            "cache after growing"
        );
        resize(
            &f,
            HashMap::from([("dimensions".to_string(), serde_json::json!([2, 1, 1]))]),
        );
        assert_eq!(
            f.connectome.read().get_neuron_count_in_area(&f.area_id),
            2,
            "cache after shrinking"
        );
        let stats = feagi_state_manager::StateManager::instance()
            .read()
            .get_cortical_area_stats(&f.area_id.as_base_64())
            .map(|s| s.neuron_count);
        assert_eq!(stats, Some(2), "StateManager per-area count");
    }

    #[test]
    fn localized_rebuild_regenerates_recursive_mapping() {
        use super::GenomeServiceImpl;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        use parking_lot::RwLock;
        use std::collections::HashMap;
        use std::sync::Arc;

        let area_id = CorticalID::try_from_bytes(b"crecursv").unwrap();
        let mut area = CorticalArea::new(
            area_id,
            0,
            "recursive".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                area_id.as_base_64(): [{
                    "morphology_id": "projector",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1,
                    "synaptic_delay_bursts": 1
                }]
            }),
        );

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "RecursiveRebuildTest",
        ));
        let connectome = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            dyn_npu.clone(),
        )));
        {
            let mut manager = connectome.write();
            manager.setup_core_morphologies_for_testing();
            manager.add_cortical_area(area.clone()).unwrap();
        }

        let genome = feagi_evolutionary::RuntimeGenome {
            metadata: feagi_evolutionary::GenomeMetadata {
                genome_id: "recursive-rebuild".to_string(),
                genome_title: "recursive-rebuild".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: None,
            },
            cortical_areas: HashMap::from([(area_id, area)]),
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
        let genome_store = Arc::new(RwLock::new(Some(genome)));

        let mut changes = HashMap::new();
        changes.insert(
            "cortical_dimensions".to_string(),
            serde_json::json!([2, 1, 1]),
        );
        let info = GenomeServiceImpl::do_localized_rebuild(
            &area_id.as_base_64(),
            changes,
            connectome.clone(),
            genome_store,
            None,
        )
        .expect("localized rebuild");

        assert_eq!(info.dimensions, (2, 1, 1));

        let npu = dyn_npu.lock().unwrap();
        let neurons = npu.get_neurons_in_cortical_area(info.cortical_idx);
        assert_eq!(
            neurons.len(),
            2,
            "expanded area must contain the new neurons"
        );
        assert!(
            npu.get_synapse_count() > 0,
            "recursive mapping must be regenerated after the area is expanded"
        );
    }
    /// Test seam read by `load_genome_inner`: fail the connectome step once, after prepare.
    pub(super) static FAIL_LOAD_AFTER_PREPARE: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    /// Test seam read by `load_genome_inner`: fail the load once, right after
    /// `develop_from_genome` succeeded (connectome wiped and rebuilt).
    pub(super) static FAIL_LOAD_AFTER_DEVELOP: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    // ---- Genome and connectome stay in step when the connectome step fails ----

    fn stored_genome_json(svc: &super::GenomeServiceImpl) -> String {
        let genome = svc.get_current_genome_arc();
        let genome = genome.read();
        feagi_evolutionary::save_genome_to_json(genome.as_ref().expect("genome stored"))
            .expect("genome json")
    }

    fn connectome_area_json(
        svc: &super::GenomeServiceImpl,
        id: &feagi_structures::genomic::cortical_area::CorticalID,
    ) -> Option<String> {
        svc.connectome
            .read()
            .get_cortical_area(id)
            .map(|area| serde_json::to_string(area).expect("area json"))
    }

    fn neutral_create_params(
        id: &str,
        dims: (usize, usize, usize),
    ) -> crate::types::CreateCorticalAreaParams {
        crate::types::CreateCorticalAreaParams {
            cortical_id: id.to_string(),
            name: "batch-area".to_string(),
            dimensions: dims,
            position: (50, 0, 0),
            area_type: "Custom".to_string(),
            visible: Some(true),
            sub_group: None,
            neurons_per_voxel: Some(1),
            postsynaptic_current: None,
            plasticity_constant: None,
            degeneration: None,
            psp_uniform_distribution: None,
            firing_threshold_increment: None,
            firing_threshold_limit: None,
            consecutive_fire_count: None,
            snooze_period: None,
            refractory_period: None,
            leak_coefficient: None,
            leak_variability: None,
            neuron_constant_leak: None,
            burst_engine_active: None,
            properties: None,
        }
    }

    /// Path 3: a resize whose connectome step fails leaves the genome, the connectome and the
    /// saved genome as they were. Seam: the area is in the genome but not in the connectome.
    #[tokio::test]
    async fn failed_resize_leaves_genome_connectome_and_save_unchanged() {
        let f = resize_fixture(b"cst_fs3a", (4, 2, 1), 2);
        let svc = super::GenomeServiceImpl::new(f.connectome.clone());
        let genome = f.genome_store.read().clone();
        *svc.get_current_genome_arc().write() = genome;
        f.connectome
            .write()
            .remove_cortical_area(&f.area_id)
            .expect("remove area from connectome");

        let genome_before = stored_genome_json(&svc);
        let saved_before = saved_genome_text(&svc).await;
        let area_count_before = f.connectome.read().get_cortical_area_count();

        let changes = HashMap::from([("dimensions".to_string(), serde_json::json!([6, 2, 1]))]);
        let result = super::GenomeServiceImpl::do_localized_rebuild(
            &f.area_id.as_base_64(),
            changes,
            f.connectome.clone(),
            svc.get_current_genome_arc(),
            None,
        );
        assert!(
            result.is_err(),
            "resize must fail without the connectome area"
        );

        assert_eq!(stored_genome_json(&svc), genome_before, "genome changed");
        assert_eq!(
            saved_genome_text(&svc).await,
            saved_before,
            "save output changed"
        );
        assert_eq!(
            f.connectome.read().get_cortical_area_count(),
            area_count_before
        );
        assert!(connectome_area_json(&svc, &f.area_id).is_none());
    }

    /// Path 3 success: genome and connectome both hold the new dimensions.
    #[tokio::test]
    async fn successful_resize_updates_genome_and_connectome() {
        let f = resize_fixture(b"cst_fs3b", (4, 2, 1), 2);
        let changes = HashMap::from([("dimensions".to_string(), serde_json::json!([6, 2, 1]))]);
        resize(&f, changes);
        let genome_dims = f
            .genome_store
            .read()
            .as_ref()
            .unwrap()
            .cortical_areas
            .get(&f.area_id)
            .unwrap()
            .dimensions;
        let manager_dims = f
            .connectome
            .read()
            .get_cortical_area(&f.area_id)
            .unwrap()
            .dimensions;
        assert_eq!(genome_dims, manager_dims);
        assert_eq!(
            (genome_dims.width, genome_dims.height, genome_dims.depth),
            (6, 2, 1)
        );
    }

    /// Path 4: a batch that fails part-way in the connectome leaves none of it in the
    /// connectome or the genome. Seam: the batch names the same area twice, so the connectome
    /// accepts the first and rejects the second.
    #[tokio::test]
    async fn failed_create_batch_leaves_genome_connectome_and_save_unchanged() {
        use crate::traits::GenomeService;
        use feagi_structures::genomic::cortical_area::CorticalID;

        let (svc, _npu, _area_id, _idx) = modulator_runtime_fixture();
        let repeated = CorticalID::try_from_bytes(b"cbatch01").unwrap();
        let other = CorticalID::try_from_bytes(b"cbatch02").unwrap();
        let genome_before = stored_genome_json(&svc);
        let saved_before = saved_genome_text(&svc).await;
        let area_count_before = svc.connectome.read().get_cortical_area_count();

        let result = svc
            .create_cortical_areas(vec![
                neutral_create_params(&other.as_base_64(), (1, 1, 1)),
                neutral_create_params(&repeated.as_base_64(), (1, 1, 1)),
                neutral_create_params(&repeated.as_base_64(), (1, 1, 1)),
            ])
            .await;
        assert!(result.is_err(), "the repeated batch member must fail");

        assert_eq!(stored_genome_json(&svc), genome_before, "genome changed");
        assert_eq!(
            saved_genome_text(&svc).await,
            saved_before,
            "save output changed"
        );
        assert_eq!(
            svc.connectome.read().get_cortical_area_count(),
            area_count_before
        );
        assert!(
            connectome_area_json(&svc, &other).is_none(),
            "partial insert"
        );
        assert!(
            connectome_area_json(&svc, &repeated).is_none(),
            "partial insert"
        );
    }

    /// Path 4: a batch naming an unknown parent region is rejected before anything is written.
    #[tokio::test]
    async fn create_batch_with_unknown_parent_region_writes_nothing() {
        use crate::traits::GenomeService;
        use feagi_structures::genomic::cortical_area::CorticalID;

        let (svc, _npu, _area_id, _idx) = modulator_runtime_fixture();
        let first = CorticalID::try_from_bytes(b"cbatch03").unwrap();
        let second = CorticalID::try_from_bytes(b"cbatch04").unwrap();
        let genome_before = stored_genome_json(&svc);
        let mut orphan = neutral_create_params(&second.as_base_64(), (1, 1, 1));
        orphan.properties = Some(HashMap::from([(
            "parent_region_id".to_string(),
            serde_json::json!("no-such-region"),
        )]));
        let result = svc
            .create_cortical_areas(vec![
                neutral_create_params(&first.as_base_64(), (1, 1, 1)),
                orphan,
            ])
            .await;
        assert!(result.is_err());
        assert_eq!(stored_genome_json(&svc), genome_before);
        assert!(connectome_area_json(&svc, &first).is_none());
        assert!(connectome_area_json(&svc, &second).is_none());
    }

    /// Path 4 success: both areas are in the connectome and the genome.
    #[tokio::test]
    async fn successful_create_batch_updates_genome_and_connectome() {
        use crate::traits::GenomeService;
        use feagi_structures::genomic::cortical_area::CorticalID;

        let (svc, _npu, _area_id, _idx) = modulator_runtime_fixture();
        let a = CorticalID::try_from_bytes(b"cbatch05").unwrap();
        let b = CorticalID::try_from_bytes(b"cbatch06").unwrap();
        svc.create_cortical_areas(vec![
            neutral_create_params(&a.as_base_64(), (1, 1, 1)),
            neutral_create_params(&b.as_base_64(), (1, 1, 1)),
        ])
        .await
        .expect("create batch");
        let genome = svc.get_current_genome_arc();
        let genome = genome.read();
        let genome = genome.as_ref().unwrap();
        for id in [a, b] {
            assert!(genome.cortical_areas.contains_key(&id), "genome");
            assert!(connectome_area_json(&svc, &id).is_some(), "connectome");
        }
    }

    /// Path 5: a metadata update whose connectome step fails leaves the genome, the connectome
    /// and the saved genome as they were. Seam: the area is in the genome but not the connectome.
    #[tokio::test]
    async fn failed_metadata_update_leaves_genome_connectome_and_save_unchanged() {
        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        svc.connectome
            .write()
            .remove_cortical_area(&area_id)
            .expect("remove area from connectome");
        let genome_before = stored_genome_json(&svc);
        let saved_before = saved_genome_text(&svc).await;

        let result = svc
            .update_metadata_only(
                &area_id.as_base_64(),
                HashMap::from([("name".to_string(), serde_json::json!("renamed"))]),
            )
            .await;
        assert!(
            result.is_err(),
            "update must fail without the connectome area"
        );
        assert_eq!(stored_genome_json(&svc), genome_before, "genome changed");
        assert_eq!(
            saved_genome_text(&svc).await,
            saved_before,
            "save output changed"
        );
        assert!(connectome_area_json(&svc, &area_id).is_none());
    }

    /// Path 5: one bad value in the change set rejects the whole set, in both records.
    #[tokio::test]
    async fn metadata_update_with_one_bad_value_changes_neither_record() {
        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        let genome_before = stored_genome_json(&svc);
        let area_before = connectome_area_json(&svc, &area_id);
        let result = svc
            .update_metadata_only(
                &area_id.as_base_64(),
                HashMap::from([
                    ("name".to_string(), serde_json::json!("renamed")),
                    (
                        super::SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                        serde_json::json!("not-a-bool"),
                    ),
                ]),
            )
            .await;
        assert!(result.is_err());
        assert_eq!(stored_genome_json(&svc), genome_before);
        assert_eq!(connectome_area_json(&svc, &area_id), area_before);
    }

    /// Path 5 success: the new name is in both records.
    #[tokio::test]
    async fn successful_metadata_update_changes_both_records() {
        let (svc, _npu, area_id, _idx) = modulator_runtime_fixture();
        svc.update_metadata_only(
            &area_id.as_base_64(),
            HashMap::from([("name".to_string(), serde_json::json!("renamed"))]),
        )
        .await
        .expect("update");
        assert_eq!(
            svc.connectome
                .read()
                .get_cortical_area(&area_id)
                .unwrap()
                .name,
            "renamed"
        );
        assert_eq!(
            svc.get_current_genome_arc()
                .read()
                .as_ref()
                .unwrap()
                .cortical_areas[&area_id]
                .name,
            "renamed"
        );
    }

    /// Path 6: a genome load whose connectome rebuild fails after the connectome was wiped
    /// clears the stored genome and leaves the load counter as it was. Seam: a test flag makes the load fail right after the
    /// connectome was prepared (the earliest point at which the connectome has been touched).
    #[tokio::test]
    async fn load_failing_after_prepare_clears_stored_genome() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                    .expect("npu construct");
                singleton.set_npu(Arc::new(TracingMutex::new(
                    DynamicNPU::F32(npu),
                    "genome-failed-load-test-npu",
                )));
            }
        }
        let service = GenomeServiceImpl::new(manager);

        let first = feagi_evolutionary::templates::create_genome_with_core_areas(
            "first-genome".to_string(),
            "first-genome".to_string(),
        );
        service
            .load_genome(LoadGenomeParams {
                json_str: feagi_evolutionary::save_genome_to_json(&first).expect("json"),
            })
            .await
            .expect("first load");
        let genome_before = stored_genome_json(&service);
        let counter_before = *service.get_genome_load_counter_arc().read();

        let oversized = feagi_evolutionary::templates::create_genome_with_core_areas(
            "second-genome".to_string(),
            "second-genome".to_string(),
        );
        FAIL_LOAD_AFTER_PREPARE.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = service
            .load_genome(LoadGenomeParams {
                json_str: feagi_evolutionary::save_genome_to_json(&oversized).expect("json"),
            })
            .await;
        assert!(
            result.is_err(),
            "the injected connectome failure must fail the load"
        );

        assert!(
            service.get_current_genome_arc().read().is_none(),
            "the connectome was wiped, so no genome may stay stored"
        );
        let err = service
            .save_genome(crate::types::SaveGenomeParams {
                genome_id: None,
                genome_title: None,
            })
            .await
            .expect_err("save after a failed load must fail");
        assert!(err.to_string().contains("No RuntimeGenome stored"), "{err}");
        assert_eq!(
            *service.get_genome_load_counter_arc().read(),
            counter_before
        );

        // Success: the same genome, loaded again, is stored and counted.
        service
            .load_genome(LoadGenomeParams {
                json_str: feagi_evolutionary::save_genome_to_json(&oversized).expect("json"),
            })
            .await
            .expect("second load");
        assert_ne!(stored_genome_json(&service), genome_before);
        assert_eq!(
            *service.get_genome_load_counter_arc().read(),
            counter_before + 1
        );
    }

    /// Path 6 (S4): a load that fails after `develop_from_genome` already rebuilt the wiped
    /// connectome clears the stored genome, keeps the load counter, and a save then reports the
    /// typed "no genome stored" state (`InvalidState`).
    #[tokio::test]
    async fn load_failing_after_develop_clears_stored_genome() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use crate::ServiceError;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                    .expect("npu construct");
                singleton.set_npu(Arc::new(TracingMutex::new(
                    DynamicNPU::F32(npu),
                    "genome-late-failed-load-test-npu",
                )));
            }
        }
        let service = GenomeServiceImpl::new(manager);
        let genome = feagi_evolutionary::templates::create_genome_with_core_areas(
            "late-fail-genome".to_string(),
            "late-fail-genome".to_string(),
        );
        let json = feagi_evolutionary::save_genome_to_json(&genome).expect("json");
        service
            .load_genome(LoadGenomeParams {
                json_str: json.clone(),
            })
            .await
            .expect("first load");
        let counter_before = *service.get_genome_load_counter_arc().read();

        FAIL_LOAD_AFTER_DEVELOP.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = service
            .load_genome(LoadGenomeParams { json_str: json })
            .await;
        assert!(
            result.is_err(),
            "the injected late failure must fail the load"
        );
        assert!(
            service.get_current_genome_arc().read().is_none(),
            "the connectome was wiped, so no genome may stay stored"
        );
        assert_eq!(
            *service.get_genome_load_counter_arc().read(),
            counter_before,
            "a failed load is not counted"
        );
        let err = service
            .save_genome(crate::types::SaveGenomeParams {
                genome_id: None,
                genome_title: None,
            })
            .await
            .expect_err("save after a failed load must fail");
        assert!(matches!(err, ServiceError::InvalidState(_)), "{err:?}");
    }

    /// Path 6: a load rejected before the connectome is touched keeps the previous genome, the
    /// counter and the save output.
    #[tokio::test]
    async fn load_failing_before_prepare_keeps_previous_genome() {
        use super::GenomeServiceImpl;
        use crate::traits::GenomeService;
        use crate::types::LoadGenomeParams;
        use feagi_brain_development::ConnectomeManager;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;

        let _state_guard = crate::impls::GENOME_STATE_TEST_LOCK.lock().await;
        let manager = ConnectomeManager::instance();
        {
            let mut singleton = manager.write();
            if singleton.get_npu().is_none() {
                let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10)
                    .expect("npu construct");
                singleton.set_npu(Arc::new(TracingMutex::new(
                    DynamicNPU::F32(npu),
                    "genome-rejected-load-test-npu",
                )));
            }
        }
        let service = GenomeServiceImpl::new(manager);
        let first = feagi_evolutionary::templates::create_genome_with_core_areas(
            "kept-genome".to_string(),
            "kept-genome".to_string(),
        );
        service
            .load_genome(LoadGenomeParams {
                json_str: feagi_evolutionary::save_genome_to_json(&first).expect("json"),
            })
            .await
            .expect("first load");
        let genome_before = stored_genome_json(&service);
        let saved_before = saved_genome_text(&service).await;
        let counter_before = *service.get_genome_load_counter_arc().read();

        let result = service
            .load_genome(LoadGenomeParams {
                json_str: "{\"invalid\": \"payload\"}".to_string(),
            })
            .await;
        assert!(result.is_err());
        assert_eq!(stored_genome_json(&service), genome_before);
        assert_eq!(
            *service.get_genome_load_counter_arc().read(),
            counter_before
        );
        assert_eq!(saved_genome_text(&service).await, saved_before);
    }
}
