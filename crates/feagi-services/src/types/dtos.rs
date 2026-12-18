// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Transport-agnostic Data Transfer Objects (DTOs).

These types define the stable contract between adapters and services.
They can be serialized to JSON, MessagePack, Protobuf, or any other format.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ============================================================================
// IO CODING DTOs
// ============================================================================

/// IO coding options for IPU/OPU cortical areas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IOCodingOptions {
    pub signage_options: Vec<String>,
    pub behavior_options: Vec<String>,
    pub coding_type_options: Vec<String>,
}

// ============================================================================
// MAPPING UPDATE DTOs
// ============================================================================

/// How a mapping update was applied to the live brain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingApplyMode {
    /// Nothing was rebuilt: the rules were unchanged, or only plasticity settings changed and
    /// were applied to the existing synapses (learned weights kept).
    InPlace,
    /// The mapping's synapses were pruned and regenerated from the new rules.
    Rebuilt,
}

impl MappingApplyMode {
    /// Wire name (`"in_place"` / `"rebuilt"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InPlace => "in_place",
            Self::Rebuilt => "rebuilt",
        }
    }
}

/// Result of a cortical mapping update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappingUpdateOutcome {
    /// Synapses the mapping holds after the call.
    pub synapse_count: usize,
    pub apply_mode: MappingApplyMode,
}

// ============================================================================
// NEURON DTOs
// ============================================================================

/// Information about a neuron
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeuronInfo {
    pub id: u64,
    pub cortical_id: String,
    pub cortical_idx: u32,
    pub coordinates: (u32, u32, u32),
    pub properties: HashMap<String, serde_json::Value>,
}

/// Parameters for creating a neuron
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateNeuronParams {
    pub cortical_id: String,
    pub coordinates: (u32, u32, u32),
    pub properties: Option<HashMap<String, serde_json::Value>>,
}

// ============================================================================
// CORTICAL AREA DTOs
// ============================================================================

/// Memory neurons removed from an area because its pattern shape changed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryNeuronsRemoved {
    /// Neurons removed (short-term plus long-term).
    pub count: usize,
    /// Of those, how many were long-term.
    pub long_term: usize,
    /// Why they no longer fit, as `reason key -> count`.
    pub reasons: std::collections::BTreeMap<String, usize>,
    /// One-line human-readable reason.
    pub reason: String,
}

/// Memory neurons a connectome load skipped in one memory area because they no longer fit
/// the area's pattern shape.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryNeuronsSkipped {
    /// Memory cortical area (base64 cortical ID).
    pub cortical_id: String,
    /// Rows skipped in this area.
    pub count: usize,
    /// Why they were skipped, as `reason key -> count`.
    pub reasons: std::collections::BTreeMap<String, usize>,
}

/// Change-encoded long-term memory rows a load kept with their stored pattern hash because
/// they have no usable change record: none was stored (saved before records existed), or its
/// upstream neurons no longer resolve. Their hashes depend on neuron ids that a lite rebuild
/// reassigns, so they may no longer match the pattern they were learned from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryNeuronsWithoutChangeRecord {
    /// Memory cortical area (base64 cortical ID).
    pub cortical_id: String,
    /// Rows kept unchanged in this area.
    pub count: usize,
}

/// Result of a connectome import.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectomeImportOutcome {
    /// Long-term memory rows left out of the load, per memory area. Empty when none.
    pub memory_neurons_skipped: Vec<MemoryNeuronsSkipped>,
    /// Change-encoded long-term rows kept with their stored hash for lack of a usable change
    /// record, per memory area. Empty when none.
    #[serde(default)]
    pub memory_neurons_without_change_record: Vec<MemoryNeuronsWithoutChangeRecord>,
}

impl ConnectomeImportOutcome {
    /// Total memory rows skipped across areas.
    pub fn total_memory_neurons_skipped(&self) -> usize {
        self.memory_neurons_skipped.iter().map(|a| a.count).sum()
    }

    /// One-line summary for the API response and notices; `None` when nothing was skipped.
    pub fn skipped_summary(&self) -> Option<String> {
        let total = self.total_memory_neurons_skipped();
        if total == 0 {
            return None;
        }
        let areas: Vec<String> = self
            .memory_neurons_skipped
            .iter()
            .map(|area| {
                let reasons: Vec<String> = area
                    .reasons
                    .iter()
                    .map(|(reason, n)| format!("{reason} x{n}"))
                    .collect();
                format!(
                    "{}: {} ({})",
                    area.cortical_id,
                    area.count,
                    reasons.join(", ")
                )
            })
            .collect();
        Some(format!(
            "{total} memory neuron(s) no longer fit their area's temporal depth, upstream set or \
             MP encoding and were left out: {}",
            areas.join("; ")
        ))
    }
}

/// Information about a cortical area
/// This structure matches the Python FEAGI API for full compatibility
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorticalAreaInfo {
    pub cortical_id: String,
    pub cortical_id_s: String, // Human-readable ASCII string (e.g., "___power" instead of "X19fcG93ZXI=")
    pub cortical_idx: u32,
    #[serde(rename = "cortical_name", alias = "name")]
    pub name: String,
    #[serde(rename = "cortical_dimensions", alias = "dimensions")]
    pub dimensions: (usize, usize, usize),
    #[serde(rename = "coordinates_3d", alias = "position")]
    pub position: (i32, i32, i32),
    pub area_type: String,      // "Sensory", "Motor", "Memory", "Custom"
    pub cortical_group: String, // "IPU", "OPU", "CORE", "CUSTOM", "MEMORY" - uppercase classification
    /// Explicit cortical type classification: "sensory", "motor", "memory", "custom", "core"
    /// This field provides a clear, standardized type indicator that BV can rely on
    /// instead of parsing cortical_group or other heuristics.
    pub cortical_type: String,
    pub neuron_count: usize,
    pub synapse_count: usize,
    /// Total number of incoming synapses targeting neurons in this area.
    pub incoming_synapse_count: usize,
    /// Total number of outgoing synapses originating from neurons in this area.
    pub outgoing_synapse_count: usize,
    pub visible: bool,
    #[serde(
        rename = "cortical_sub_group",
        alias = "sub_group",
        skip_serializing_if = "Option::is_none"
    )]
    pub sub_group: Option<String>,
    pub neurons_per_voxel: u32,
    #[serde(rename = "neuron_post_synaptic_potential")]
    pub postsynaptic_current: f64,
    #[serde(rename = "neuron_post_synaptic_potential_max")]
    pub postsynaptic_current_max: f64,
    #[serde(rename = "neuron_plasticity_constant")]
    pub plasticity_constant: f64,
    #[serde(rename = "neuron_degeneracy_coefficient")]
    pub degeneration: f64,
    #[serde(rename = "neuron_psp_uniform_distribution")]
    pub psp_uniform_distribution: bool,
    #[serde(rename = "neuron_mp_driven_psp")]
    pub mp_driven_psp: bool,
    #[serde(rename = "neuron_fire_threshold")]
    pub firing_threshold: f64,
    #[serde(rename = "neuron_fire_threshold_increment")]
    pub firing_threshold_increment: [f64; 3],
    #[serde(rename = "neuron_firing_threshold_limit")]
    pub firing_threshold_limit: f64,
    #[serde(rename = "neuron_consecutive_fire_count")]
    pub consecutive_fire_count: u32,
    #[serde(rename = "neuron_snooze_period")]
    pub snooze_period: u32,
    #[serde(rename = "neuron_refractory_period")]
    pub refractory_period: u32,
    #[serde(rename = "neuron_leak_coefficient")]
    pub leak_coefficient: f64,
    #[serde(rename = "neuron_leak_variability")]
    pub leak_variability: f64,
    #[serde(rename = "neuron_constant_leak")]
    pub constant_leak: f64,
    #[serde(rename = "neuron_mp_charge_accumulation")]
    pub mp_charge_accumulation: bool,
    #[serde(rename = "neuron_excitability")]
    pub neuron_excitability: f64,
    #[serde(rename = "neuron_burst_engine_active")]
    pub burst_engine_active: bool,
    #[serde(rename = "neuron_init_lifespan")]
    pub init_lifespan: u32,
    #[serde(rename = "neuron_lifespan_growth_rate")]
    pub lifespan_growth_rate: f64,
    #[serde(rename = "neuron_longterm_mem_threshold")]
    pub longterm_mem_threshold: u32,
    /// Memory pattern detection lookback depth for memory cortical areas.
    /// Omitted for non-memory areas.
    #[serde(rename = "temporal_depth", skip_serializing_if = "Option::is_none")]
    pub temporal_depth: Option<u32>,
    /// Whether membrane potential learning is enabled for this memory area.
    /// Omitted for non-memory areas.
    #[serde(
        rename = "mp_learning_enabled",
        skip_serializing_if = "Option::is_none"
    )]
    pub mp_learning_enabled: Option<bool>,
    /// Change-based MP encoding ("none", "mp_differential", "mp_ratio").
    /// Omitted for non-memory areas.
    #[serde(rename = "mp_change_mode", skip_serializing_if = "Option::is_none")]
    pub mp_change_mode: Option<String>,
    /// Differential rounding step in MP units. Omitted for non-memory areas.
    #[serde(
        rename = "mp_delta_quantization",
        skip_serializing_if = "Option::is_none"
    )]
    pub mp_delta_quantization: Option<f32>,
    /// Ratio rounding step in percent per compounding bucket. Omitted for non-memory areas.
    #[serde(
        rename = "mp_ratio_quantization",
        skip_serializing_if = "Option::is_none"
    )]
    pub mp_ratio_quantization: Option<f32>,
    /// Most memory neurons (short-term plus long-term) this memory area may hold; `0` means
    /// no per-area cap. Omitted for non-memory areas.
    #[serde(rename = "memory_neuron_cap", skip_serializing_if = "Option::is_none")]
    pub memory_neuron_cap: Option<u32>,
    /// What the area does when its cap or the shared pool is full: "lru" or "none".
    /// Omitted for non-memory areas.
    #[serde(rename = "ltm_eviction", skip_serializing_if = "Option::is_none")]
    pub ltm_eviction: Option<String>,
    /// Which fires of a memory neuron replay its frames onto its twin: "any_fire" or
    /// "recall_only". Omitted for non-memory areas.
    #[serde(rename = "replay_trigger", skip_serializing_if = "Option::is_none")]
    pub replay_trigger: Option<String>,
    /// Optional cap on one `memory.capture` recording piece, in bursts; absent when unset.
    /// Omitted for non-memory areas.
    #[serde(rename = "capture_max_bursts", skip_serializing_if = "Option::is_none")]
    pub capture_max_bursts: Option<u32>,
    /// Set on an update response when the change altered the memory area's pattern shape
    /// (temporal depth, episodic upstream set or MP encoding mode) and neurons that no longer
    /// fit were removed. Absent on reads and on updates that removed nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_neurons_removed: Option<MemoryNeuronsRemoved>,
    pub properties: HashMap<String, serde_json::Value>,

    // IPU/OPU-specific decoded cortical ID fields (optional, only populated for IPU/OPU)
    /// 4-character cortical subtype (e.g., "isvi", "imot", "ibat") - only for IPU/OPU
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_subtype: Option<String>,

    /// Encoding type: "Absolute" or "Incremental" - only for IPU/OPU
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding_type: Option<String>,

    /// Encoding format: "Linear" or "Fractional" - only for IPU/OPU
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding_format: Option<String>,

    /// Cortical unit index (`CorticalUnitIndex`): little-endian u16 in bytes 6-7
    /// of the 8-byte cortical ID — which instance of this I/O cortical unit type
    /// (aligns with motor/sensory grouping on the wire and with Brain Visualizer `unit_id`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_id: Option<u16>,

    /// Cortical sub-unit index (`CorticalSubUnitIndex`): flag bits 4-7 — which cortical
    /// area inside a multi-area unit (e.g. vision segments). Matches Brain Visualizer `subunit_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subunit_id: Option<u8>,

    /// Same as [`Self::unit_id`] (CorticalUnitIndex, bytes 6-7). Kept for clients that
    /// already read `group_id` from older API responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<u16>,

    /// IO coding signage (e.g., "Percentage Signed", "Percentage Unsigned")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coding_signage: Option<String>,

    /// IO coding behavior ("Absolute" or "Incremental")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coding_behavior: Option<String>,

    /// IO coding type ("Linear" or "Fractional")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coding_type: Option<String>,

    /// Allowed IO coding options for this cortical unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coding_options: Option<IOCodingOptions>,

    /// Parent brain region ID (UUID string) - which brain region this cortical area belongs to
    /// This is required by Brain Visualizer to correctly place cortical areas in the 3D scene
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_region_id: Option<String>,

    /// Number of devices/channels for IPU/OPU areas (e.g., number of cameras for vision)
    /// This is the total device count that was specified when creating the area
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev_count: Option<usize>,

    /// Per-device/per-channel dimensions for IPU/OPU areas
    /// For a multi-channel area, this represents the dimensions of a single channel
    /// The total width is: cortical_dimensions_per_device.width * dev_count
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_dimensions_per_device: Option<(usize, usize, usize)>,

    /// Visualization voxel granularity for large-area rendering (x, y, z)
    /// This defines the voxel chunk size used for aggregation when rendering
    /// very large cortical areas (>1M neurons). BV uses this to render spatial patterns
    /// at a coarser resolution to maintain performance.
    /// Example: For 512×512×22 area, granularity might be (16, 16, 16) → 32×32×2 = 2,048 chunks
    /// Default is (1, 1, 1) - always serialized so BV knows the value
    pub visualization_voxel_granularity: Option<(u32, u32, u32)>,

    /// Sensor cadence hold (input areas only). When `true`, the burst engine re-injects
    /// this area's previous frame for exactly one burst when no new frame arrived; a
    /// longer gap goes silent on the burst after. Without the hold an IPU that gets no
    /// payload in a burst has no fire candidates that burst (sensory injection is
    /// per-burst; membrane potential does not carry over for the gap). The value here is
    /// the effective one: the stored `sensory_hold_last_frame` property, or the sensory
    /// unit template default (true for scalar sensors such as IMU, encoder, proximity,
    /// battery, analog; false for vision, audio, boolean/digital inputs). `None` for
    /// non-input areas. Writable through `PUT /v1/cortical_area/cortical_area` as a
    /// metadata change (no structural rebuild).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensory_hold_last_frame: Option<bool>,
}

/// Effective `sensory_hold_last_frame` for a [`CorticalAreaInfo`]: `Some` for input areas
/// (explicit property or sensory unit template default), `None` otherwise.
pub fn sensory_hold_last_frame_for_info(
    cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
    properties: &HashMap<String, serde_json::Value>,
) -> Option<bool> {
    if cortical_id.as_bytes()[0] != b'i' {
        return None;
    }
    Some(feagi_structures::genomic::resolve_sensory_hold_last_frame(
        cortical_id,
        properties,
    ))
}

/// Parameters for creating a cortical area
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCorticalAreaParams {
    pub cortical_id: String,
    pub name: String,
    pub dimensions: (usize, usize, usize),
    pub position: (i32, i32, i32),
    pub area_type: String,
    pub visible: Option<bool>,
    pub sub_group: Option<String>,
    pub neurons_per_voxel: Option<u32>,
    pub postsynaptic_current: Option<f64>,
    pub plasticity_constant: Option<f64>,
    pub degeneration: Option<f64>,
    pub psp_uniform_distribution: Option<bool>,
    pub firing_threshold_increment: Option<f64>,
    pub firing_threshold_limit: Option<f64>,
    pub consecutive_fire_count: Option<u32>,
    pub snooze_period: Option<u32>,
    pub refractory_period: Option<u32>,
    pub leak_coefficient: Option<f64>,
    pub leak_variability: Option<f64>,
    pub neuron_constant_leak: Option<f64>,
    pub burst_engine_active: Option<bool>,
    pub properties: Option<HashMap<String, serde_json::Value>>,
}

/// One IO area to move to another group (unit) number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoGroupMove {
    /// Cortical id (base64) of the IO area to move.
    pub cortical_id: String,
    /// Group (unit) number the area takes.
    pub group_id: u16,
}

/// The id change of one moved IO area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoGroupRename {
    pub old_id: String,
    pub new_id: String,
}

/// Parameters for updating a cortical area
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCorticalAreaParams {
    pub name: Option<String>,
    pub position: Option<(i32, i32, i32)>,
    pub dimensions: Option<(usize, usize, usize)>,
    pub area_type: Option<String>,
    pub visible: Option<bool>,
    pub postsynaptic_current: Option<f64>,
    pub plasticity_constant: Option<f64>,
    pub degeneration: Option<f64>,
    pub psp_uniform_distribution: Option<bool>,
    pub firing_threshold_increment: Option<f64>,
    pub firing_threshold_limit: Option<f64>,
    pub consecutive_fire_count: Option<u32>,
    pub snooze_period: Option<u32>,
    pub refractory_period: Option<u32>,
    pub leak_coefficient: Option<f64>,
    pub leak_variability: Option<f64>,
    pub burst_engine_active: Option<bool>,
}

// ============================================================================
// BRAIN REGION DTOs
// ============================================================================

/// Information about a brain region
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainRegionInfo {
    pub region_id: String,
    pub name: String,
    pub region_type: String, // "Sensory", "Motor", "Association", "Custom"
    pub parent_id: Option<String>,
    pub cortical_areas: Vec<String>,
    pub child_regions: Vec<String>,
    pub properties: HashMap<String, serde_json::Value>,
}

/// Result of moving areas or regions between brain regions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MembershipReport {
    /// Plain-words notices (ports dropped, ports auto-designated).
    pub notices: Vec<String>,
    /// Board-rule violations that remain; all of them existed before the change.
    pub violations: Vec<serde_json::Value>,
}

/// What unlocking an IO plate did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPlateUnlockResult {
    /// Base64 ids of the areas that were on the plate (now Unassigned).
    pub unlocked_area_ids: Vec<String>,
    /// Mappings (src -> dst pairs) deleted when the areas were unwired.
    pub removed_mapping_count: usize,
}

/// One IO plate: the IPU/OPU areas owned by one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPlateInfo {
    pub plate_id: String,
    pub owner_agent_uuid: String,
    pub label: String,
    pub anchor: [i32; 3],
    pub reservation_scope: Option<String>,
    /// Base64 ids of the areas on the plate, sorted.
    pub area_ids: Vec<String>,
    /// The plate's index map: `"<input|output>/<unit>/<local index>"` to the unit index FEAGI
    /// assigned on this plate (see `feagi_structures::genomic::io_plates::io_index_key`).
    #[serde(default)]
    pub index_map: std::collections::BTreeMap<String, u16>,
}

/// First-class genome classifier. Its areas live in the circuit region
/// named by `parent_region_id`. That circuit may sit under root.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassifierInfo {
    pub classifier_id: String,
    pub name: String,
    pub parent_region_id: String,
    pub coordinates_3d: [i32; 3],
    pub sample_area_ids: Vec<String>,
    pub class_bindings: Vec<feagi_structures::genomic::classifiers::ClassifierClassBinding>,
    pub sample_memory_id: String,
    pub class_memory_id: String,
    pub error_area_id: String,
    #[serde(default)]
    pub reward_training: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_feedback_area_id: Option<String>,
    #[serde(default)]
    pub correct_area_id: String,
    #[serde(default)]
    pub reward_modulator_ids: Vec<String>,
    #[serde(default)]
    pub answer_latency_bursts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learn_area_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_area_id: Option<String>,
    pub properties: HashMap<String, serde_json::Value>,
}

impl From<feagi_structures::genomic::classifiers::Classifier> for ClassifierInfo {
    fn from(classifier: feagi_structures::genomic::classifiers::Classifier) -> Self {
        Self {
            classifier_id: classifier.classifier_id,
            name: classifier.name,
            parent_region_id: classifier.parent_region_id,
            coordinates_3d: classifier.coordinates_3d,
            sample_area_ids: classifier.sample_area_ids,
            class_bindings: classifier.class_bindings,
            sample_memory_id: classifier.sample_memory_id,
            class_memory_id: classifier.class_memory_id,
            error_area_id: classifier.error_area_id,
            reward_training: classifier.reward_training,
            answer_feedback_area_id: classifier.answer_feedback_area_id,
            correct_area_id: classifier.correct_area_id,
            reward_modulator_ids: classifier.reward_modulator_ids,
            answer_latency_bursts: classifier.answer_latency_bursts,
            learn_area_id: classifier.learn_area_id,
            confidence_area_id: classifier.confidence_area_id,
            properties: classifier.properties,
        }
    }
}

/// Parameters for creating a brain region
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBrainRegionParams {
    pub region_id: String,
    pub name: String,
    pub region_type: String,
    pub parent_id: Option<String>,
    pub properties: Option<HashMap<String, serde_json::Value>>,
}

// ============================================================================
// MORPHOLOGY DTOs
// ============================================================================

/// Information about a morphology
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphologyInfo {
    pub morphology_type: String,
    pub class: String,
    pub parameters: serde_json::Value,
}

// ============================================================================
// GENOME DTOs
// ============================================================================

/// Information about a genome
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenomeInfo {
    pub genome_id: String,
    pub genome_title: String,
    pub version: String,
    pub cortical_area_count: usize,
    pub brain_region_count: usize,
    /// Simulation timestep in seconds from physiology. Meaningful only when
    /// `genome_loaded` is true; with no stored genome it is a placeholder default.
    pub simulation_timestep: f64,
    pub genome_num: Option<i32>,       // Genome version/generation number
    pub genome_timestamp: Option<i64>, // Unix timestamp when genome was loaded/created
    /// True when a `RuntimeGenome` is stored, so the genome can be saved.
    ///
    /// Not the same as `/v1/system/health_check`'s `genome_availability`, which is
    /// `cortical_area_count > 0`: a connectome can hold areas with no stored genome
    /// (and a stored genome can have zero areas).
    #[serde(default)]
    pub genome_loaded: bool,
}

/// Parameters for loading a genome
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadGenomeParams {
    pub json_str: String,
}

/// Parameters for saving a genome
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveGenomeParams {
    pub genome_id: Option<String>,
    pub genome_title: Option<String>,
}

// ============================================================================
// CONNECTIVITY DTOs
// ============================================================================

/// Information about a synapse
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SynapseInfo {
    pub source_neuron: u64,
    pub target_neuron: u64,
    pub weight: u8,
    pub psp: u8,
    pub synapse_type: String, // "Excitatory" or "Inhibitory"
}

/// Parameters for creating a synapse
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateSynapseParams {
    pub source_neuron: u64,
    pub target_neuron: u64,
    pub weight: u8,
    pub psp: u8,
    pub synapse_type: String,
}

// ============================================================================
// ANALYTICS DTOs
// ============================================================================

/// Statistics for a cortical area
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorticalAreaStats {
    pub cortical_id: String,
    pub neuron_count: usize,
    pub synapse_count: usize,
    pub density: f32,
    pub populated: bool,
}

/// Connectivity statistics between two areas
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityStats {
    pub source_area: String,
    pub target_area: String,
    pub synapse_count: usize,
    pub avg_weight: f32,
    pub excitatory_count: usize,
    pub inhibitory_count: usize,
}

/// System health information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemHealth {
    pub burst_engine_active: bool,
    pub brain_readiness: bool,
    /// Validity of the most-recently-loaded genome according to the
    /// `CURRENT_SCHEMA_VERSION` validator. `None` means no genome has
    /// been loaded yet; `Some(false)` means a genome was loaded but
    /// carried blocking validator errors (running in degraded mode).
    /// Sourced from the core state's `genome_validity` atomic, which
    /// genome-loading paths set from `ChainResult.is_blocking_clean()`.
    pub genome_validity: Option<bool>,
    pub neuron_count: usize,
    pub neuron_capacity: usize,
    pub synapse_capacity: usize,
    pub cortical_area_count: usize,
    pub burst_count: u64,
}

// ============================================================================
// RUNTIME DTOs
// ============================================================================

/// One neuron that fired in a burst, with its voxel when it is a dense (storage) neuron.
/// Dynamic memory neurons have no voxel and report `None`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FiredNeuron {
    pub neuron_id: u32,
    pub voxel: Option<(u32, u32, u32)>,
    /// Fire kind (`FIRE_KIND_*` in the burst engine): 0 = STDP-eligible (dense, or associative
    /// memory fire), 1 = episodic memory (pattern-injection fire), 2 = chain recall (a step of a
    /// `sequential_memory` chain replay). Stored per fired neuron in the Fire Ledger, exact for
    /// every tracked area.
    pub fire_kind: u8,
}

/// Every neuron of one area that fired in one burst (empty when the area was silent).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FireHistoryFrame {
    pub burst: u64,
    pub neurons: Vec<FiredNeuron>,
}

/// Burst-aligned firing history of one cortical area, oldest frame first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FireHistoryArea {
    pub cortical_idx: u32,
    /// Ledger window currently kept for the area (may exceed the requested depth when
    /// plasticity or memory needs more, or be less when the subscription could not grow it).
    pub window: usize,
    pub frames: Vec<FireHistoryFrame>,
}

/// Result of a fire-history read across several areas.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FireHistory {
    /// Burst counter at the time of the read; the newest frame is at most this burst.
    pub current_burst: u64,
    pub areas: Vec<FireHistoryArea>,
}

/// Runtime status information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    /// Whether the burst engine is running
    pub is_running: bool,

    /// Whether the burst engine is paused
    pub is_paused: bool,

    /// Current burst frequency (Hz)
    pub frequency_hz: f64,

    /// Total burst count since start
    pub burst_count: u64,

    /// Current burst rate (bursts per second, measured)
    pub current_rate_hz: f64,

    /// Total neurons fired in last burst
    pub last_burst_neuron_count: usize,

    /// Average processing time per burst (milliseconds)
    pub avg_burst_time_ms: f64,
}

// ============================================================================
// SYSTEM SERVICE DTOs
// ============================================================================

/// Component health status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentHealth {
    pub name: String,
    pub status: String, // "healthy", "degraded", "unhealthy"
    pub message: Option<String>,
}

/// Overall system health
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthStatus {
    pub overall_status: String, // "healthy", "degraded", "unhealthy"
    pub components: Vec<ComponentHealth>,
    pub timestamp: String, // ISO 8601 timestamp
}

/// Comprehensive system status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatus {
    pub is_initialized: bool,
    pub burst_engine_running: bool,
    pub burst_count: u64,
    pub neuron_count: usize,
    pub synapse_count: usize,
    pub cortical_area_count: usize,
    pub brain_region_count: usize,
    pub uptime_seconds: u64,
    pub current_burst_rate_hz: f64,
    pub avg_burst_time_ms: f64,
}

/// Version information for FEAGI runtime
/// Contains versions of all crates compiled into the current binary
/// This is populated by the application (e.g., feagi-rust) at startup
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VersionInfo {
    /// Map of crate name to version (e.g., "feagi_brain_development" -> "2.0.0")
    /// Only includes crates actually linked into this binary
    pub crates: std::collections::HashMap<String, String>,

    /// Build timestamp (if available)
    pub build_timestamp: String,

    /// Rust compiler version used
    pub rust_version: String,
}

/// Runtime statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStats {
    pub total_bursts: u64,
    pub total_neurons_fired: u64,
    pub total_processing_time_ms: u64,
    pub avg_burst_time_ms: f64,
    pub avg_neurons_per_burst: f64,
    pub current_rate_hz: f64,
    pub peak_rate_hz: f64,
    pub uptime_seconds: u64,
}

/// Memory usage information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryUsage {
    pub npu_neurons_bytes: usize,
    pub npu_synapses_bytes: usize,
    pub npu_total_bytes: usize,
    pub connectome_metadata_bytes: usize,
    pub total_allocated_bytes: usize,
    pub system_total_bytes: usize,
    pub system_available_bytes: usize,
}

/// Capacity information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapacityInfo {
    pub current_neurons: usize,
    pub max_neurons: usize,
    pub neuron_utilization_percent: f64,
    pub current_synapses: usize,
    pub max_synapses: usize,
    pub synapse_utilization_percent: f64,
    pub current_cortical_areas: usize,
    pub max_cortical_areas: usize,
}

/// Outcome of resetting one cortical mapping's learned synapse weights.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MappingWeightsResetInfo {
    /// Number of synapses written back to the initial weight.
    pub synapses_reset: usize,
    /// Initial weight synaptogenesis assigns for the mapping (rule `postSynapticCurrent_multiplier`).
    pub weight: f32,
}

/// Outcome of resetting every incoming mapping of one cortical area.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaIncomingWeightsResetInfo {
    pub mappings_reset: usize,
    pub synapses_reset: usize,
}
