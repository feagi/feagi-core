// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
ConnectomeManager - Core brain connectivity manager.

This is the central orchestrator for the FEAGI connectome, managing:
- Cortical areas and their metadata
- Brain regions and hierarchy
- Neuron/synapse queries (delegates to NPU for actual data)
- Genome loading and persistence

## Architecture

The ConnectomeManager is a **metadata manager** that:
1. Stores cortical area/region definitions
2. Provides a high-level API for brain structure queries
3. Delegates neuron/synapse CRUD to the NPU (Structure of Arrays)

## Design Principles

- **Singleton**: One global instance per FEAGI process
- **Thread-safe**: Uses RwLock for concurrent reads
- **Performance**: Optimized for hot-path queries (area lookups)
- **NPU Delegation**: Neuron/synapse data lives in NPU, not here

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use once_cell::sync::Lazy;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tracing::{debug, error, info, trace, warn};
use xxhash_rust::xxh64::Xxh64;

/// Merged region `inputs` / `outputs` (base64 cortical IDs) after `recompute_brain_region_io_registry`.
pub type BrainRegionIoRegistry = HashMap<String, (Vec<String>, Vec<String>)>;

/// Result of [`ConnectomeManager::change_membership`].
#[derive(Debug, Clone)]
pub struct MembershipOutcome {
    /// Plain-words notices (ports dropped, ports auto-designated).
    pub notices: Vec<String>,
    /// Violations that remain after the change; all of them existed before it.
    pub violations: Vec<crate::region_io_designation::CrossingViolation>,
    /// Observed inputs/outputs per region after the change.
    pub io_registry: BrainRegionIoRegistry,
}

use crate::models::{BrainRegion, BrainRegionHierarchy, CorticalArea, CorticalAreaDimensions};
use crate::types::{BduError, BduResult};
use feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
use feagi_npu_neural::types::NeuronId;
use feagi_structures::genomic::brain_regions::{
    decode_io_area, region_port_encoding, set_region_port_encoding, IoAreaDecode, IoPortSide,
    PortEncoding, PortEncodingSource, PORT_ENCODING_KEY,
};
use feagi_structures::genomic::cortical_area::{
    default_psp_uniform_distribution, CorticalAreaType, CorticalID, CustomCorticalType,
    PSP_UNIFORM_DISTRIBUTION_KEY,
};
use feagi_structures::genomic::descriptors::GenomeCoordinate3D;

// State manager access for fatigue calculation
// Note: feagi-state-manager is always available when std is enabled (it's a default feature)
use feagi_state_manager::StateManager;

/// Name of the generated non-root region that receives Custom/Memory areas found in root
/// or in no region.
pub const RECOVERED_AREAS_REGION_NAME: &str = "Recovered Areas";

const DATA_HASH_SEED: u64 = 0;
// JSON number precision (Godot) is limited to 53 bits; mask to keep hashes stable across transports.
const HASH_SAFE_MASK: u64 = (1u64 << 53) - 1;

// NPU integration (optional dependency)
// use feagi_npu_burst_engine::RustNPU; // Now using DynamicNPU

/// Global singleton instance of ConnectomeManager
static INSTANCE: Lazy<Arc<RwLock<ConnectomeManager>>> =
    Lazy::new(|| Arc::new(RwLock::new(ConnectomeManager::new())));

/// Configuration for ConnectomeManager
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectomeConfig {
    /// Maximum number of neurons (for NPU sizing)
    pub max_neurons: usize,

    /// Maximum number of synapses (for NPU sizing)
    pub max_synapses: usize,

    /// Backend type ("cpu", "cuda", "wgpu")
    pub backend: String,
}

impl Default for ConnectomeConfig {
    fn default() -> Self {
        Self {
            max_neurons: 10_000_000,
            max_synapses: 100_000_000,
            backend: "cpu".to_string(),
        }
    }
}

/// One-call diagnostic for memory twin creation/health on a mapping pair.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryTwinDiagnostic {
    pub src_cortical_area: String,
    pub dst_cortical_area: String,
    pub src_cortical_type: String,
    pub dst_cortical_type: String,
    pub mapping_exists: bool,
    pub episodic_rule_count: usize,
    pub twin_expected: bool,
    pub twin_present: bool,
    pub twin_cortical_area: Option<String>,
    pub reason: Option<String>,
    pub src_parent_region_id: Option<String>,
    pub dst_parent_region_id: Option<String>,
    pub twin_parent_region_id: Option<String>,
    pub twin_parent_matches_src_parent: Option<bool>,
}

/// Guard returned by [`ConnectomeManager::begin_bulk_synapse_build`]; clears the deferral
/// flag when dropped.
#[must_use = "dropping the guard immediately ends the bulk synapse build"]
pub struct BulkSynapseBuildGuard {
    flag: Option<Arc<AtomicBool>>,
}

impl Drop for BulkSynapseBuildGuard {
    fn drop(&mut self) {
        if let Some(flag) = &self.flag {
            flag.store(false, Ordering::SeqCst);
        }
    }
}

/// Central manager for the FEAGI connectome
///
/// ## Responsibilities
///
/// 1. **Cortical Area Management**: Add, remove, query cortical areas
/// 2. **Brain Region Management**: Hierarchical organization
/// 3. **Neuron/Synapse Queries**: High-level API (delegates to NPU)
/// 4. **Genome I/O**: Load/save brain structure
///
/// ## Data Storage
///
/// - **Cortical areas**: Stored in HashMap for O(1) lookup
/// - **Brain regions**: Stored in BrainRegionHierarchy
/// - **Neuron data**: Lives in NPU (not stored here)
/// - **Synapse data**: Lives in NPU (not stored here)
///
/// ## Thread Safety
///
/// Uses `RwLock` for concurrent reads with exclusive writes.
/// Multiple threads can read simultaneously, but writes block.
///
pub struct ConnectomeManager {
    /// Map of cortical_id -> CorticalArea metadata
    cortical_areas: HashMap<CorticalID, CorticalArea>,

    /// Map of cortical_id -> cortical_idx (fast reverse lookup)
    cortical_id_to_idx: HashMap<CorticalID, u32>,

    /// Map of cortical_idx -> cortical_id (fast reverse lookup)
    cortical_idx_to_id: HashMap<u32, CorticalID>,

    /// Next available cortical index
    next_cortical_idx: u32,

    /// Brain region hierarchy
    brain_regions: BrainRegionHierarchy,

    /// First-class classifier assemblies (parallel to brain_regions).
    classifiers: HashMap<String, feagi_structures::genomic::classifiers::Classifier>,

    /// IO plates by plate_id (one per agent that owns IO areas). Membership is the
    /// `io_plate_id` property on the IPU/OPU areas in `cortical_areas`.
    io_plates: feagi_structures::genomic::io_plates::IoPlateMap,
    /// Current IO plate reservation scope (one per process). `None` fails open: every
    /// reservation is dropped as Unassigned on load. Survives genome loads.
    io_plate_scope: Option<String>,
    /// Mappings `(src, dst)` removed because an IO area became Unassigned, not yet copied into
    /// the RuntimeGenome by the service layer (see [`Self::take_unwired_io_mappings`]).
    unwired_io_mappings: Vec<(CorticalID, CorticalID)>,

    /// True while a genome import writes mappings: the board rule is not enforced then (loading
    /// never fails on violations; the lint reports them).
    board_rule_suspended: bool,

    /// Morphology registry from loaded genome
    morphology_registry: feagi_evolutionary::MorphologyRegistry,

    /// Configuration
    config: ConnectomeConfig,

    /// Optional reference to the Rust NPU for neuron/synapse queries
    ///
    /// This is set by the Python process manager after NPU initialization.
    /// All neuron/synapse data queries delegate to the NPU.
    /// Wrapped in TracingMutex to automatically log all lock acquisitions
    npu: Option<Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>>,

    /// Plasticity executor reference (optional, only when plasticity feature is enabled)
    #[cfg(feature = "plasticity")]
    plasticity_executor:
        Option<Arc<std::sync::Mutex<feagi_npu_plasticity::AsyncPlasticityExecutor>>>,

    /// Cached neuron count (lock-free read) - updated by burst engine
    /// This prevents health checks from blocking on NPU lock
    cached_neuron_count: Arc<AtomicUsize>,

    /// Cached synapse count (lock-free read) - updated by burst engine
    /// This prevents health checks from blocking on NPU lock
    cached_synapse_count: Arc<AtomicUsize>,

    /// True while a full brain load applies many mappings in a row (see
    /// [`ConnectomeManager::begin_bulk_synapse_build`]). While set, the per-rule
    /// synapse-index rebuilds in the mapping-application path are skipped and the caller
    /// rebuilds once at the end. Shared so the guard can clear it without a manager lock.
    bulk_synapse_build: Arc<AtomicBool>,

    /// Test switch: when true `begin_bulk_synapse_build` leaves deferral off (old behaviour).
    #[cfg(test)]
    bulk_synapse_build_disabled_for_test: bool,

    /// Test counter of synapse-index rebuilds performed by the mapping-application path.
    #[cfg(test)]
    mapping_index_rebuilds: Arc<AtomicUsize>,

    /// Per-area neuron count cache (lock-free reads) - updated when neurons are created/deleted
    /// This prevents health checks from blocking on NPU lock
    cached_neuron_counts_per_area: Arc<RwLock<HashMap<CorticalID, AtomicUsize>>>,

    /// Per-area synapse count cache (lock-free reads) - updated when synapses are created/deleted
    /// This prevents health checks from blocking on NPU lock
    cached_synapse_counts_per_area: Arc<RwLock<HashMap<CorticalID, AtomicUsize>>>,

    /// Is the connectome initialized (has cortical areas)?
    initialized: bool,

    /// Last fatigue index calculation time (for rate limiting)
    last_fatigue_calculation: Arc<Mutex<std::time::Instant>>,
}

/// Type alias for neuron batch data: (x, y, z, threshold, threshold_limit, leak, resting, neuron_type, refractory_period, excitability, consecutive_fire_limit, snooze_period, mp_charge_accumulation)
type NeuronData = (
    u32,
    u32,
    u32,
    f32,
    f32,
    f32,
    f32,
    i32,
    u16,
    f32,
    u16,
    u16,
    bool,
);

/// True when a `cortical_mapping_dst` value carries at least one rule.
fn mapping_has_rules(rules: &serde_json::Value) -> bool {
    match rules {
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(map) => !map.is_empty(),
        _ => false,
    }
}

fn rule_modulator_ids(rule_obj: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    rule_obj
        .get("modulators")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl ConnectomeManager {
    fn get_mapping_rules_for_destination<'a>(
        mapping_dst: &'a serde_json::Map<String, serde_json::Value>,
        dst_area_id: &CorticalID,
    ) -> Option<&'a Vec<serde_json::Value>> {
        if let Some(rules) = mapping_dst
            .get(&dst_area_id.as_base_64())
            .and_then(|value| value.as_array())
        {
            return Some(rules);
        }

        // Compatibility path: some legacy genomes may still store destination IDs
        // as 6/8-char ASCII keys instead of base64. Resolve by semantic ID equality.
        for (raw_dst_key, rules_value) in mapping_dst {
            let parsed_dst = CorticalID::try_from_base_64(raw_dst_key)
                .or_else(|_| CorticalID::try_from_legacy_ascii(raw_dst_key));
            if parsed_dst.as_ref().ok() != Some(dst_area_id) {
                continue;
            }
            if let Some(rules) = rules_value.as_array() {
                return Some(rules);
            }
        }

        None
    }

    /// Create a new ConnectomeManager (private - use `instance()`)
    fn new() -> Self {
        Self {
            cortical_areas: HashMap::new(),
            cortical_id_to_idx: HashMap::new(),
            cortical_idx_to_id: HashMap::new(),
            // CRITICAL: Reserve indices for invariant core areas (0..=6).
            next_cortical_idx: 7, // Reserve 0=_death, 1=_power, 2=_fatigue, 3=_pain, 4=_pleasure, 5=_fear, 6=_hope
            brain_regions: BrainRegionHierarchy::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            io_plate_scope: None,
            unwired_io_mappings: Vec::new(),
            board_rule_suspended: false,
            morphology_registry: feagi_evolutionary::MorphologyRegistry::new(),
            config: ConnectomeConfig::default(),
            npu: None,
            #[cfg(feature = "plasticity")]
            plasticity_executor: None,
            cached_neuron_count: Arc::new(AtomicUsize::new(0)),
            cached_synapse_count: Arc::new(AtomicUsize::new(0)),
            bulk_synapse_build: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            bulk_synapse_build_disabled_for_test: false,
            #[cfg(test)]
            mapping_index_rebuilds: Arc::new(AtomicUsize::new(0)),
            cached_neuron_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            cached_synapse_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            initialized: false,
            last_fatigue_calculation: Arc::new(Mutex::new(
                std::time::Instant::now() - std::time::Duration::from_secs(10),
            )), // Initialize to allow first calculation
        }
    }

    /// Get the global singleton instance
    ///
    /// # Returns
    ///
    /// Arc to the ConnectomeManager wrapped in RwLock
    ///
    /// # Example
    ///
    /// ```ignore
    /// use feagi_brain_development::ConnectomeManager;
    ///
    /// let manager = ConnectomeManager::instance();
    /// let read_lock = manager.read();
    /// let area_count = read_lock.get_cortical_area_count();
    /// ```
    ///
    pub fn instance() -> Arc<RwLock<ConnectomeManager>> {
        // Note: Singleton is always f32 for backward compatibility
        // New code should use ConnectomeManager::<T>::new_for_testing_with_npu() for custom types
        Arc::clone(&*INSTANCE)
    }

    /// Calculate optimal visualization voxel granularity for a cortical area
    ///
    /// This function determines the granularity for aggregated rendering based on:
    /// - Total voxel count (larger areas get larger chunks)
    /// - Aspect ratio (handles thin dimensions like 1024×900×3)
    /// - Target chunk count (~2k-10k chunks for manageable message size)
    ///
    /// # Arguments
    ///
    /// * `dimensions` - The cortical area dimensions (width, height, depth)
    ///
    /// # Returns
    ///
    /// Tuple of (chunk_x, chunk_y, chunk_z) that divides evenly into dimensions
    ///
    ///
    /// Create a new isolated instance for testing
    ///
    /// This bypasses the singleton pattern and creates a fresh instance.
    /// Use this in tests to avoid conflicts between parallel test runs.
    ///
    /// # Example
    ///
    /// ```rust
    /// let manager = ConnectomeManager::new_for_testing();
    /// // Use manager in isolated test
    /// ```
    pub fn new_for_testing() -> Self {
        Self {
            cortical_areas: HashMap::new(),
            cortical_id_to_idx: HashMap::new(),
            cortical_idx_to_id: HashMap::new(),
            next_cortical_idx: 0,
            brain_regions: BrainRegionHierarchy::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            io_plate_scope: None,
            unwired_io_mappings: Vec::new(),
            board_rule_suspended: false,
            morphology_registry: feagi_evolutionary::MorphologyRegistry::new(),
            config: ConnectomeConfig::default(),
            npu: None,
            #[cfg(feature = "plasticity")]
            plasticity_executor: None,
            cached_neuron_count: Arc::new(AtomicUsize::new(0)),
            cached_synapse_count: Arc::new(AtomicUsize::new(0)),
            bulk_synapse_build: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            bulk_synapse_build_disabled_for_test: false,
            #[cfg(test)]
            mapping_index_rebuilds: Arc::new(AtomicUsize::new(0)),
            cached_neuron_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            cached_synapse_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            initialized: false,
            last_fatigue_calculation: Arc::new(Mutex::new(
                std::time::Instant::now() - std::time::Duration::from_secs(10),
            )),
        }
    }

    /// Create a new isolated instance for testing with NPU
    ///
    /// This bypasses the singleton pattern and creates a fresh instance with NPU connected.
    /// Use this in tests to avoid conflicts between parallel test runs.
    ///
    /// # Arguments
    ///
    /// * `npu` - Arc<TracingMutex<DynamicNPU>> to connect to this manager
    ///
    /// # Example
    ///
    /// ```rust
    /// let npu = Arc::new(TracingMutex::new(RustNPU::new(1_000_000, 10_000_000, 10), "NPU"));
    /// let manager = ConnectomeManager::new_for_testing_with_npu(npu);
    /// ```
    pub fn new_for_testing_with_npu(
        npu: Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
    ) -> Self {
        Self {
            cortical_areas: HashMap::new(),
            cortical_id_to_idx: HashMap::new(),
            cortical_idx_to_id: HashMap::new(),
            next_cortical_idx: 7,
            brain_regions: BrainRegionHierarchy::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            io_plate_scope: None,
            unwired_io_mappings: Vec::new(),
            board_rule_suspended: false,
            morphology_registry: feagi_evolutionary::MorphologyRegistry::new(),
            config: ConnectomeConfig::default(),
            npu: Some(npu),
            #[cfg(feature = "plasticity")]
            plasticity_executor: None,
            cached_neuron_count: Arc::new(AtomicUsize::new(0)),
            cached_synapse_count: Arc::new(AtomicUsize::new(0)),
            bulk_synapse_build: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            bulk_synapse_build_disabled_for_test: false,
            #[cfg(test)]
            mapping_index_rebuilds: Arc::new(AtomicUsize::new(0)),
            cached_neuron_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            cached_synapse_counts_per_area: Arc::new(RwLock::new(HashMap::new())),
            initialized: false,
            last_fatigue_calculation: Arc::new(Mutex::new(
                std::time::Instant::now() - std::time::Duration::from_secs(10),
            )),
        }
    }

    /// Set up core morphologies in the registry (for testing only)
    ///
    /// This is a test helper to set up core morphologies (projector, block_to_block, etc.)
    /// in the morphology registry so that synaptogenesis tests can run.
    ///
    /// # Note
    ///
    /// This should only be called in tests. Morphologies are typically loaded from genome files.
    /// This method is public to allow integration tests to access it.
    pub fn setup_core_morphologies_for_testing(&mut self) {
        feagi_evolutionary::add_core_morphologies(&mut self.morphology_registry);
    }

    /// Reset the singleton (for testing only)
    ///
    /// # Safety
    ///
    /// This should only be called in tests to reset state between test runs.
    /// Calling this in production code will cause all references to the old
    /// instance to become stale.
    ///
    #[cfg(test)]
    pub fn reset_for_testing() {
        let mut instance = INSTANCE.write();
        *instance = Self::new();
    }

    // ======================================================================
    // Data Hashing (event-driven updates for health_check)
    // ======================================================================

    /// Update stored hashes for data types that have changed.
    fn update_state_hashes(
        &self,
        brain_regions: Option<u64>,
        cortical_areas: Option<u64>,
        brain_geometry: Option<u64>,
        morphologies: Option<u64>,
        cortical_mappings: Option<u64>,
    ) {
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        if let Some(value) = brain_regions {
            state_manager.set_brain_regions_hash(value);
        }
        if let Some(value) = cortical_areas {
            state_manager.set_cortical_areas_hash(value);
        }
        if let Some(value) = brain_geometry {
            state_manager.set_brain_geometry_hash(value);
        }
        if let Some(value) = morphologies {
            state_manager.set_morphologies_hash(value);
        }
        if let Some(value) = cortical_mappings {
            state_manager.set_cortical_mappings_hash(value);
        }
    }

    /// Refresh the brain regions hash (hierarchy, membership, and properties).
    fn refresh_brain_regions_hash(&self) {
        let hash = self.compute_brain_regions_hash();
        self.update_state_hashes(Some(hash), None, None, None, None);
    }

    #[allow(dead_code)]
    /// Refresh the cortical areas hash (metadata and properties).
    fn refresh_cortical_areas_hash(&self) {
        let hash = self.compute_cortical_areas_hash();
        self.update_state_hashes(None, Some(hash), None, None, None);
    }

    #[allow(dead_code)]
    /// Refresh the brain geometry hash (positions, dimensions, 2D coordinates).
    fn refresh_brain_geometry_hash(&self) {
        let hash = self.compute_brain_geometry_hash();
        self.update_state_hashes(None, None, Some(hash), None, None);
    }

    /// Refresh the morphologies hash.
    fn refresh_morphologies_hash(&self) {
        let hash = self.compute_morphologies_hash();
        self.update_state_hashes(None, None, None, Some(hash), None);
    }

    /// Refresh the cortical mappings hash.
    pub fn refresh_cortical_mappings_hash(&self) {
        let hash = self.compute_cortical_mappings_hash();
        self.update_state_hashes(None, None, None, None, Some(hash));
    }

    /// Refresh the first-class classifiers hash.
    pub fn refresh_classifiers_hash(&self) {
        let hash = self.compute_classifiers_hash();
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        state_manager.set_classifiers_hash(hash);
    }

    /// Recompute every connectome hash published on health_check.
    ///
    /// Connectome import replaces areas/regions/mappings in place, which does not
    /// go through add/remove helpers. Brain Visualizer polls these hashes.
    pub fn refresh_all_connectome_hashes(&self) {
        self.update_state_hashes(
            Some(self.compute_brain_regions_hash()),
            Some(self.compute_cortical_areas_hash()),
            Some(self.compute_brain_geometry_hash()),
            Some(self.compute_morphologies_hash()),
            Some(self.compute_cortical_mappings_hash()),
        );
        self.refresh_classifiers_hash();
    }

    /// Refresh cortical area-related hashes based on the affected data.
    pub fn refresh_cortical_area_hashes(&self, properties_changed: bool, geometry_changed: bool) {
        let cortical_hash = if properties_changed {
            Some(self.compute_cortical_areas_hash())
        } else {
            None
        };
        let geometry_hash = if geometry_changed {
            Some(self.compute_brain_geometry_hash())
        } else {
            None
        };
        self.update_state_hashes(None, cortical_hash, geometry_hash, None, None);
    }

    /// Compute hash for brain regions (hierarchy, membership, and properties).
    fn compute_brain_regions_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut region_ids: Vec<String> = self
            .brain_regions
            .get_all_region_ids()
            .into_iter()
            .cloned()
            .collect();
        region_ids.sort();

        for region_id in region_ids {
            let Some(region) = self.brain_regions.get_region(&region_id) else {
                continue;
            };
            Self::hash_str(&mut hasher, &region_id);
            Self::hash_str(&mut hasher, &region.name);
            Self::hash_str(&mut hasher, &region.region_type.to_string());
            let parent_id = self.brain_regions.get_parent(&region_id);
            match parent_id {
                Some(parent) => Self::hash_str(&mut hasher, parent),
                None => Self::hash_str(&mut hasher, "null"),
            }

            let mut cortical_ids: Vec<String> = region
                .cortical_areas
                .iter()
                .map(|id| id.as_base_64())
                .collect();
            cortical_ids.sort();
            for cortical_id in cortical_ids {
                Self::hash_str(&mut hasher, &cortical_id);
            }

            Self::hash_properties_filtered(&mut hasher, &region.properties, &[]);
        }

        hasher.finish() & HASH_SAFE_MASK
    }

    /// Compute hash for cortical areas and properties (excluding mappings).
    ///
    /// This is the content hash published to `StateManager` as `cortical_areas_hash`.
    pub fn compute_cortical_areas_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut areas: Vec<&CorticalArea> = self.cortical_areas.values().collect();
        areas.sort_by_key(|area| area.cortical_id.as_base_64());

        for area in areas {
            let cortical_id = area.cortical_id.as_base_64();
            Self::hash_str(&mut hasher, &cortical_id);
            hasher.write_u32(area.cortical_idx);
            Self::hash_str(&mut hasher, &area.name);
            Self::hash_str(&mut hasher, &area.cortical_type.to_string());

            let excluded = ["cortical_mapping_dst", "upstream_cortical_areas"];
            Self::hash_properties_filtered(&mut hasher, &area.properties, &excluded);
        }

        hasher.finish() & HASH_SAFE_MASK
    }

    /// Compute hash for brain geometry (area positions, dimensions, and 2D coordinates).
    ///
    /// This is the content hash published to `StateManager` as `brain_geometry_hash`.
    pub fn compute_brain_geometry_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut areas: Vec<&CorticalArea> = self.cortical_areas.values().collect();
        areas.sort_by_key(|area| area.cortical_id.as_base_64());

        for area in areas {
            let cortical_id = area.cortical_id.as_base_64();
            Self::hash_str(&mut hasher, &cortical_id);

            Self::hash_i32(&mut hasher, area.position.x);
            Self::hash_i32(&mut hasher, area.position.y);
            Self::hash_i32(&mut hasher, area.position.z);

            Self::hash_u32(&mut hasher, area.dimensions.width);
            Self::hash_u32(&mut hasher, area.dimensions.height);
            Self::hash_u32(&mut hasher, area.dimensions.depth);

            let coord_2d = area
                .properties
                .get("coordinate_2d")
                .or_else(|| area.properties.get("coordinates_2d"));
            match coord_2d {
                Some(value) => Self::hash_json_value(&mut hasher, value),
                None => Self::hash_str(&mut hasher, "null"),
            }
        }

        hasher.finish() & HASH_SAFE_MASK
    }

    /// Compute hash for morphologies.
    fn compute_morphologies_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut morphology_ids = self.morphology_registry.morphology_ids();
        morphology_ids.sort();

        for morphology_id in morphology_ids {
            if let Some(morphology) = self.morphology_registry.get(&morphology_id) {
                Self::hash_str(&mut hasher, &morphology_id);
                Self::hash_str(&mut hasher, &format!("{:?}", morphology.morphology_type));
                Self::hash_str(&mut hasher, &morphology.class);
                if let Ok(value) = serde_json::to_value(&morphology.parameters) {
                    Self::hash_json_value(&mut hasher, &value);
                }
            }
        }

        hasher.finish() & HASH_SAFE_MASK
    }

    /// Compute hash for cortical mappings (cortical_mapping_dst).
    pub fn compute_cortical_mappings_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut areas: Vec<&CorticalArea> = self.cortical_areas.values().collect();
        areas.sort_by_key(|area| area.cortical_id.as_base_64());

        for area in areas {
            let cortical_id = area.cortical_id.as_base_64();
            Self::hash_str(&mut hasher, &cortical_id);
            if let Some(serde_json::Value::Object(map)) =
                area.properties.get("cortical_mapping_dst")
            {
                let mut dest_ids: Vec<&String> = map.keys().collect();
                dest_ids.sort();
                for dest_id in dest_ids {
                    Self::hash_str(&mut hasher, dest_id);
                    if let Some(value) = map.get(dest_id) {
                        Self::hash_json_value(&mut hasher, value);
                    }
                }
            } else {
                Self::hash_str(&mut hasher, "null");
            }
        }

        hasher.finish() & HASH_SAFE_MASK
    }

    /// Compute hash for first-class genome classifiers.
    fn compute_classifiers_hash(&self) -> u64 {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        let mut classifier_ids: Vec<String> = self.classifiers.keys().cloned().collect();
        classifier_ids.sort();
        for classifier_id in classifier_ids {
            let Some(classifier) = self.classifiers.get(&classifier_id) else {
                continue;
            };
            Self::hash_str(&mut hasher, &classifier.classifier_id);
            Self::hash_str(&mut hasher, &classifier.name);
            Self::hash_str(&mut hasher, &classifier.parent_region_id);
            Self::hash_i32(&mut hasher, classifier.coordinates_3d[0]);
            Self::hash_i32(&mut hasher, classifier.coordinates_3d[1]);
            Self::hash_i32(&mut hasher, classifier.coordinates_3d[2]);
            let mut sample_ids = classifier.sample_area_ids.clone();
            sample_ids.sort();
            for sample_id in sample_ids {
                Self::hash_str(&mut hasher, &sample_id);
            }
            let mut class_bindings = classifier.class_bindings.clone();
            class_bindings.sort_by(|left, right| left.class_area_id.cmp(&right.class_area_id));
            for binding in class_bindings {
                Self::hash_str(&mut hasher, &binding.class_area_id);
                Self::hash_str(&mut hasher, &binding.class_output_area_id);
            }
            Self::hash_str(&mut hasher, &classifier.sample_memory_id);
            Self::hash_str(&mut hasher, &classifier.error_area_id);
            Self::hash_str(&mut hasher, &classifier.class_memory_id);
            Self::hash_str(
                &mut hasher,
                if classifier.reward_training {
                    "reward"
                } else {
                    "no-reward"
                },
            );
            match &classifier.answer_feedback_area_id {
                Some(area_id) => Self::hash_str(&mut hasher, area_id),
                None => Self::hash_str(&mut hasher, "null"),
            }
            Self::hash_str(&mut hasher, &classifier.correct_area_id);
            for modulator_id in &classifier.reward_modulator_ids {
                Self::hash_str(&mut hasher, modulator_id);
            }
            Self::hash_u32(&mut hasher, classifier.answer_latency_bursts);
            match &classifier.learn_area_id {
                Some(area_id) => Self::hash_str(&mut hasher, area_id),
                None => Self::hash_str(&mut hasher, "null"),
            }
            match &classifier.confidence_area_id {
                Some(area_id) => Self::hash_str(&mut hasher, area_id),
                None => Self::hash_str(&mut hasher, "null"),
            }
            Self::hash_properties_filtered(&mut hasher, &classifier.properties, &[]);
        }
        hasher.finish() & HASH_SAFE_MASK
    }

    /// Hash a string with a separator to avoid concatenation collisions.
    fn hash_str(hasher: &mut Xxh64, value: &str) {
        hasher.write(value.as_bytes());
        hasher.write_u8(0);
    }

    /// Hash a signed 32-bit integer deterministically.
    fn hash_i32(hasher: &mut Xxh64, value: i32) {
        hasher.write(&value.to_le_bytes());
    }

    /// Hash an unsigned 32-bit integer deterministically.
    fn hash_u32(hasher: &mut Xxh64, value: u32) {
        hasher.write(&value.to_le_bytes());
    }

    /// Hash JSON values deterministically with sorted object keys.
    fn hash_json_value(hasher: &mut Xxh64, value: &serde_json::Value) {
        match value {
            serde_json::Value::Null => {
                hasher.write_u8(0);
            }
            serde_json::Value::Bool(val) => {
                hasher.write_u8(1);
                hasher.write_u8(*val as u8);
            }
            serde_json::Value::Number(num) => {
                hasher.write_u8(2);
                Self::hash_str(hasher, &num.to_string());
            }
            serde_json::Value::String(val) => {
                hasher.write_u8(3);
                Self::hash_str(hasher, val);
            }
            serde_json::Value::Array(items) => {
                hasher.write_u8(4);
                for item in items {
                    Self::hash_json_value(hasher, item);
                }
            }
            serde_json::Value::Object(map) => {
                hasher.write_u8(5);
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for key in keys {
                    Self::hash_str(hasher, key);
                    if let Some(val) = map.get(key) {
                        Self::hash_json_value(hasher, val);
                    }
                }
            }
        }
    }

    /// Hash JSON properties deterministically, excluding specific keys.
    fn hash_properties_filtered(
        hasher: &mut Xxh64,
        properties: &HashMap<String, serde_json::Value>,
        excluded_keys: &[&str],
    ) {
        let mut keys: Vec<&String> = properties.keys().collect();
        keys.sort();
        for key in keys {
            if excluded_keys.contains(&key.as_str()) {
                continue;
            }
            Self::hash_str(hasher, key);
            if let Some(value) = properties.get(key) {
                Self::hash_json_value(hasher, value);
            }
        }
    }

    // ======================================================================
    // Cortical Area Management
    // ======================================================================

    /// Seed the next free cortical index from the indices now in use.
    ///
    /// Indices 0..=6 stay reserved for the core areas. A full connectome import re-adds the
    /// areas with the artifact's own indices, so the counter must follow those indices
    /// instead of keeping a value left by the brain it replaced.
    pub fn seed_next_cortical_idx_from_areas(&mut self) {
        const FIRST_REGULAR_IDX: u32 = 7;
        self.next_cortical_idx = self
            .cortical_idx_to_id
            .keys()
            .map(|idx| idx + 1)
            .max()
            .unwrap_or(FIRST_REGULAR_IDX)
            .max(FIRST_REGULAR_IDX);
    }

    /// Add a new cortical area
    ///
    /// # Arguments
    ///
    /// * `area` - The cortical area to add
    ///
    /// # Returns
    ///
    /// The assigned cortical index
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - An area with the same cortical_id already exists
    /// - The area's cortical_idx conflicts with an existing area
    ///
    pub fn add_cortical_area(&mut self, mut area: CorticalArea) -> BduResult<u32> {
        // Check if area already exists
        if self.cortical_areas.contains_key(&area.cortical_id) {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} already exists",
                area.cortical_id
            )));
        }

        // Every area enters through here (genome load, runtime create): store excitability as the
        // fraction the NPU and the update API use. Older genomes held a percent (100 = always).
        if let Some(raw) = area
            .properties
            .get("neuron_excitability")
            .and_then(serde_json::Value::as_f64)
        {
            let fraction = feagi_evolutionary::units::excitability_fraction(raw);
            if (fraction - raw).abs() > 1e-12 {
                warn!(
                    target: "feagi-bdu",
                    "Area {}: neuron_excitability {} is a legacy percent; stored as the fraction {}",
                    area.cortical_id,
                    raw,
                    fraction
                );
                area.properties.insert(
                    "neuron_excitability".to_string(),
                    serde_json::json!(fraction),
                );
            }
        }

        // CRITICAL: Reserve cortical_idx 0..=6 for invariant core areas.
        // Use feagi-data-processing types as single source of truth
        use feagi_structures::genomic::cortical_area::CoreCorticalType;

        let death_id = CoreCorticalType::Death.to_cortical_id();
        let power_id = CoreCorticalType::Power.to_cortical_id();
        let fatigue_id = CoreCorticalType::Fatigue.to_cortical_id();
        let pain_id = CoreCorticalType::Pain.to_cortical_id();
        let pleasure_id = CoreCorticalType::Pleasure.to_cortical_id();
        let fear_id = CoreCorticalType::Fear.to_cortical_id();
        let hope_id = CoreCorticalType::Hope.to_cortical_id();

        let is_death_area = area.cortical_id == death_id;
        let is_power_area = area.cortical_id == power_id;
        let is_fatigue_area = area.cortical_id == fatigue_id;
        let is_pain_area = area.cortical_id == pain_id;
        let is_pleasure_area = area.cortical_id == pleasure_id;
        let is_fear_area = area.cortical_id == fear_id;
        let is_hope_area = area.cortical_id == hope_id;

        if is_death_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=0 to _death area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 0;
        } else if is_power_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=1 to _power area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 1;
        } else if is_fatigue_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=2 to _fatigue area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 2;
        } else if is_pain_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=3 to _pain area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 3;
        } else if is_pleasure_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=4 to _pleasure area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 4;
        } else if is_fear_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=5 to _fear area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 5;
        } else if is_hope_area {
            trace!(
                target: "feagi-bdu",
                "[CORE-AREA] Assigning RESERVED cortical_idx=6 to _hope area (id={})",
                area.cortical_id
            );
            area.cortical_idx = 6;
        } else {
            // Regular areas: assign cortical_idx if not set (will be >=7 due to reservation)
            if area.cortical_idx == 0 {
                area.cortical_idx = self.next_cortical_idx;
                self.next_cortical_idx += 1;
                trace!(
                    target: "feagi-bdu",
                    "[REGULAR-AREA] Assigned cortical_idx={} to area '{}' (should be >=7)",
                    area.cortical_idx,
                    area.cortical_id.as_base_64()
                );
            } else {
                // Check for reserved index collision
                if area.cortical_idx <= 6 {
                    warn!(
                        "Regular area '{}' attempted to use RESERVED cortical_idx={}! Reassigning to next available.",
                        area.cortical_id, area.cortical_idx);
                    area.cortical_idx = self.next_cortical_idx;
                    self.next_cortical_idx += 1;
                    info!(
                        "   Reassigned '{}' to cortical_idx={}",
                        area.cortical_id, area.cortical_idx
                    );
                } else if self.cortical_idx_to_id.contains_key(&area.cortical_idx) {
                    return Err(BduError::InvalidArea(format!(
                        "Cortical index {} is already in use",
                        area.cortical_idx
                    )));
                }

                // Update next_cortical_idx if needed
                if area.cortical_idx >= self.next_cortical_idx {
                    self.next_cortical_idx = area.cortical_idx + 1;
                }
            }
        }

        let cortical_id = area.cortical_id;
        let cortical_idx = area.cortical_idx;

        // Update lookup maps
        self.cortical_id_to_idx.insert(cortical_id, cortical_idx);
        self.cortical_idx_to_id.insert(cortical_idx, cortical_id);

        // Initialize upstream_cortical_areas property (empty array for O(1) lookup)
        area.properties
            .insert("upstream_cortical_areas".to_string(), serde_json::json!([]));

        // Default visualization voxel granularity is 1x1x1 (assumed, not stored)
        // User overrides are stored in properties["visualization_voxel_granularity"] only if != 1x1x1

        // If the caller provided a parent brain region ID, persist the association in the
        // BrainRegionHierarchy membership set (this drives /v1/region/regions_members).
        //
        // IMPORTANT: This is separate from storing "parent_region_id" in the cortical area's
        // properties. BV may show that property even if the hierarchy isn't updated.
        let parent_region_id = area
            .properties
            .get("parent_region_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        // Store area
        self.cortical_areas.insert(cortical_id, area);

        // Update region membership (source of truth for region->areas listing).
        // Root stays reserved for core, IPU, OPU, and modulator drivers. Custom and
        // memory areas that arrive with a root parent are rejected.
        if let Some(region_id) = parent_region_id {
            let joining_root = self.get_root_region_id().as_deref() == Some(region_id.as_str());
            let blocked_from_root = joining_root
                && self
                    .cortical_areas
                    .get(&cortical_id)
                    .is_some_and(|stored| !Self::area_may_join_root(stored));
            if blocked_from_root {
                self.cortical_areas.remove(&cortical_id);
                self.cortical_id_to_idx.remove(&cortical_id);
                self.cortical_idx_to_id.remove(&cortical_idx);
                return Err(BduError::InvalidArea(format!(
                    "Cortical area {} cannot join root; root is reserved for core, IPU, OPU, and modulator areas",
                    cortical_id.as_base_64()
                )));
            }
            let region = self
                .brain_regions
                .get_region_mut(&region_id)
                .ok_or_else(|| {
                    BduError::InvalidArea(format!(
                        "Unknown parent_region_id '{}' for cortical area {}",
                        region_id,
                        cortical_id.as_base_64()
                    ))
                })?;
            region.add_area(cortical_id);
        }

        // CRITICAL: Initialize per-area count caches to 0 (lock-free for readers)
        // This allows healthcheck endpoints to read counts without NPU lock
        {
            let mut neuron_cache = self.cached_neuron_counts_per_area.write();
            neuron_cache.insert(cortical_id, AtomicUsize::new(0));
            let mut synapse_cache = self.cached_synapse_counts_per_area.write();
            synapse_cache.insert(cortical_id, AtomicUsize::new(0));
        }
        // @cursor:critical-path - BV pulls per-area stats from StateManager without NPU lock.
        {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            state_manager.init_cortical_area_stats(&cortical_id.as_base_64());
        }

        // CRITICAL: Register cortical area in NPU during corticogenesis
        // This must happen BEFORE neurogenesis so neurons can look up their cortical IDs
        // Use base64 format for proper CorticalID conversion
        if let Some(ref npu) = self.npu {
            trace!(target: "feagi-bdu", "[LOCK-TRACE] add_cortical_area: attempting NPU lock for registration");
            let mut npu_lock = npu.lock().map_err(|e| {
                BduError::Internal(format!(
                    "Failed to lock NPU for cortical area registration: {}",
                    e
                ))
            })?;
            self.register_area_in_npu(&mut npu_lock, cortical_idx, &cortical_id);
            trace!(
                target: "feagi-bdu",
                "Registered cortical area idx={} -> '{}' in NPU",
                cortical_idx,
                cortical_id.as_base_64()
            );
        }

        // Synchronize cortical area flags with NPU (psp_uniform_distribution, mp_driven_psp, etc.)
        self.sync_cortical_area_flags_to_npu()?;

        self.initialized = true;

        // Memory neurons fire through per-area associative LIF params: seed them from the area.
        if self
            .cortical_areas
            .get(&cortical_id)
            .is_some_and(Self::area_is_memory)
        {
            self.sync_memory_associative_lif_params(&cortical_id);
        }

        self.refresh_cortical_area_hashes(true, true);
        self.refresh_brain_regions_hash();

        Ok(cortical_idx)
    }

    /// Remove a cortical area by ID
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - ID of the cortical area to remove
    ///
    /// # Returns
    ///
    /// `Ok(())` if removed, error if area doesn't exist
    ///
    /// # Note
    ///
    /// The area's neurons (and the synapses touching them) are deleted from the NPU first, and
    /// the StateManager neuron counts that health and genome stats read drop with them. Without
    /// this the deleted area's neurons stay in the NPU and the counts only ever grow.
    ///
    pub fn remove_cortical_area(&mut self, cortical_id: &CorticalID) -> BduResult<()> {
        if !self.cortical_areas.contains_key(cortical_id) {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} does not exist",
                cortical_id
            )));
        }
        // Before any bookkeeping is dropped, so a failure leaves the area untouched and the
        // per-area StateManager counts can still be resolved from `cortical_idx_to_id`.
        self.delete_area_neurons(cortical_id)?;
        let area = self.cortical_areas.remove(cortical_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Cortical area {} does not exist", cortical_id))
        })?;

        #[cfg(feature = "plasticity")]
        if let Some(executor) = self.plasticity_executor.as_ref() {
            let exec = match executor.lock() {
                Ok(exec) => exec,
                Err(_) => {
                    self.cortical_areas.insert(*cortical_id, area);
                    return Err(BduError::Internal(format!(
                        "Failed to lock PlasticityExecutor while removing cortical area {}",
                        cortical_id
                    )));
                }
            };
            exec.unregister_memory_area(area.cortical_idx);
        }

        // A removed area must not stay listed as a member of any live brain region.
        self.brain_regions.remove_cortical_area_id(cortical_id);
        self.refresh_brain_regions_hash();

        // Remove from lookup maps
        self.cortical_id_to_idx.remove(cortical_id);
        self.cortical_idx_to_id.remove(&area.cortical_idx);

        // Drop the area from the homeostat registry and the modulator engine's homeostatic set,
        // so stale neuron indices cannot later point at another area's neurons.
        if let Some(npu) = &self.npu {
            if let Ok(mut npu_lock) = npu.lock() {
                npu_lock.remove_rate_modulated_leak(area.cortical_idx);
                // Learning-freeze switches naming the area go with it, so a recreated area
                // (which may reuse the idx) starts unfrozen.
                npu_lock.clear_learning_frozen_for_area(area.cortical_idx);
            }
        }

        self.refresh_cortical_area_hashes(true, true);
        Ok(())
    }

    /// Delete every NPU neuron of `cortical_id` and lower the StateManager neuron counts by the
    /// number removed. No NPU, an unknown area or an area without neurons removes nothing.
    fn delete_area_neurons(&self, cortical_id: &CorticalID) -> BduResult<usize> {
        let (Some(npu), Some(cortical_idx)) = (
            self.npu.as_ref(),
            self.cortical_id_to_idx.get(cortical_id).copied(),
        ) else {
            return Ok(0);
        };
        let neuron_ids: Vec<u64> = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?
            .get_neurons_in_cortical_area(cortical_idx)
            .into_iter()
            .map(u64::from)
            .collect();
        if neuron_ids.is_empty() {
            return Ok(0);
        }
        self.delete_neurons_batch(neuron_ids)
    }

    /// Update a cortical area ID without changing its cortical_idx.
    ///
    /// This remaps internal lookup tables, brain-region membership, and mapping keys.
    pub fn rename_cortical_area_id(
        &mut self,
        old_id: &CorticalID,
        new_id: CorticalID,
        new_cortical_type: CorticalAreaType,
    ) -> BduResult<()> {
        self.rename_cortical_area_id_with_options(old_id, new_id, new_cortical_type, true)
    }

    /// Update a cortical area ID without changing its cortical_idx, with optional NPU registry update.
    pub fn rename_cortical_area_id_with_options(
        &mut self,
        old_id: &CorticalID,
        new_id: CorticalID,
        new_cortical_type: CorticalAreaType,
        update_npu_registry: bool,
    ) -> BduResult<()> {
        if !self.cortical_areas.contains_key(old_id) {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} does not exist",
                old_id
            )));
        }
        if self.cortical_areas.contains_key(&new_id) {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} already exists",
                new_id
            )));
        }

        let mut area = self.cortical_areas.remove(old_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Cortical area {} does not exist", old_id))
        })?;
        let cortical_idx = area.cortical_idx;
        area.cortical_id = new_id;
        area.cortical_type = new_cortical_type;

        self.cortical_areas.insert(new_id, area);
        self.cortical_id_to_idx.remove(old_id);
        self.cortical_id_to_idx.insert(new_id, cortical_idx);
        self.cortical_idx_to_id.insert(cortical_idx, new_id);

        // Update per-area count caches
        {
            let mut neuron_cache = self.cached_neuron_counts_per_area.write();
            if let Some(value) = neuron_cache.remove(old_id) {
                neuron_cache.insert(new_id, value);
            }
            let mut synapse_cache = self.cached_synapse_counts_per_area.write();
            if let Some(value) = synapse_cache.remove(old_id) {
                synapse_cache.insert(new_id, value);
            }
        }

        // Update brain-region membership
        self.brain_regions.rename_cortical_area_id(old_id, new_id);

        // Update cortical mapping properties referencing the old ID
        let old_id_str = old_id.as_base_64();
        let new_id_str = new_id.as_base_64();
        for area in self.cortical_areas.values_mut() {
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

        // Update NPU cortical_id registry if requested
        if update_npu_registry {
            if let Some(ref npu) = self.npu {
                if let Ok(mut npu_lock) = npu.lock() {
                    self.register_area_in_npu(&mut npu_lock, cortical_idx, &new_id);
                }
            }
        }

        self.refresh_cortical_area_hashes(true, true);
        self.refresh_brain_regions_hash();
        self.refresh_cortical_mappings_hash();

        Ok(())
    }

    /// Rename several cortical areas at once without touching neurons or synapses.
    ///
    /// `renames` are simultaneous `(old, new)` pairs, so two areas may swap ids. Every old id must
    /// exist, every new id must be distinct and free once the batch's own sources are removed.
    /// All checks (and the NPU's own check) run before anything changes, so an error leaves the
    /// connectome and the NPU as they were. The cortical index of each area stays, so synapses,
    /// weights, plasticity and memory state are kept.
    ///
    /// Re-keys the area, index and count maps, brain-region membership and IO lists, every
    /// area property that carries an area id (mapping destinations and rule fields, memory
    /// twins, classifier links), classifier records, the per-area stats in the StateManager and
    /// the NPU's id tables (`DynamicNPU::rename_cortical_areas`).
    pub fn rename_cortical_areas(&mut self, renames: &[(CorticalID, CorticalID)]) -> BduResult<()> {
        let id_remap: HashMap<CorticalID, CorticalID> = renames.iter().copied().collect();
        if id_remap.len() != renames.len() {
            return Err(BduError::InvalidArea(
                "rename lists the same source area twice".to_string(),
            ));
        }
        let mut targets: HashSet<CorticalID> = HashSet::new();
        for (old_id, new_id) in renames {
            if !self.cortical_areas.contains_key(old_id) {
                return Err(BduError::InvalidArea(format!(
                    "Cortical area {} does not exist",
                    old_id
                )));
            }
            if !targets.insert(*new_id) {
                return Err(BduError::InvalidArea(format!(
                    "Target id {} is used twice",
                    new_id
                )));
            }
            if self.cortical_areas.contains_key(new_id) && !id_remap.contains_key(new_id) {
                return Err(BduError::InvalidArea(format!(
                    "Cortical area {} already exists",
                    new_id
                )));
            }
        }
        let changed: Vec<(CorticalID, CorticalID)> = renames
            .iter()
            .filter(|(old_id, new_id)| old_id != new_id)
            .copied()
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let id_remap: HashMap<CorticalID, CorticalID> = changed.iter().copied().collect();
        let b64_remap: HashMap<String, String> = changed
            .iter()
            .map(|(old_id, new_id)| (old_id.as_base_64(), new_id.as_base_64()))
            .collect();

        // The NPU checks before it changes anything, so a failure here leaves everything as it was.
        if let Some(npu) = &self.npu {
            let mut npu_lock = npu.lock().map_err(|e| {
                BduError::Internal(format!("Failed to lock NPU for area rename: {}", e))
            })?;
            npu_lock
                .rename_cortical_areas(&changed)
                .map_err(BduError::InvalidArea)?;
        }

        // Phase 1: take every renamed area out. Phase 2: put each back under its new id.
        let mut moved: Vec<(u32, CorticalArea)> = Vec::with_capacity(changed.len());
        for (old_id, new_id) in &changed {
            if let Some(mut area) = self.cortical_areas.remove(old_id) {
                let cortical_idx = area.cortical_idx;
                area.cortical_id = *new_id;
                self.cortical_id_to_idx.remove(old_id);
                moved.push((cortical_idx, area));
            }
        }
        for (cortical_idx, area) in moved {
            let new_id = area.cortical_id;
            self.cortical_id_to_idx.insert(new_id, cortical_idx);
            self.cortical_idx_to_id.insert(cortical_idx, new_id);
            self.cortical_areas.insert(new_id, area);
        }

        // Per-area count caches follow the area.
        {
            let mut neuron_cache = self.cached_neuron_counts_per_area.write();
            let taken: Vec<_> = changed
                .iter()
                .filter_map(|(old_id, new_id)| neuron_cache.remove(old_id).map(|v| (*new_id, v)))
                .collect();
            neuron_cache.extend(taken);
            let mut synapse_cache = self.cached_synapse_counts_per_area.write();
            let taken: Vec<_> = changed
                .iter()
                .filter_map(|(old_id, new_id)| synapse_cache.remove(old_id).map(|v| (*new_id, v)))
                .collect();
            synapse_cache.extend(taken);
        }

        self.brain_regions.rename_cortical_areas(&id_remap);
        for area in self.cortical_areas.values_mut() {
            feagi_evolutionary::rewrite_area_properties(&mut area.properties, &b64_remap);
        }
        for classifier in self.classifiers.values_mut() {
            feagi_evolutionary::remap_classifier_area_fields(classifier, &b64_remap);
        }

        let stats_renames: Vec<(String, String)> = b64_remap
            .iter()
            .map(|(old, new)| (old.clone(), new.clone()))
            .collect();
        StateManager::instance()
            .read()
            .rename_cortical_area_stats(&stats_renames);

        self.refresh_cortical_area_hashes(true, true);
        self.refresh_brain_regions_hash();
        self.refresh_cortical_mappings_hash();
        self.refresh_classifiers_hash();
        Ok(())
    }

    /// Get a cortical area by ID
    pub fn get_cortical_area(&self, cortical_id: &CorticalID) -> Option<&CorticalArea> {
        self.cortical_areas.get(cortical_id)
    }

    /// Get a mutable reference to a cortical area
    pub fn get_cortical_area_mut(&mut self, cortical_id: &CorticalID) -> Option<&mut CorticalArea> {
        self.cortical_areas.get_mut(cortical_id)
    }

    /// Get cortical index by ID
    pub fn get_cortical_idx(&self, cortical_id: &CorticalID) -> Option<u32> {
        self.cortical_id_to_idx.get(cortical_id).copied()
    }

    /// Find which brain region contains a cortical area
    ///
    /// This is used to populate `parent_region_id` in API responses for Brain Visualizer.
    /// Delegates to BrainRegionHierarchy for the actual search.
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area to search for
    ///
    /// # Returns
    /// * `Option<String>` - Parent region ID (UUID string) if found
    ///
    pub fn get_parent_region_id_for_area(&self, cortical_id: &CorticalID) -> Option<String> {
        self.brain_regions.find_region_containing_area(cortical_id)
    }

    /// Recompute brain-region `inputs`/`outputs` registries from current cortical mappings.
    ///
    /// This drives `/v1/region/regions_members` (via `BrainRegion.properties["inputs"/"outputs"]`).
    ///
    /// Semantics (matches Python `_auto_assign_region_io()` and BV expectations):
    /// - **outputs**: Any cortical area *in the region* that connects to an area outside the region
    /// - **inputs**: Any cortical area *in the region* that receives a connection from outside the region
    ///
    /// This function updates the hierarchy in-place and returns the computed base64 ID lists
    /// for downstream persistence into `RuntimeGenome`.
    pub fn recompute_brain_region_io_registry(&mut self) -> BduResult<BrainRegionIoRegistry> {
        use std::collections::HashSet;

        let region_ids: Vec<String> = self
            .brain_regions
            .get_all_region_ids()
            .into_iter()
            .cloned()
            .collect();

        let mut inputs_by_region: HashMap<String, HashSet<String>> = HashMap::new();
        let mut outputs_by_region: HashMap<String, HashSet<String>> = HashMap::new();

        // Initialize so regions with no IO still get cleared deterministically.
        for rid in &region_ids {
            inputs_by_region.insert(rid.clone(), HashSet::new());
            outputs_by_region.insert(rid.clone(), HashSet::new());
        }

        for (src_id, src_area) in &self.cortical_areas {
            let Some(dstmap) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };

            let Some(src_region_id) = self.brain_regions.find_region_containing_area(src_id) else {
                debug!(
                    target: "feagi-bdu",
                    "Skipping region IO for source area {} (not in any region)",
                    src_id.as_base_64()
                );
                continue;
            };

            for dst_id_str in dstmap.keys() {
                let dst_id = CorticalID::try_from_base_64(dst_id_str).map_err(|e| {
                    BduError::InvalidArea(format!(
                        "Unable to recompute region IO: invalid destination cortical id '{}' in cortical_mapping_dst for {}: {}",
                        dst_id_str,
                        src_id.as_base_64(),
                        e
                    ))
                })?;

                let Some(dst_region_id) = self.brain_regions.find_region_containing_area(&dst_id)
                else {
                    warn!(
                        target: "feagi-bdu",
                        "Skipping region IO for destination area {} (not in any region)",
                        dst_id.as_base_64()
                    );
                    continue;
                };

                if src_region_id == dst_region_id {
                    continue;
                }
                if self.mapping_is_classifier_assembly_edge(src_id, &dst_id) {
                    continue;
                }

                outputs_by_region
                    .entry(src_region_id.clone())
                    .or_default()
                    .insert(src_id.as_base_64());
                inputs_by_region
                    .entry(dst_region_id.clone())
                    .or_default()
                    .insert(dst_id.as_base_64());
            }
        }

        // Declared ports are not unioned into the observed `inputs`/`outputs`. Entries that are
        // no longer valid ports (not a member, not exported by a direct child) are dropped from
        // the stored designated lists.
        let ipu_sources = self.ipu_sources_by_destination();
        let port_view = crate::region_io_designation::PortView::new(self, None);
        let mut pruned_designated: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
        let mut port_encoding_by_region: HashMap<String, BTreeMap<String, PortEncoding>> =
            HashMap::new();
        for rid in &region_ids {
            let Some(region) = self.brain_regions.get_region(rid) else {
                continue;
            };
            let in_ids = crate::region_io_designation::parse_designated_id_list(
                region
                    .properties
                    .get(crate::region_io_designation::DESIGNATED_INPUTS_KEY),
            )?;
            let out_ids = crate::region_io_designation::parse_designated_id_list(
                region
                    .properties
                    .get(crate::region_io_designation::DESIGNATED_OUTPUTS_KEY),
            )?;
            let mut kept_in: Vec<String> = in_ids
                .iter()
                .filter(|id| port_view.is_input(rid, id))
                .map(|id| id.as_base_64())
                .collect();
            let mut kept_out: Vec<String> = out_ids
                .iter()
                .filter(|id| port_view.is_output(rid, id))
                .map(|id| id.as_base_64())
                .collect();
            kept_in.sort();
            kept_out.sort();
            let member_in: Vec<String> = kept_in
                .iter()
                .filter(|b| {
                    CorticalID::try_from_base_64(b).is_ok_and(|id| region.contains_area(&id))
                })
                .cloned()
                .collect();
            let member_out: Vec<String> = kept_out
                .iter()
                .filter(|b| {
                    CorticalID::try_from_base_64(b).is_ok_and(|id| region.contains_area(&id))
                })
                .cloned()
                .collect();
            port_encoding_by_region.insert(
                rid.clone(),
                self.derive_region_port_encoding(
                    rid,
                    region,
                    &member_in,
                    &member_out,
                    &ipu_sources,
                )?,
            );
            pruned_designated.insert(rid.clone(), (kept_in, kept_out));
        }

        let mut computed: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
        for rid in region_ids {
            let mut inputs: Vec<String> = inputs_by_region
                .remove(&rid)
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut outputs: Vec<String> = outputs_by_region
                .remove(&rid)
                .unwrap_or_default()
                .into_iter()
                .collect();

            inputs.sort();
            outputs.sort();

            let region = self.brain_regions.get_region_mut(&rid).ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "Unable to recompute region IO: region '{}' not found in hierarchy",
                    rid
                ))
            })?;

            if inputs.is_empty() {
                region.properties.remove("inputs");
            } else {
                region
                    .properties
                    .insert("inputs".to_string(), serde_json::json!(inputs.clone()));
            }

            if outputs.is_empty() {
                region.properties.remove("outputs");
            } else {
                region
                    .properties
                    .insert("outputs".to_string(), serde_json::json!(outputs.clone()));
            }

            if let Some(entries) = port_encoding_by_region.remove(&rid) {
                set_region_port_encoding(region, &entries);
            }

            if let Some((kept_in, kept_out)) = pruned_designated.remove(&rid) {
                if region
                    .properties
                    .contains_key(crate::region_io_designation::DESIGNATED_INPUTS_KEY)
                {
                    region.properties.insert(
                        crate::region_io_designation::DESIGNATED_INPUTS_KEY.to_string(),
                        serde_json::json!(kept_in),
                    );
                }
                if region
                    .properties
                    .contains_key(crate::region_io_designation::DESIGNATED_OUTPUTS_KEY)
                {
                    region.properties.insert(
                        crate::region_io_designation::DESIGNATED_OUTPUTS_KEY.to_string(),
                        serde_json::json!(kept_out),
                    );
                }
            }

            computed.insert(rid, (inputs, outputs));
        }

        self.refresh_brain_regions_hash();

        Ok(computed)
    }

    /// IPU areas with a mapping that carries rules, indexed by destination (base64): the sensory
    /// sources wired directly to each area.
    fn ipu_sources_by_destination(&self) -> HashMap<String, Vec<CorticalID>> {
        let mut sources: HashMap<String, Vec<CorticalID>> = HashMap::new();
        for (src_id, src_area) in &self.cortical_areas {
            if src_id.as_bytes()[0] != b'i' {
                continue;
            }
            let Some(dstmap) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            for (dst_b64, rules) in dstmap {
                if mapping_has_rules(rules) {
                    sources.entry(dst_b64.clone()).or_default().push(*src_id);
                }
            }
        }
        sources
    }

    /// The region's `port_encoding` after this recompute: stored entries of areas that are still
    /// designated, with `wiring` entries re-derived (see [`Self::derive_port_encoding_from_wiring`]).
    /// An `author` entry is never touched.
    fn derive_region_port_encoding(
        &self,
        region_id: &str,
        region: &BrainRegion,
        designated_inputs: &[String],
        designated_outputs: &[String],
        ipu_sources: &HashMap<String, Vec<CorticalID>>,
    ) -> BduResult<BTreeMap<String, PortEncoding>> {
        let mut entries = region_port_encoding(region).map_err(|e| {
            BduError::InvalidArea(format!(
                "Unable to recompute port_encoding of region '{region_id}': {e}"
            ))
        })?;
        let designated: HashSet<&String> = designated_inputs
            .iter()
            .chain(designated_outputs.iter())
            .collect();
        entries.retain(|area_id, _| designated.contains(area_id));
        for (ports, is_input) in [(designated_inputs, true), (designated_outputs, false)] {
            for port_b64 in ports {
                let is_author = entries
                    .get(port_b64)
                    .is_some_and(|entry| entry.source == PortEncodingSource::Author);
                if is_author {
                    continue;
                }
                let port_id = CorticalID::try_from_base_64(port_b64).map_err(|e| {
                    BduError::InvalidArea(format!(
                        "Unable to recompute port_encoding: invalid designated id '{port_b64}': {e}"
                    ))
                })?;
                if let Some(derived) = self.derive_port_encoding_from_wiring(
                    region_id,
                    &port_id,
                    is_input,
                    ipu_sources,
                ) {
                    entries.insert(port_b64.clone(), derived);
                }
            }
        }
        Ok(entries)
    }

    /// Port encoding of one designated port, or `None` to keep the stored entry unchanged.
    ///
    /// * The port is itself an IPU/OPU area: its own flags.
    /// * Otherwise the IO areas wired directly across the region boundary (IPU to a designated
    ///   input, designated output to OPU, mappings with rules only): each field the peers agree
    ///   on is kept, a field they disagree on is unknown.
    /// * No such peer, or a peer whose flag cannot be decoded: `None` (region export strips
    ///   cross-region mappings, so a stored entry must outlive a missing peer).
    fn derive_port_encoding_from_wiring(
        &self,
        region_id: &str,
        port_id: &CorticalID,
        is_input: bool,
        ipu_sources: &HashMap<String, Vec<CorticalID>>,
    ) -> Option<PortEncoding> {
        match decode_io_area(port_id) {
            IoAreaDecode::Fields(_, fields) => {
                return Some(PortEncoding::from_flag_fields(&fields))
            }
            IoAreaDecode::Refused(_) => return None,
            IoAreaDecode::NotIo => {}
        }
        let (wanted, peers): (IoPortSide, Vec<CorticalID>) = if is_input {
            (
                IoPortSide::Input,
                ipu_sources
                    .get(&port_id.as_base_64())
                    .cloned()
                    .unwrap_or_default(),
            )
        } else {
            let destinations = self
                .cortical_areas
                .get(port_id)
                .and_then(|area| area.properties.get("cortical_mapping_dst"))
                .and_then(|v| v.as_object())
                .map(|dstmap| {
                    dstmap
                        .iter()
                        .filter(|(_, rules)| mapping_has_rules(rules))
                        .filter_map(|(dst_b64, _)| CorticalID::try_from_base_64(dst_b64).ok())
                        .collect()
                })
                .unwrap_or_default();
            (IoPortSide::Output, destinations)
        };
        let mut fields = Vec::new();
        for peer in peers {
            // Only areas outside the port's own region count as wired across its boundary.
            if self
                .brain_regions
                .find_region_containing_area(&peer)
                .as_deref()
                == Some(region_id)
            {
                continue;
            }
            match decode_io_area(&peer) {
                IoAreaDecode::Fields(side, peer_fields) if side == wanted => {
                    fields.push(peer_fields)
                }
                IoAreaDecode::Refused(side) if side == wanted => return None,
                _ => {}
            }
        }
        PortEncoding::from_peer_fields(&fields)
    }

    /// Get the root brain region ID (region with no parent)
    ///
    /// # Returns
    /// * `Option<String>` - Root region ID (UUID string) if found
    ///
    pub fn get_root_region_id(&self) -> Option<String> {
        self.brain_regions.get_root_region_id()
    }

    /// Get cortical ID by index
    pub fn get_cortical_id(&self, cortical_idx: u32) -> Option<&CorticalID> {
        self.cortical_idx_to_id.get(&cortical_idx)
    }

    /// Get all cortical_idx -> cortical_id mappings (for burst loop caching)
    /// Returns a HashMap of cortical_idx -> cortical_id (base64 string)
    pub fn get_all_cortical_idx_to_id_mappings(&self) -> ahash::AHashMap<u32, String> {
        self.cortical_idx_to_id
            .iter()
            .map(|(idx, id)| (*idx, id.as_base_64()))
            .collect()
    }

    /// Input areas whose effective `sensory_hold_last_frame` is on: the explicit property
    /// when present, otherwise the sensory unit template default (scalar sensors hold,
    /// vision/audio/boolean do not). Pushed to the burst runner alongside the
    /// visualization granularity cache.
    pub fn get_sensory_hold_areas(&self) -> ahash::AHashSet<CorticalID> {
        self.cortical_areas
            .iter()
            .filter(|(cortical_id, area)| {
                feagi_structures::genomic::resolve_sensory_hold_last_frame(
                    cortical_id,
                    &area.properties,
                )
            })
            .map(|(cortical_id, _)| *cortical_id)
            .collect()
    }

    /// Get all cortical_idx -> visualization_voxel_granularity mappings
    ///
    /// Returns a map of cortical_idx to (granularity_x, granularity_y, granularity_z) for areas that have
    /// visualization voxel granularity configured.
    pub fn get_all_visualization_granularities(&self) -> ahash::AHashMap<u32, (u32, u32, u32)> {
        let mut granularities = ahash::AHashMap::new();
        for (cortical_id, area) in &self.cortical_areas {
            let cortical_idx = self
                .cortical_id_to_idx
                .get(cortical_id)
                .copied()
                .unwrap_or(0);

            // Extract visualization granularity overrides from properties.
            // Default is 1x1x1 (assumed, not stored) so we only include non-default overrides.
            if let Some(granularity_json) = area.properties.get("visualization_voxel_granularity") {
                if let Some(arr) = granularity_json.as_array() {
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
                            let granularity = (x as u32, y as u32, z as u32);
                            // Only include overrides (non-default)
                            if granularity != (1, 1, 1) {
                                granularities.insert(cortical_idx, granularity);
                            }
                        }
                    }
                }
            }
        }
        granularities
    }

    /// Get all cortical area IDs
    pub fn get_cortical_area_ids(&self) -> Vec<&CorticalID> {
        self.cortical_areas.keys().collect()
    }

    /// Get the number of cortical areas
    pub fn get_cortical_area_count(&self) -> usize {
        self.cortical_areas.len()
    }

    /// Get all cortical areas that have synapses targeting the specified area (upstream/afferent areas)
    ///
    /// Reads from the `upstream_cortical_areas` property stored on the cortical area.
    /// This property is maintained by `add_upstream_area()` and `remove_upstream_area()`.
    ///
    /// # Arguments
    ///
    /// * `target_cortical_id` - The cortical area ID to find upstream connections for
    ///
    /// # Returns
    ///
    /// Vec of cortical_idx values for all upstream areas
    ///
    pub fn get_upstream_cortical_areas(&self, target_cortical_id: &CorticalID) -> Vec<u32> {
        if let Some(area) = self.cortical_areas.get(target_cortical_id) {
            if let Some(upstream_prop) = area.properties.get("upstream_cortical_areas") {
                if let Some(upstream_array) = upstream_prop.as_array() {
                    return upstream_array
                        .iter()
                        .filter_map(|v| v.as_u64().map(|n| n as u32))
                        .collect();
                }
            }

            // Property missing - data integrity issue
            warn!(target: "feagi-bdu",
                "Cortical area '{}' missing 'upstream_cortical_areas' property - treating as empty",
                target_cortical_id.as_base_64()
            );
        }

        Vec::new()
    }

    /// Get only episodic-memory upstream cortical indices for a target memory area.
    ///
    /// Reads `cortical_mapping_dst` rules directly. The cached
    /// `upstream_cortical_areas` list is a derived index and can be empty after
    /// connectome import even when the episodic mapping rule is present.
    pub fn get_episodic_memory_upstream_cortical_areas(
        &self,
        target_cortical_id: &CorticalID,
    ) -> Vec<u32> {
        let mut episodic_upstream = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            if src_id == target_cortical_id {
                continue;
            }
            let Some(mapping_dst) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            let Some(rules) =
                Self::get_mapping_rules_for_destination(mapping_dst, target_cortical_id)
            else {
                continue;
            };
            if !rules.iter().any(|rule| {
                let morphology_id = rule
                    .as_object()
                    .and_then(|obj| obj.get("morphology_id"))
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        rule.as_array()
                            .and_then(|arr| arr.first())
                            .and_then(|v| v.as_str())
                    });
                morphology_id.is_some_and(
                    feagi_structures::genomic::classifiers::morphology_is_episodic_input,
                )
            }) {
                continue;
            }
            let Some(&src_idx) = self.cortical_id_to_idx.get(src_id) else {
                continue;
            };
            episodic_upstream.push(src_idx);
        }

        episodic_upstream.sort_unstable();
        episodic_upstream.dedup();
        episodic_upstream
    }

    fn mapping_has_morphology_rule(rules: &[serde_json::Value], morphology: &str) -> bool {
        rules.iter().any(|rule| {
            let morphology_id = rule
                .as_object()
                .and_then(|obj| obj.get("morphology_id"))
                .and_then(|v| v.as_str())
                .or_else(|| {
                    rule.as_array()
                        .and_then(|arr| arr.first())
                        .and_then(|v| v.as_str())
                });
            morphology_id == Some(morphology)
        })
    }

    /// False when `region_id` is root and the area is custom or memory.
    pub fn may_place_area_in_region(&self, region_id: &str, cortical_id: &CorticalID) -> bool {
        if self.get_root_region_id().as_deref() != Some(region_id) {
            return true;
        }
        self.cortical_areas
            .get(cortical_id)
            .is_some_and(Self::area_may_join_root)
    }

    /// Root membership is legal for core, IPU, OPU, and modulator driver areas.
    fn area_may_join_root(area: &CorticalArea) -> bool {
        matches!(
            area.cortical_type,
            CorticalAreaType::Core(_)
                | CorticalAreaType::BrainInput(_)
                | CorticalAreaType::BrainOutput(_)
                | CorticalAreaType::Modulator
        )
    }

    /// True when an area is a classifier assembly internal or the visible stamp.
    fn area_belongs_to_classifier_assembly(area: &CorticalArea) -> bool {
        if area
            .properties
            .get("classifier_assembly")
            .and_then(|value| value.as_bool())
            == Some(true)
        {
            return true;
        }
        matches!(
            area.properties
                .get("classifier_role")
                .and_then(|value| value.as_str()),
            Some("sample_memory") | Some("class_memory") | Some("class_output") | Some("error")
        )
    }

    /// Kernel and class memory stay hidden. A detection twin is a normal custom area.
    fn area_is_hidden_classifier_internal(area: &CorticalArea) -> bool {
        match area
            .properties
            .get("classifier_role")
            .and_then(|value| value.as_str())
        {
            Some("sample_memory") | Some("class_memory") | Some("error") => true,
            Some("class_output") => false,
            _ => {
                area.properties
                    .get("classifier_assembly")
                    .and_then(|value| value.as_bool())
                    == Some(true)
                    && area
                        .properties
                        .get("scan_twin")
                        .and_then(|value| value.as_bool())
                        != Some(true)
            }
        }
    }

    /// Hidden classifier memory edges stay inside the parent region.
    ///
    /// A detection twin maps like any other custom area, including across region
    /// boundaries. Kernel memory and class memory do not.
    fn mapping_is_classifier_assembly_edge(
        &self,
        src_id: &CorticalID,
        dst_id: &CorticalID,
    ) -> bool {
        let src_hidden = self
            .cortical_areas
            .get(src_id)
            .is_some_and(Self::area_is_hidden_classifier_internal);
        let dst_hidden = self
            .cortical_areas
            .get(dst_id)
            .is_some_and(Self::area_is_hidden_classifier_internal);
        if src_hidden || dst_hidden {
            return true;
        }
        let src_key = src_id.as_base_64();
        let dst_key = dst_id.as_base_64();
        self.classifiers.values().any(|classifier| {
            let src_core = classifier.owns_assembly_core(&src_key);
            let dst_core = classifier.owns_assembly_core(&dst_key);
            src_core || dst_core
        })
    }

    /// Upstream cortical indices mapped with `episodic_scan` into the target memory area.
    pub fn get_episodic_scan_upstream_cortical_areas(
        &self,
        target_cortical_id: &CorticalID,
    ) -> Vec<u32> {
        let mut scan_upstream = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            if src_id == target_cortical_id {
                continue;
            }
            let Some(mapping_dst) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            let Some(rules) =
                Self::get_mapping_rules_for_destination(mapping_dst, target_cortical_id)
            else {
                continue;
            };
            if !Self::mapping_has_morphology_rule(rules, "episodic_scan") {
                continue;
            }
            let Some(&src_idx) = self.cortical_id_to_idx.get(src_id) else {
                continue;
            };
            scan_upstream.push(src_idx);
        }
        scan_upstream.sort_unstable();
        scan_upstream.dedup();
        scan_upstream
    }

    fn mapping_from_src_to_dst_has_scan(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> bool {
        let Some(src_area) = self.cortical_areas.get(src_area_id) else {
            return false;
        };
        let Some(mapping_dst) = src_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let Some(rules) = Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id) else {
            return false;
        };
        Self::mapping_has_morphology_rule(rules, "episodic_scan")
    }

    /// Filter upstream cortical indices to exclude memory areas.
    pub fn filter_non_memory_upstream_areas(&self, upstream: &[u32]) -> Vec<u32> {
        upstream
            .iter()
            .filter_map(|idx| {
                let cortical_id = self.cortical_idx_to_id.get(idx)?;
                let area = self.cortical_areas.get(cortical_id)?;
                if matches!(area.cortical_type, CorticalAreaType::Memory(_)) {
                    None
                } else {
                    Some(*idx)
                }
            })
            .collect()
    }

    /// Recompute and persist upstream_cortical_areas for a target area from mapping properties.
    ///
    /// This is a recovery path for stale upstream tracking after connectome or mapping edits.
    pub fn refresh_upstream_cortical_areas_from_mappings(
        &mut self,
        target_cortical_id: &CorticalID,
    ) -> Vec<u32> {
        use std::collections::HashSet;
        let target_id_str = target_cortical_id.as_base_64();
        let mut upstream_idxs = HashSet::new();
        for (src_id, src_area) in &self.cortical_areas {
            if src_id == target_cortical_id {
                continue;
            }
            if let Some(mapping) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            {
                if mapping.contains_key(&target_id_str) {
                    if let Some(&src_idx) = self.cortical_id_to_idx.get(src_id) {
                        upstream_idxs.insert(src_idx);
                    }
                }
            }
        }

        let mut upstream_list: Vec<u32> = upstream_idxs.into_iter().collect();
        upstream_list.sort_unstable();

        if let Some(target_area) = self.cortical_areas.get_mut(target_cortical_id) {
            target_area.properties.insert(
                "upstream_cortical_areas".to_string(),
                serde_json::json!(upstream_list),
            );
        }

        self.get_upstream_cortical_areas(target_cortical_id)
    }

    /// Add an upstream cortical area to a target area's upstream list
    ///
    /// This should be called when synapses are created from src_cortical_idx to target_cortical_id.
    ///
    /// # Arguments
    ///
    /// * `target_cortical_id` - The cortical area receiving connections
    /// * `src_cortical_idx` - The cortical index of the source area
    ///
    pub fn add_upstream_area(&mut self, target_cortical_id: &CorticalID, src_cortical_idx: u32) {
        if let Some(area) = self.cortical_areas.get_mut(target_cortical_id) {
            let upstream_array = area
                .properties
                .entry("upstream_cortical_areas".to_string())
                .or_insert_with(|| serde_json::json!([]));

            if let Some(arr) = upstream_array.as_array_mut() {
                let src_value = serde_json::json!(src_cortical_idx);
                if !arr.contains(&src_value) {
                    arr.push(src_value);
                    debug!(target: "feagi-bdu",
                        "Added upstream area idx={} to cortical area '{}'",
                        src_cortical_idx, target_cortical_id.as_base_64()
                    );
                }
            }
        }
    }

    /// Get the memory twin cortical ID for a given memory area and upstream area.
    pub fn get_memory_twin_for_upstream_idx(
        &self,
        memory_area_idx: u32,
        upstream_idx: u32,
    ) -> Option<CorticalID> {
        let memory_id = self.cortical_idx_to_id.get(&memory_area_idx)?;
        let upstream_id = self.cortical_idx_to_id.get(&upstream_idx)?;
        let area = self.cortical_areas.get(memory_id)?;
        let mapping = area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())?;
        let twin_b64 = mapping.get(&upstream_id.as_base_64())?.as_str()?;
        CorticalID::try_from_base_64(twin_b64).ok()
    }

    /// Diagnose memory-twin eligibility and status for a specific mapping pair.
    ///
    /// This gives API/MCP a one-call answer to:
    /// - whether a twin is expected,
    /// - whether one exists,
    /// - and the precise blocker when it does not.
    pub fn diagnose_memory_twin_for_mapping(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> BduResult<MemoryTwinDiagnostic> {
        let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Source area not found: {}",
                src_area_id.as_base_64()
            ))
        })?;
        let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Destination area not found: {}",
                dst_area_id.as_base_64()
            ))
        })?;

        let src_is_memory = matches!(src_area.cortical_type, CorticalAreaType::Memory(_));
        let dst_is_memory = matches!(dst_area.cortical_type, CorticalAreaType::Memory(_));

        let rules_opt = src_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|mapping_dst| {
                Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id)
            });
        let mapping_exists = rules_opt.is_some();
        let episodic_rule_count = rules_opt
            .map(|rules| {
                rules
                    .iter()
                    .filter(|rule| {
                        let morphology_id = rule
                            .as_object()
                            .and_then(|obj| obj.get("morphology_id"))
                            .and_then(|v| v.as_str())
                            .or_else(|| {
                                rule.as_array()
                                    .and_then(|arr| arr.first())
                                    .and_then(|v| v.as_str())
                            });
                        morphology_id == Some("episodic_memory")
                    })
                    .count()
            })
            .unwrap_or(0);

        let twin_expected =
            mapping_exists && episodic_rule_count > 0 && dst_is_memory && !src_is_memory;
        let twin_cortical_area = dst_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&src_area_id.as_base_64()))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let twin_present = twin_cortical_area.is_some();

        let twin_parent_region_id = twin_cortical_area.as_ref().and_then(|twin_b64| {
            CorticalID::try_from_base_64(twin_b64)
                .ok()
                .and_then(|twin_id| {
                    self.cortical_areas.get(&twin_id).and_then(|area| {
                        area.properties
                            .get("parent_region_id")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string)
                    })
                })
        });
        let src_parent_region_id = src_area
            .properties
            .get("parent_region_id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let dst_parent_region_id = dst_area
            .properties
            .get("parent_region_id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let twin_parent_matches_src_parent = match (&twin_parent_region_id, &src_parent_region_id) {
            (Some(twin_parent), Some(src_parent)) => Some(twin_parent == src_parent),
            (None, None) if twin_present => Some(true),
            _ if twin_present => Some(false),
            _ => None,
        };

        let reason = if !mapping_exists {
            Some("no_mapping_rule_between_src_and_dst".to_string())
        } else if episodic_rule_count == 0 {
            Some("mapping_exists_but_not_episodic_memory".to_string())
        } else if !dst_is_memory {
            Some("destination_is_not_memory_area".to_string())
        } else if src_is_memory {
            Some("upstream_is_memory_area_twin_not_supported".to_string())
        } else if !twin_present {
            Some("twin_expected_but_missing".to_string())
        } else if twin_parent_matches_src_parent == Some(false) {
            Some("twin_parent_region_mismatch_with_source".to_string())
        } else {
            None
        };

        Ok(MemoryTwinDiagnostic {
            src_cortical_area: src_area_id.as_base_64(),
            dst_cortical_area: dst_area_id.as_base_64(),
            src_cortical_type: src_area.cortical_type.to_string(),
            dst_cortical_type: dst_area.cortical_type.to_string(),
            mapping_exists,
            episodic_rule_count,
            twin_expected,
            twin_present,
            twin_cortical_area,
            reason,
            src_parent_region_id,
            dst_parent_region_id,
            twin_parent_region_id,
            twin_parent_matches_src_parent,
        })
    }

    /// Region for a generated custom twin. Root is never a legal result.
    ///
    /// The twin joins the upstream area's region when that region is not root.
    /// When the upstream area is core, IPU, or OPU in root, the twin joins the
    /// memory area's non-root region. With no brain-region hierarchy loaded,
    /// placement is skipped.
    fn non_root_region_for_generated_twin(
        &self,
        upstream_area_id: &CorticalID,
        memory_area_id: &CorticalID,
    ) -> BduResult<Option<String>> {
        if self.get_brain_region_ids().is_empty() {
            return Ok(None);
        }
        let root_id = self.get_root_region_id();
        let is_non_root = |region: &String| root_id.as_ref() != Some(region);
        if let Some(region) = self
            .get_parent_region_id_for_area(upstream_area_id)
            .filter(|region| is_non_root(region))
        {
            return Ok(Some(region));
        }
        if let Some(region) = self
            .get_parent_region_id_for_area(memory_area_id)
            .filter(|region| is_non_root(region))
        {
            return Ok(Some(region));
        }
        Err(BduError::InvalidArea(format!(
            "Generated twin of {} for memory {} cannot join root; root is reserved for core, IPU, OPU, and modulator areas",
            upstream_area_id.as_base_64(),
            memory_area_id.as_base_64()
        )))
    }

    /// Drop root membership, then record the twin on its non-root region.
    fn assign_generated_twin_region(
        &mut self,
        twin_id: &CorticalID,
        upstream_area_id: &CorticalID,
        memory_area_id: &CorticalID,
    ) -> BduResult<()> {
        // A region must never list an area that does not exist.
        if !self.cortical_areas.contains_key(twin_id) {
            return Err(BduError::InvalidArea(format!(
                "Twin area {} not found while assigning its region",
                twin_id.as_base_64()
            )));
        }
        if let Some(root_id) = self.get_root_region_id() {
            if let Some(root) = self.get_brain_region_mut(&root_id) {
                root.remove_area(twin_id);
            }
            if let Some(twin) = self.cortical_areas.get_mut(twin_id) {
                if twin
                    .properties
                    .get("parent_region_id")
                    .and_then(|value| value.as_str())
                    == Some(root_id.as_str())
                {
                    twin.properties.remove("parent_region_id");
                }
            }
        }

        let Some(region_id) =
            self.non_root_region_for_generated_twin(upstream_area_id, memory_area_id)?
        else {
            return Ok(());
        };

        let membership_ids: Vec<String> =
            self.get_brain_region_ids().into_iter().cloned().collect();
        for existing_id in membership_ids {
            if existing_id == region_id {
                continue;
            }
            if let Some(region) = self.get_brain_region_mut(&existing_id) {
                region.remove_area(twin_id);
            }
        }
        let region = self.get_brain_region_mut(&region_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Brain region {} missing while placing twin {}",
                region_id,
                twin_id.as_base_64()
            ))
        })?;
        region.add_area(*twin_id);
        if let Some(twin) = self.cortical_areas.get_mut(twin_id) {
            twin.properties
                .insert("parent_region_id".to_string(), serde_json::json!(region_id));
        }
        self.refresh_brain_regions_hash();
        Ok(())
    }

    /// Delete replay twins that classifier kernel/class memory must not own.
    ///
    /// Detection stamps listed on the classifier, or marked `scan_twin`, stay.
    /// Auto twins minted from the kernel or class `episodic_memory` edge do not.
    pub(crate) fn purge_classifier_auto_twins(&mut self) -> BduResult<usize> {
        let area_ids: Vec<CorticalID> = self.cortical_areas.keys().copied().collect();
        let mut victims: Vec<(CorticalID, CorticalID, CorticalID)> = Vec::new();
        for twin_id in area_ids {
            let Some(twin) = self.cortical_areas.get(&twin_id) else {
                continue;
            };
            let Some(memory_b64) = twin
                .properties
                .get("memory_twin_for")
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let Some(upstream_b64) = twin
                .properties
                .get("memory_twin_of")
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let Ok(memory_id) = CorticalID::try_from_base_64(memory_b64) else {
                continue;
            };
            let Ok(upstream_id) = CorticalID::try_from_base_64(upstream_b64) else {
                continue;
            };
            let Some(memory) = self.cortical_areas.get(&memory_id) else {
                continue;
            };
            if !Self::area_belongs_to_classifier_assembly(memory) {
                continue;
            }
            if self.twin_is_classifier_stamp(&twin_id) {
                continue;
            }
            victims.push((memory_id, upstream_id, twin_id));
        }

        let mut removed = 0usize;
        for (memory_id, upstream_id, twin_id) in victims {
            self.set_memory_twin_mapping(&memory_id, &upstream_id, &twin_id);
            if self
                .teardown_owned_memory_twin_for_mapping(&memory_id, &upstream_id)?
                .is_some()
            {
                removed += 1;
            }
        }
        if removed > 0 {
            info!(
                target: "feagi-bdu",
                "Removed {} classifier auto twin(s) that were not detection stamps",
                removed
            );
        }
        Ok(removed)
    }

    /// True when this memory area must not receive an auto replay twin.
    ///
    /// Classifier kernel and class memory keep their detection stamps. They do
    /// not get a second twin from the kernel/class `episodic_memory` edge.
    pub(crate) fn auto_memory_twin_forbidden(
        &self,
        memory_area_id: &CorticalID,
        twin_id: Option<&CorticalID>,
    ) -> bool {
        let Some(memory) = self.cortical_areas.get(memory_area_id) else {
            return false;
        };
        if !Self::area_belongs_to_classifier_assembly(memory) {
            return false;
        }
        !matches!(twin_id, Some(id) if self.twin_is_classifier_stamp(id))
    }

    /// Ensure a memory twin area exists for the given upstream and memory areas.
    pub fn ensure_memory_twin_area(
        &mut self,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
    ) -> BduResult<CorticalID> {
        use crate::models::CorticalAreaExt;

        let register_replay_mapping = |manager: &mut ConnectomeManager,
                                       twin_id: &CorticalID|
         -> BduResult<()> {
            let Some(npu) = manager.npu.as_ref() else {
                return Ok(());
            };
            let memory_area_idx =
                *manager
                    .cortical_id_to_idx
                    .get(memory_area_id)
                    .ok_or_else(|| {
                        BduError::InvalidArea(format!(
                            "Memory area idx missing for {}",
                            memory_area_id.as_base_64()
                        ))
                    })?;
            let upstream_area_idx = *manager
                .cortical_id_to_idx
                .get(upstream_area_id)
                .ok_or_else(|| {
                    BduError::InvalidArea(format!(
                        "Upstream area idx missing for {}",
                        upstream_area_id.as_base_64()
                    ))
                })?;
            let twin_area_idx = *manager.cortical_id_to_idx.get(twin_id).ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "Twin area idx missing for {}",
                    twin_id.as_base_64()
                ))
            })?;
            let twin_area = manager.cortical_areas.get(twin_id).ok_or_else(|| {
                BduError::InvalidArea(format!("Twin area {} not found", twin_id.as_base_64()))
            })?;
            let potential = twin_area.firing_threshold() + twin_area.firing_threshold_increment();
            if let Ok(mut npu_lock) = npu.lock() {
                npu_lock.register_memory_twin_mapping(
                    memory_area_idx,
                    upstream_area_idx,
                    twin_area_idx,
                    potential,
                );
            }
            Ok(())
        };

        let memory_area = self.cortical_areas.get(memory_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Memory area {} not found",
                memory_area_id.as_base_64()
            ))
        })?;
        let upstream_area = self.cortical_areas.get(upstream_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Upstream area {} not found",
                upstream_area_id.as_base_64()
            ))
        })?;

        if matches!(upstream_area.cortical_type, CorticalAreaType::Memory(_)) {
            return Err(BduError::InvalidArea(format!(
                "Upstream area {} is memory type; twin creation is only for non-memory areas",
                upstream_area_id.as_base_64()
            )));
        }

        let memory_is_classifier = Self::area_belongs_to_classifier_assembly(memory_area);
        let indexed_twin = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&upstream_area_id.as_base_64()))
            .and_then(|v| v.as_str())
            .and_then(|s| CorticalID::try_from_base_64(s).ok());

        if memory_is_classifier {
            if let Some(existing) = indexed_twin {
                if self.twin_is_classifier_stamp(&existing) {
                    self.assign_generated_twin_region(&existing, upstream_area_id, memory_area_id)?;
                    self.ensure_memory_twin_episodic_mapping(memory_area_id, &existing)?;
                    register_replay_mapping(self, &existing)?;
                    self.refresh_cortical_mappings_hash();
                    return Ok(existing);
                }
                self.set_memory_twin_mapping(memory_area_id, upstream_area_id, &existing);
                self.teardown_owned_memory_twin_for_mapping(memory_area_id, upstream_area_id)?;
            }
            return Err(BduError::InvalidArea(format!(
                "Classifier memory {} does not auto-create a replay twin for {}",
                memory_area_id.as_base_64(),
                upstream_area_id.as_base_64()
            )));
        }

        if let Some(existing) = indexed_twin {
            self.assign_generated_twin_region(&existing, upstream_area_id, memory_area_id)?;
            self.ensure_memory_twin_episodic_mapping(memory_area_id, &existing)?;
            register_replay_mapping(self, &existing)?;
            self.refresh_cortical_mappings_hash();
            return Ok(existing);
        }

        let twin_id = self.build_memory_twin_id(memory_area_id, upstream_area_id)?;
        if self.cortical_areas.contains_key(&twin_id) {
            if let Some(existing) = self.cortical_areas.get_mut(&twin_id) {
                let expected_source = upstream_area_id.as_base_64();
                let expected_target = memory_area_id.as_base_64();
                let existing_source = existing
                    .properties
                    .get("memory_twin_of")
                    .and_then(|v| v.as_str());
                let existing_target = existing
                    .properties
                    .get("memory_twin_for")
                    .and_then(|v| v.as_str());
                if existing_source != Some(expected_source.as_str())
                    || existing_target != Some(expected_target.as_str())
                {
                    warn!(
                        target: "feagi-bdu",
                        "Twin cortical ID properties missing/mismatched for {} -> {}; repairing",
                        upstream_area_id.as_base_64(),
                        memory_area_id.as_base_64()
                    );
                    existing.properties.insert(
                        "memory_twin_of".to_string(),
                        serde_json::json!(expected_source),
                    );
                    existing.properties.insert(
                        "memory_twin_for".to_string(),
                        serde_json::json!(expected_target),
                    );
                }
            }
            self.set_memory_twin_mapping(memory_area_id, upstream_area_id, &twin_id);
            self.assign_generated_twin_region(&twin_id, upstream_area_id, memory_area_id)?;
            self.ensure_memory_twin_episodic_mapping(memory_area_id, &twin_id)?;
            register_replay_mapping(self, &twin_id)?;
            self.refresh_cortical_mappings_hash();
            return Ok(twin_id);
        }

        let twin_name = format!("{}_twin", upstream_area.name.replace(' ', "_"));
        let twin_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
        let twin_position = self.build_memory_twin_position(memory_area, upstream_area);
        let mut twin_area = CorticalArea::new(
            twin_id,
            0,
            twin_name,
            upstream_area.dimensions,
            twin_position,
            twin_type,
        )?;
        twin_area.properties = self.build_memory_twin_properties(
            memory_area,
            upstream_area,
            memory_area_id,
            upstream_area_id,
        );

        let _twin_idx = self.add_cortical_area(twin_area)?;
        let _ = self.create_neurons_for_area(&twin_id);

        self.set_memory_twin_mapping(memory_area_id, upstream_area_id, &twin_id);
        if let Err(error) =
            self.assign_generated_twin_region(&twin_id, upstream_area_id, memory_area_id)
        {
            let _ = self.teardown_owned_memory_twin_for_mapping(memory_area_id, upstream_area_id);
            return Err(error);
        }
        self.ensure_memory_twin_episodic_mapping(memory_area_id, &twin_id)?;
        register_replay_mapping(self, &twin_id)?;
        self.refresh_cortical_mappings_hash();
        Ok(twin_id)
    }

    /// Class output for `episodic_scan`, with no `memory_replay`.
    ///
    /// Kernel mode is `1×1×n` and fires depth `z`. Scanner mode is
    /// `field_w × field_h × 1` and carries the class as potential.
    pub fn ensure_scan_twin_area(
        &mut self,
        memory_area_id: &CorticalID,
        field_area_id: &CorticalID,
    ) -> BduResult<CorticalID> {
        let training_mode = self
            .cortical_areas
            .get(memory_area_id)
            .and_then(|area| area.properties.get("classifier_training_mode"))
            .and_then(|value| value.as_str())
            .unwrap_or("kernel")
            .to_string();
        let kernel_class_count = if training_mode == "scanner" {
            None
        } else {
            Some(self.classifier_class_channel_count(memory_area_id)?)
        };
        let memory_area = self.cortical_areas.get(memory_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Memory area {} not found",
                memory_area_id.as_base_64()
            ))
        })?;
        let field_area = self.cortical_areas.get(field_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Scan field area {} not found",
                field_area_id.as_base_64()
            ))
        })?;
        if matches!(field_area.cortical_type, CorticalAreaType::Memory(_)) {
            return Err(BduError::InvalidArea(format!(
                "Scan field {} is memory type; scan twins are only for non-memory fields",
                field_area_id.as_base_64()
            )));
        }

        if let Some(existing) = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&field_area_id.as_base_64()))
            .and_then(|v| v.as_str())
            .and_then(|s| CorticalID::try_from_base_64(s).ok())
        {
            self.assign_generated_twin_region(&existing, field_area_id, memory_area_id)?;
            self.refresh_cortical_mappings_hash();
            return Ok(existing);
        }

        let twin_id = self.build_scan_twin_id(memory_area_id, field_area_id)?;
        if self.cortical_areas.contains_key(&twin_id) {
            self.set_memory_twin_mapping(memory_area_id, field_area_id, &twin_id);
            self.assign_generated_twin_region(&twin_id, field_area_id, memory_area_id)?;
            self.refresh_cortical_mappings_hash();
            return Ok(twin_id);
        }

        let twin_name = format!("{}_scan_twin", field_area.name.replace(' ', "_"));
        let twin_type = CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire);
        let twin_position = self.build_memory_twin_position(memory_area, field_area);
        let (twin_width, twin_height, twin_depth, forwards_potential) =
            if training_mode == "scanner" {
                (
                    field_area.dimensions.width,
                    field_area.dimensions.height,
                    1,
                    true,
                )
            } else {
                let class_count = kernel_class_count.ok_or_else(|| {
                    BduError::InvalidArea(format!(
                        "Memory area {} has no kernel class count; scan twin cannot be sized",
                        memory_area_id.as_base_64()
                    ))
                })?;
                (1, 1, class_count, false)
            };
        let twin_dims = CorticalAreaDimensions::new(twin_width, twin_height, twin_depth)
            .map_err(|e| BduError::Internal(format!("Invalid scan twin dimensions: {}", e)))?;
        let mut twin_area =
            CorticalArea::new(twin_id, 0, twin_name, twin_dims, twin_position, twin_type)?;
        twin_area.properties = self.build_memory_twin_properties(
            memory_area,
            field_area,
            memory_area_id,
            field_area_id,
        );
        twin_area
            .properties
            .insert("scan_twin".to_string(), serde_json::json!(true));
        twin_area.properties.insert(
            "mp_driven_psp".to_string(),
            serde_json::json!(forwards_potential),
        );

        let _twin_idx = self.add_cortical_area(twin_area)?;
        let _ = self.create_neurons_for_area(&twin_id);
        self.set_memory_twin_mapping(memory_area_id, field_area_id, &twin_id);
        if let Err(error) =
            self.assign_generated_twin_region(&twin_id, field_area_id, memory_area_id)
        {
            let _ = self.teardown_owned_memory_twin_for_mapping(memory_area_id, field_area_id);
            return Err(error);
        }
        self.refresh_cortical_mappings_hash();
        Ok(twin_id)
    }

    fn classifier_class_channel_count(&self, memory_area_id: &CorticalID) -> BduResult<u32> {
        let memory_area = self.cortical_areas.get(memory_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Memory area {} not found",
                memory_area_id.as_base_64()
            ))
        })?;
        let class_id = memory_area
            .properties
            .get("classifier_class_area_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "Memory area {} has no classifier_class_area_id; scan twin cannot be sized",
                    memory_area_id.as_base_64()
                ))
            })?;
        let class_cortical_id = CorticalID::try_from_base_64(class_id).map_err(|e| {
            BduError::InvalidArea(format!(
                "Invalid classifier_class_area_id '{}': {}",
                class_id, e
            ))
        })?;
        let class_area = self.cortical_areas.get(&class_cortical_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Classifier class area {} not found",
                class_cortical_id.as_base_64()
            ))
        })?;
        let shape = [
            class_area.dimensions.width,
            class_area.dimensions.height,
            class_area.dimensions.depth,
        ];
        if shape[0] != 1 || shape[1] != 1 || shape[2] == 0 {
            return Err(BduError::InvalidArea(format!(
                "Classifier class area {} must be 1x1xn to size a legacy scan twin",
                class_cortical_id.as_base_64()
            )));
        }
        Ok(shape[2])
    }

    fn build_scan_twin_id(
        &self,
        memory_area_id: &CorticalID,
        field_area_id: &CorticalID,
    ) -> BduResult<CorticalID> {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        hasher.write(memory_area_id.as_base_64().as_bytes());
        hasher.write(field_area_id.as_base_64().as_bytes());
        hasher.write(b"scan_twin");
        let hash = hasher.finish();
        let mut bytes = hash.to_be_bytes();
        bytes[0] = b'c';
        CorticalID::try_from_bytes(&bytes).map_err(|e| {
            BduError::Internal(format!("Failed to build scan twin cortical ID: {}", e))
        })
    }

    fn build_memory_twin_position(
        &self,
        _memory_area: &CorticalArea,
        upstream_area: &CorticalArea,
    ) -> GenomeCoordinate3D {
        let width = upstream_area.dimensions.width as f32;
        let margin = (width * 0.25).ceil() as i32;
        let offset = upstream_area.dimensions.width as i32 + margin;
        GenomeCoordinate3D::new(
            upstream_area.position.x + offset,
            upstream_area.position.y,
            upstream_area.position.z,
        )
    }

    fn build_memory_twin_id(
        &self,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
    ) -> BduResult<CorticalID> {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        hasher.write(memory_area_id.as_base_64().as_bytes());
        hasher.write(upstream_area_id.as_base_64().as_bytes());
        hasher.write(b"memory_twin");
        let hash = hasher.finish();
        let mut bytes = hash.to_be_bytes();
        bytes[0] = b'c';
        CorticalID::try_from_bytes(&bytes)
            .map_err(|e| BduError::Internal(format!("Failed to build twin cortical ID: {}", e)))
    }

    fn build_memory_twin_properties(
        &self,
        _memory_area: &CorticalArea,
        upstream_area: &CorticalArea,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
    ) -> HashMap<String, serde_json::Value> {
        let mut props = upstream_area.properties.clone();
        props.remove("cortical_mapping_dst");
        props.remove("upstream_cortical_areas");
        // Region membership lives on the brain region, not this property bag.
        // assign_generated_twin_region writes the non-root region after creation.
        props.remove("parent_region_id");
        props.insert("cortical_group".to_string(), serde_json::json!("CUSTOM"));
        props.insert("is_mem_type".to_string(), serde_json::json!(false));
        props.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(upstream_area_id.as_base_64()),
        );
        props.insert(
            "memory_twin_for".to_string(),
            serde_json::json!(memory_area_id.as_base_64()),
        );
        props
    }

    pub fn remove_memory_twin_mapping(
        &mut self,
        memory_area_id: &str,
        field_area_id: &str,
    ) -> BduResult<()> {
        let memory_id = CorticalID::try_from_base_64(memory_area_id).map_err(|e| {
            BduError::InvalidArea(format!("Invalid memory area {}: {}", memory_area_id, e))
        })?;
        if let Some(memory_area) = self.cortical_areas.get_mut(&memory_id) {
            if let Some(twins) = memory_area
                .properties
                .get_mut("memory_twin_areas")
                .and_then(|value| value.as_object_mut())
            {
                twins.remove(field_area_id);
            }
        }
        Ok(())
    }

    fn set_memory_twin_mapping(
        &mut self,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
        twin_id: &CorticalID,
    ) {
        if let Some(memory_area) = self.cortical_areas.get_mut(memory_area_id) {
            let mapping = memory_area
                .properties
                .entry("memory_twin_areas".to_string())
                .or_insert_with(|| serde_json::json!({}));
            if let Some(map) = mapping.as_object_mut() {
                map.insert(
                    upstream_area_id.as_base_64(),
                    serde_json::json!(twin_id.as_base_64()),
                );
            }
        }
    }

    /// True when this twin is the classifier stamp, not a leftover auto twin.
    fn twin_is_classifier_stamp(&self, twin_id: &CorticalID) -> bool {
        let twin_b64 = twin_id.as_base_64();
        if self
            .classifiers
            .values()
            .any(|classifier| classifier.binding_for_output(&twin_b64).is_some())
        {
            return true;
        }
        self.cortical_areas
            .get(twin_id)
            .is_some_and(Self::area_belongs_to_classifier_assembly)
    }

    /// Move an existing scan-twin ownership key so deleting the old field mapping
    /// does not tear down the classifier stamp. Also retargets `memory_twin_of`.
    pub fn rekey_memory_twin_source(
        &mut self,
        memory_area_id: &str,
        old_src_area_id: &str,
        new_src_area_id: &str,
    ) -> BduResult<()> {
        if old_src_area_id == new_src_area_id {
            return Ok(());
        }
        let memory_id = CorticalID::try_from_base_64(memory_area_id).map_err(|e| {
            BduError::InvalidArea(format!("Invalid memory area {}: {}", memory_area_id, e))
        })?;
        let twin_entries: Vec<(String, serde_json::Value)> = {
            let memory_area = self.cortical_areas.get(&memory_id).ok_or_else(|| {
                BduError::InvalidArea(format!("Memory area {} not found", memory_area_id))
            })?;
            memory_area
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
                .map(|twins| {
                    twins
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default()
        };
        if twin_entries.is_empty() {
            return Ok(());
        }
        let mut used_key: Option<String> = None;
        let mut twin_id: Option<serde_json::Value> = None;
        if let Some((_, value)) = twin_entries.iter().find(|(key, _)| key == old_src_area_id) {
            used_key = Some(old_src_area_id.to_string());
            twin_id = Some(value.clone());
        } else {
            for (key, value) in &twin_entries {
                let Some(twin_b64) = value.as_str() else {
                    continue;
                };
                let Ok(twin_cortical_id) = CorticalID::try_from_base_64(twin_b64) else {
                    continue;
                };
                let owned_by_old_field = self
                    .cortical_areas
                    .get(&twin_cortical_id)
                    .and_then(|twin| twin.properties.get("memory_twin_of"))
                    .and_then(|property| property.as_str())
                    == Some(old_src_area_id);
                if owned_by_old_field {
                    used_key = Some(key.clone());
                    twin_id = Some(value.clone());
                    break;
                }
            }
        }
        let Some(used_key) = used_key else {
            return Ok(());
        };
        let Some(twin_id) = twin_id else {
            return Ok(());
        };
        if let Some(memory_area) = self.cortical_areas.get_mut(&memory_id) {
            if let Some(twins) = memory_area
                .properties
                .get_mut("memory_twin_areas")
                .and_then(|value| value.as_object_mut())
            {
                twins.remove(&used_key);
                twins.insert(new_src_area_id.to_string(), twin_id.clone());
            }
        }
        if let Some(twin_b64) = twin_id.as_str() {
            if let Ok(twin_cortical_id) = CorticalID::try_from_base_64(twin_b64) {
                if let Some(twin) = self.cortical_areas.get_mut(&twin_cortical_id) {
                    twin.properties.insert(
                        "memory_twin_of".to_string(),
                        serde_json::json!(new_src_area_id),
                    );
                }
            }
        }
        Ok(())
    }

    /// Write the generated memory-to-twin edge as episodic memory.
    ///
    /// This is the recall path onto the twin created from an episodic mapping into
    /// the memory area. It is not an associative STDP mapping. A legacy
    /// `memory_replay` rule on the same pair is replaced.
    fn ensure_memory_twin_episodic_mapping(
        &mut self,
        memory_area_id: &CorticalID,
        twin_id: &CorticalID,
    ) -> BduResult<()> {
        self.write_memory_twin_episodic_mapping(memory_area_id, twin_id, true)
    }

    /// Write the memory-to-twin episodic rule. With `regenerate` the pair's synapses are pruned
    /// and rebuilt from the rules; the connectome-restore path passes `false` because the
    /// snapshot already holds those synapses (including long-term memory neuron edges onto the
    /// twin, which synaptogenesis cannot recreate and a prune would destroy).
    fn write_memory_twin_episodic_mapping(
        &mut self,
        memory_area_id: &CorticalID,
        twin_id: &CorticalID,
        regenerate: bool,
    ) -> BduResult<()> {
        if !self.morphology_registry.contains("episodic_memory") {
            feagi_evolutionary::add_core_morphologies(&mut self.morphology_registry);
        }
        self.refresh_morphologies_hash();
        let mapping_data = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": 1,
            "plasticity_flag": false,
            "plasticity_constant": 0,
            "ltp_multiplier": 0,
            "ltd_multiplier": 0,
            "plasticity_window": 0,
        })];
        // Core-generated twin recall edge, not user wiring, so region IO designation does not apply.
        self.update_cortical_mapping_with_policy(memory_area_id, twin_id, mapping_data, false)?;
        if regenerate {
            let _ = self.regenerate_synapses_for_mapping(memory_area_id, twin_id)?;
        }
        // Update cortical area hash so BV refreshes area details (outgoing mappings).
        self.refresh_cortical_area_hashes(true, false);
        Ok(())
    }

    /// Remove the generated replay twin exclusively owned by one upstream-to-memory mapping.
    ///
    /// The ownership backreferences must match the requested pair before the twin is deleted.
    /// This prevents teardown for one upstream from affecting sibling twins of the same memory area.
    pub fn teardown_owned_memory_twin_for_mapping(
        &mut self,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
    ) -> BduResult<Option<CorticalID>> {
        let upstream_id = upstream_area_id.as_base_64();
        let twin_id = self
            .cortical_areas
            .get(memory_area_id)
            .and_then(|memory_area| memory_area.properties.get("memory_twin_areas"))
            .and_then(|value| value.as_object())
            .and_then(|twins| twins.get(&upstream_id))
            .and_then(|value| value.as_str())
            .map(CorticalID::try_from_base_64)
            .transpose()
            .map_err(|error| {
                BduError::InvalidArea(format!(
                    "Invalid owned memory twin ID for {} -> {}: {}",
                    upstream_area_id.as_base_64(),
                    memory_area_id.as_base_64(),
                    error
                ))
            })?;
        let Some(twin_id) = twin_id else {
            return Ok(None);
        };
        // Classifier stamp is owned by the assembly, not by the field mapping.
        if self.twin_is_classifier_stamp(&twin_id) {
            return Ok(None);
        }

        let twin = self.cortical_areas.get(&twin_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Owned memory twin {} for {} -> {} does not exist",
                twin_id.as_base_64(),
                upstream_area_id.as_base_64(),
                memory_area_id.as_base_64()
            ))
        })?;
        let owned_by_source = twin
            .properties
            .get("memory_twin_of")
            .and_then(|value| value.as_str())
            == Some(upstream_id.as_str());
        let owned_by_memory = twin
            .properties
            .get("memory_twin_for")
            .and_then(|value| value.as_str())
            == Some(memory_area_id.as_base_64().as_str());
        if !owned_by_source || !owned_by_memory {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} is not the generated twin owned by {} -> {}",
                twin_id.as_base_64(),
                upstream_area_id.as_base_64(),
                memory_area_id.as_base_64()
            )));
        }

        let memory_idx = *self.cortical_id_to_idx.get(memory_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Memory area idx missing for {}",
                memory_area_id.as_base_64()
            ))
        })?;
        let upstream_idx = *self
            .cortical_id_to_idx
            .get(upstream_area_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "Upstream area idx missing for {}",
                    upstream_area_id.as_base_64()
                ))
            })?;

        self.update_cortical_mapping(memory_area_id, &twin_id, Vec::new())?;
        let _ = self.regenerate_synapses_for_mapping(memory_area_id, &twin_id)?;
        if let Some(npu) = &self.npu {
            npu.lock()
                .unwrap()
                .unregister_memory_twin_mapping(memory_idx, upstream_idx);
        }

        let memory_area = self.cortical_areas.get_mut(memory_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Memory area {} not found",
                memory_area_id.as_base_64()
            ))
        })?;
        let twins = memory_area
            .properties
            .get_mut("memory_twin_areas")
            .and_then(|value| value.as_object_mut())
            .ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "Memory area {} has invalid memory_twin_areas metadata",
                    memory_area_id.as_base_64()
                ))
            })?;
        twins.remove(&upstream_id);
        if twins.is_empty() {
            memory_area.properties.remove("memory_twin_areas");
        }

        for region_id in self
            .get_brain_region_ids()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Some(region) = self.get_brain_region_mut(&region_id) {
                region.remove_area(&twin_id);
            }
        }
        self.remove_cortical_area(&twin_id)?;
        self.refresh_cortical_mappings_hash();
        Ok(Some(twin_id))
    }

    /// Remove every generated replay twin whose `memory_twin_of` is `upstream_area_id`.
    ///
    /// Saved genomes carry `memory_twin_of` on the twin but not the owner's
    /// `memory_twin_areas` index, so index-driven teardown misses twins of a reloaded brain.
    /// The owner is read from `memory_twin_for`, or from the memory area whose recall mapping
    /// targets the twin. The index is restored for that pair and the removal itself is done by
    /// [`Self::teardown_owned_memory_twin_for_mapping`]. Classifier stamps are left to their
    /// assembly. Returns the ids of the twins removed.
    pub fn teardown_memory_twins_of_upstream(
        &mut self,
        upstream_area_id: &CorticalID,
    ) -> BduResult<Vec<CorticalID>> {
        let upstream_b64 = upstream_area_id.as_base_64();
        let mut owned: Vec<(CorticalID, CorticalID)> = Vec::new();
        for (twin_id, twin) in &self.cortical_areas {
            let twin_of = twin
                .properties
                .get("memory_twin_of")
                .and_then(|value| value.as_str());
            if twin_of != Some(upstream_b64.as_str()) {
                continue;
            }
            let twin_b64 = twin_id.as_base_64();
            let declared_owner = twin
                .properties
                .get("memory_twin_for")
                .and_then(|value| value.as_str())
                .and_then(|owner_b64| CorticalID::try_from_base_64(owner_b64).ok());
            let owner = declared_owner.or_else(|| {
                self.cortical_areas
                    .iter()
                    .find(|(_, area)| {
                        Self::area_is_memory(area)
                            && area
                                .properties
                                .get("cortical_mapping_dst")
                                .and_then(|value| value.as_object())
                                .and_then(|dstmap| dstmap.get(&twin_b64))
                                .is_some_and(Self::mapping_is_generated_twin_recall)
                    })
                    .map(|(memory_id, _)| *memory_id)
            });
            let Some(memory_id) = owner else {
                continue;
            };
            if !self
                .cortical_areas
                .get(&memory_id)
                .is_some_and(Self::area_is_memory)
            {
                continue;
            }
            owned.push((memory_id, *twin_id));
        }

        let mut removed = Vec::new();
        for (memory_id, twin_id) in owned {
            if self.twin_is_classifier_stamp(&twin_id) {
                continue;
            }
            if let Some(twin) = self.cortical_areas.get_mut(&twin_id) {
                twin.properties.insert(
                    "memory_twin_for".to_string(),
                    serde_json::json!(memory_id.as_base_64()),
                );
            }
            self.set_memory_twin_mapping(&memory_id, upstream_area_id, &twin_id);
            if let Some(twin_id) =
                self.teardown_owned_memory_twin_for_mapping(&memory_id, upstream_area_id)?
            {
                removed.push(twin_id);
            }
        }
        Ok(removed)
    }

    /// Remove an upstream cortical area from a target area's upstream list
    ///
    /// This should be called when all synapses from src_cortical_idx to target_cortical_id are deleted.
    ///
    /// # Arguments
    ///
    /// * `target_cortical_id` - The cortical area that had connections
    /// * `src_cortical_idx` - The cortical index of the source area to remove
    ///
    pub fn remove_upstream_area(&mut self, target_cortical_id: &CorticalID, src_cortical_idx: u32) {
        if let Some(area) = self.cortical_areas.get_mut(target_cortical_id) {
            if let Some(upstream_prop) = area.properties.get_mut("upstream_cortical_areas") {
                if let Some(arr) = upstream_prop.as_array_mut() {
                    let src_value = serde_json::json!(src_cortical_idx);
                    if let Some(pos) = arr.iter().position(|v| v == &src_value) {
                        arr.remove(pos);
                        debug!(target: "feagi-bdu",
                            "Removed upstream area idx={} from cortical area '{}'",
                            src_cortical_idx, target_cortical_id.as_base_64()
                        );
                    }
                }
            }
        }
    }

    /// Check if a cortical area exists
    pub fn has_cortical_area(&self, cortical_id: &CorticalID) -> bool {
        self.cortical_areas.contains_key(cortical_id)
    }

    /// Check if the connectome is initialized (has areas)
    pub fn is_initialized(&self) -> bool {
        self.initialized && !self.cortical_areas.is_empty()
    }

    // ======================================================================
    // Brain Region Management
    // ======================================================================

    /// Add a brain region
    pub fn add_brain_region(
        &mut self,
        region: BrainRegion,
        parent_id: Option<String>,
    ) -> BduResult<()> {
        self.brain_regions.add_region(region, parent_id)?;
        self.refresh_brain_regions_hash();
        Ok(())
    }

    /// Remove a brain region
    pub fn remove_brain_region(&mut self, region_id: &str) -> BduResult<()> {
        self.brain_regions.remove_region(region_id)?;
        self.refresh_brain_regions_hash();
        Ok(())
    }

    /// Drop the entire brain-region hierarchy.
    ///
    /// Connectome import uses this instead of deleting regions one-by-one because
    /// `remove_brain_region` refuses to delete the live root.
    pub fn clear_brain_regions(&mut self) {
        self.brain_regions.clear();
        self.refresh_brain_regions_hash();
    }

    /// Replace the live classifier registry from a loaded genome.
    pub fn replace_classifiers(
        &mut self,
        classifiers: HashMap<String, feagi_structures::genomic::classifiers::Classifier>,
    ) {
        self.classifiers = classifiers;
        self.refresh_classifiers_hash();
    }

    /// Replace the live IO plate registry from a loaded genome. Area membership
    /// (`io_plate_id`) arrives with the areas.
    ///
    /// Reservation-scope rule: plates whose scope is missing or differs from the current scope
    /// are dropped and their areas set Unassigned (`io_plate_id` cleared). Returns the dropped
    /// plate ids. Call after the areas are in the connectome.
    pub fn replace_io_plates(
        &mut self,
        plates: feagi_structures::genomic::io_plates::IoPlateMap,
    ) -> Vec<String> {
        self.io_plates = plates;
        self.apply_io_plate_scope()
    }

    /// Current IO plate reservation scope.
    pub fn io_plate_scope(&self) -> Option<String> {
        self.io_plate_scope.clone()
    }

    /// Set the current scope and re-apply the rule to the live plates (fail open). Returns the
    /// dropped plate ids. Dropped plates are not restored by setting the old scope back.
    pub fn set_io_plate_scope(&mut self, scope: Option<String>) -> Vec<String> {
        self.io_plate_scope = scope.filter(|s| !s.trim().is_empty());
        self.apply_io_plate_scope()
    }

    fn apply_io_plate_scope(&mut self) -> Vec<String> {
        let (dropped, cleared) =
            feagi_structures::genomic::io_plates::filter_io_plates_for_scope_collect(
                &mut self.io_plates,
                &mut self.cortical_areas,
                self.io_plate_scope.as_deref(),
            );
        self.unwire_io_areas(&cleared);
        dropped
    }

    /// Delete every cortical mapping into and out of `ids`, with their synapses (the mapping
    /// delete path: the `cortical_mapping_dst` entry goes, then the src -> dst synapses are
    /// pruned). Areas, neurons and positions stay. Used whenever an IO area leaves a plate to
    /// become Unassigned, so the next owner never inherits wiring. The removed pairs are queued
    /// for [`Self::take_unwired_io_mappings`]. Returns the removed pairs.
    pub fn unwire_io_areas(&mut self, ids: &[CorticalID]) -> Vec<(CorticalID, CorticalID)> {
        let set: std::collections::HashSet<CorticalID> = ids.iter().copied().collect();
        let mut pairs: Vec<(CorticalID, CorticalID)> = Vec::new();
        if set.is_empty() {
            return pairs;
        }
        for (src, area) in &self.cortical_areas {
            let Some(map) = area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            for key in map.keys() {
                let Ok(dst) = CorticalID::try_from_base_64(key) else {
                    continue;
                };
                if set.contains(src) || set.contains(&dst) {
                    pairs.push((*src, dst));
                }
            }
        }
        pairs.sort_by_key(|(s, d)| (s.as_base_64(), d.as_base_64()));
        for (src, dst) in &pairs {
            if let Err(e) = self.update_cortical_mapping_with_policy(src, dst, Vec::new(), false) {
                // A stale entry (for example a destination that is not loaded) still goes.
                debug!(target: "feagi-bdu", "[IO-PLATE] mapping delete {} -> {} refused ({}); removing the entry directly", src, dst, e);
                if let Some(map) = self
                    .cortical_areas
                    .get_mut(src)
                    .and_then(|a| a.properties.get_mut("cortical_mapping_dst"))
                    .and_then(|v| v.as_object_mut())
                {
                    map.remove(&dst.as_base_64());
                }
                self.refresh_cortical_mappings_hash();
                continue;
            }
            // Prunes the src -> dst synapses (nothing to prune before the NPU knows the areas,
            // e.g. while a genome is loading).
            if let Err(e) = self.regenerate_synapses_for_mapping(src, dst) {
                debug!(target: "feagi-bdu", "[IO-PLATE] no synapse prune for {} -> {}: {}", src, dst, e);
            }
        }
        if !pairs.is_empty() {
            if let Err(e) = self.recompute_brain_region_io_registry() {
                warn!(target: "feagi-bdu", "[IO-PLATE] region IO recompute after unwiring failed: {}", e);
            }
        }
        self.unwired_io_mappings.extend(pairs.iter().copied());
        pairs
    }

    /// Drain the mappings removed by [`Self::unwire_io_areas`] since the last call.
    pub fn take_unwired_io_mappings(&mut self) -> Vec<(CorticalID, CorticalID)> {
        std::mem::take(&mut self.unwired_io_mappings)
    }

    /// Snapshot of the IO plate registry, keyed by plate_id.
    pub fn list_io_plates(&self) -> feagi_structures::genomic::io_plates::IoPlateMap {
        self.io_plates.clone()
    }

    /// Assign IO areas to the plate of `owner_agent_uuid` (see
    /// [`feagi_structures::genomic::io_plates::assign_io_areas`]).
    pub fn assign_io_areas(
        &mut self,
        owner_agent_uuid: &str,
        label: &str,
        area_ids: &[CorticalID],
    ) -> Result<
        feagi_structures::genomic::io_plates::AssignOutcome,
        feagi_structures::genomic::io_plates::IoPlateError,
    > {
        feagi_structures::genomic::io_plates::assign_io_areas(
            &mut self.io_plates,
            &mut self.cortical_areas,
            owner_agent_uuid,
            label,
            area_ids,
            self.io_plate_scope.as_deref(),
        )
    }

    /// Delete a plate record and clear `io_plate_id` on its areas, then unwire those areas
    /// (every mapping into and out of them, with synapses). Areas and neurons stay.
    /// Returns the cleared area ids and the number of mappings removed.
    pub fn unlock_io_plate(
        &mut self,
        plate_id: &str,
    ) -> Result<(Vec<CorticalID>, usize), feagi_structures::genomic::io_plates::IoPlateError> {
        let cleared = feagi_structures::genomic::io_plates::unlock_io_plate(
            &mut self.io_plates,
            &mut self.cortical_areas,
            plate_id,
        )?;
        let removed = self.unwire_io_areas(&cleared).len();
        Ok((cleared, removed))
    }

    /// Persist the plate's index map entries (merged over the existing ones).
    pub fn set_io_plate_index_map(
        &mut self,
        plate_id: &str,
        entries: std::collections::BTreeMap<String, u16>,
    ) -> Result<(), feagi_structures::genomic::io_plates::IoPlateError> {
        let plate = self.io_plates.get_mut(plate_id).ok_or_else(|| {
            feagi_structures::genomic::io_plates::IoPlateError::UnknownPlate(plate_id.to_string())
        })?;
        plate.index_map.extend(entries);
        Ok(())
    }

    /// Move a plate anchor.
    pub fn move_io_plate(
        &mut self,
        plate_id: &str,
        anchor: [i32; 3],
    ) -> Result<(), feagi_structures::genomic::io_plates::IoPlateError> {
        feagi_structures::genomic::io_plates::move_io_plate(&mut self.io_plates, plate_id, anchor)
    }

    /// Change a plate label.
    pub fn set_io_plate_label(
        &mut self,
        plate_id: &str,
        label: &str,
    ) -> Result<(), feagi_structures::genomic::io_plates::IoPlateError> {
        feagi_structures::genomic::io_plates::set_io_plate_label(
            &mut self.io_plates,
            plate_id,
            label,
        )
    }

    /// Area ids on a plate, sorted by base64 id.
    pub fn io_plate_area_ids(&self, plate_id: &str) -> Vec<CorticalID> {
        feagi_structures::genomic::io_plates::areas_of_plate(&self.cortical_areas, plate_id)
    }

    /// Project a loaded classifier record onto the areas the scan reads.
    ///
    /// The genome persists the classifier object and `memory_twin_of`. It does
    /// not persist `memory_twin_areas` or the classifier area ids. Those live
    /// properties are what `build_memory_scan_config` requires, so load has to
    /// write them back from the classifier record.
    pub fn apply_loaded_classifier_assemblies(&mut self) {
        let classifiers: Vec<_> = self.classifiers.values().cloned().collect();
        for classifier in classifiers {
            self.apply_loaded_classifier_assembly(&classifier);
        }
        self.resync_classifier_watches();
    }

    fn apply_loaded_classifier_assembly(
        &mut self,
        classifier: &feagi_structures::genomic::classifiers::Classifier,
    ) {
        let Ok(sample_mem_id) = CorticalID::try_from_base_64(&classifier.sample_memory_id) else {
            return;
        };
        let Ok(class_mem_id) = CorticalID::try_from_base_64(&classifier.class_memory_id) else {
            return;
        };

        let mut output_map = serde_json::Map::new();
        for binding in &classifier.class_bindings {
            if binding.class_area_id.is_empty() || binding.class_output_area_id.is_empty() {
                continue;
            }
            let Ok(output_id) = CorticalID::try_from_base_64(&binding.class_output_area_id) else {
                continue;
            };
            if !self.cortical_areas.contains_key(&output_id) {
                continue;
            }
            output_map.insert(
                binding.class_area_id.clone(),
                serde_json::json!(binding.class_output_area_id),
            );
            if let Ok(class_id) = CorticalID::try_from_base_64(&binding.class_area_id) {
                if let Some(class_area) = self.cortical_areas.get_mut(&class_id) {
                    Self::ensure_assembly_burst(class_area);
                }
            }
            if let Some(output_area) = self.cortical_areas.get_mut(&output_id) {
                output_area
                    .properties
                    .insert("classifier_assembly".to_string(), serde_json::json!(true));
                output_area.properties.insert(
                    "classifier_role".to_string(),
                    serde_json::json!("class_output"),
                );
                output_area.properties.insert(
                    "memory_twin_of".to_string(),
                    serde_json::json!(binding.class_area_id),
                );
                output_area.properties.insert(
                    "memory_twin_for".to_string(),
                    serde_json::json!(classifier.class_memory_id),
                );
                Self::ensure_assembly_burst(output_area);
            }
        }

        for (answer_id, role) in [
            (&classifier.error_area_id, "error"),
            (&classifier.correct_area_id, "correct"),
        ] {
            let Ok(area_id) = CorticalID::try_from_base_64(answer_id) else {
                continue;
            };
            if let Some(answer_area) = self.cortical_areas.get_mut(&area_id) {
                answer_area
                    .properties
                    .insert("classifier_assembly".to_string(), serde_json::json!(true));
                answer_area
                    .properties
                    .insert("classifier_role".to_string(), serde_json::json!(role));
                Self::ensure_assembly_burst(answer_area);
            }
        }

        if let Some(sample_mem) = self.cortical_areas.get_mut(&sample_mem_id) {
            sample_mem
                .properties
                .insert("classifier_assembly".to_string(), serde_json::json!(true));
            sample_mem.properties.insert(
                "classifier_role".to_string(),
                serde_json::json!("sample_memory"),
            );
            Self::write_classifier_reward_properties(sample_mem, classifier);
            sample_mem.properties.insert(
                "classifier_class_memory_id".to_string(),
                serde_json::json!(classifier.class_memory_id),
            );
            sample_mem
                .properties
                .insert("memory_twin_areas".to_string(), serde_json::json!({}));
            Self::ensure_assembly_burst(sample_mem);
        }
        if let Some(class_mem) = self.cortical_areas.get_mut(&class_mem_id) {
            class_mem
                .properties
                .insert("classifier_assembly".to_string(), serde_json::json!(true));
            class_mem.properties.insert(
                "classifier_role".to_string(),
                serde_json::json!("class_memory"),
            );
            class_mem.properties.insert(
                "classifier_sample_memory_id".to_string(),
                serde_json::json!(classifier.sample_memory_id),
            );
            class_mem.properties.insert(
                "classifier_error_area_id".to_string(),
                serde_json::json!(classifier.error_area_id),
            );
            class_mem.properties.insert(
                "memory_twin_areas".to_string(),
                serde_json::Value::Object(output_map),
            );
            Self::ensure_assembly_burst(class_mem);
        }
        for binding in &classifier.class_bindings {
            if binding.class_output_area_id.is_empty() {
                continue;
            }
            let Ok(output_id) = CorticalID::try_from_base_64(&binding.class_output_area_id) else {
                continue;
            };
            if let Err(error) =
                self.register_class_output_replay(classifier, &binding.class_area_id, &output_id)
            {
                warn!(
                    target: "feagi-bdu",
                    "Class output {} was not registered for replay: {}",
                    binding.class_output_area_id,
                    error
                );
            }
        }
    }

    /// Copy reward settings onto sample memory. Genome save keeps the classifier record.
    fn write_classifier_reward_properties(
        kernel_mem: &mut CorticalArea,
        classifier: &feagi_structures::genomic::classifiers::Classifier,
    ) {
        kernel_mem.properties.remove("classifier_training_mode");
        kernel_mem.properties.remove("classifier_kernel_area_id");
        kernel_mem.properties.remove("classifier_class_area_id");
        kernel_mem.properties.remove("classifier_mask_area_id");
        kernel_mem.properties.remove("classifier_kernel_size");
        kernel_mem.properties.remove("classifier_class_count");
        kernel_mem.properties.insert(
            "classifier_reward_training".to_string(),
            serde_json::json!(classifier.reward_training),
        );
        kernel_mem.properties.remove("classifier_pain_area_id");
        kernel_mem.properties.remove("classifier_pleasure_area_id");
        if let Some(feedback_area_id) = &classifier.answer_feedback_area_id {
            kernel_mem.properties.insert(
                "classifier_answer_feedback_area_id".to_string(),
                serde_json::json!(feedback_area_id),
            );
        } else {
            kernel_mem
                .properties
                .remove("classifier_answer_feedback_area_id");
        }
        kernel_mem.properties.insert(
            "classifier_answer_latency_bursts".to_string(),
            serde_json::json!(classifier.answer_latency_bursts),
        );
        if let Some(learn_area_id) = &classifier.learn_area_id {
            kernel_mem.properties.insert(
                "classifier_learn_area_id".to_string(),
                serde_json::json!(learn_area_id),
            );
        } else {
            kernel_mem.properties.remove("classifier_learn_area_id");
        }
        if let Some(confidence_area_id) = &classifier.confidence_area_id {
            kernel_mem.properties.insert(
                "classifier_confidence_area_id".to_string(),
                serde_json::json!(confidence_area_id),
            );
        } else {
            kernel_mem
                .properties
                .remove("classifier_confidence_area_id");
        }
    }

    /// Assembly areas are created with burst on. A genome saved before that
    /// flag was stored has no key; leave an explicit saved value alone.
    fn ensure_assembly_burst(area: &mut CorticalArea) {
        if !area.properties.contains_key("burst_engine_active") {
            area.properties
                .insert("burst_engine_active".to_string(), serde_json::json!(true));
        }
    }

    pub fn upsert_classifier(
        &mut self,
        classifier: feagi_structures::genomic::classifiers::Classifier,
    ) {
        let classifier_id = classifier.classifier_id.clone();
        self.classifiers
            .insert(classifier_id.clone(), classifier.clone());
        if let Ok(kernel_mem_id) = CorticalID::try_from_base_64(&classifier.sample_memory_id) {
            if self.cortical_areas.contains_key(&kernel_mem_id) {
                self.apply_loaded_classifier_assembly(&classifier);
            }
        }
        self.refresh_classifiers_hash();
        self.resync_classifier_watches();
        self.assign_classifier_circuit_io(&classifier_id);
    }

    /// Designate the classifier circuit's real ports, once (classifier create or binding change).
    ///
    /// Inputs: the input relay areas (sample and class inputs) that are members of the circuit
    /// region; when none is a member, sample memory and class memory are the connectors. Outputs:
    /// the error area, the correct area and every class output. The result is merged into the
    /// region's stored lists (author entries stay) and never recomputed afterwards, so a later
    /// PATCH of the lists survives. The observed `inputs`/`outputs` registry is not touched.
    pub fn assign_classifier_circuit_io(&mut self, classifier_id: &str) {
        let Some(classifier) = self.classifiers.get(classifier_id).cloned() else {
            return;
        };
        let region_id = classifier.parent_region_id.clone();
        let Some(region) = self.get_brain_region(&region_id) else {
            return;
        };
        if region
            .properties
            .get("classifier_circuit")
            .and_then(|value| value.as_bool())
            != Some(true)
        {
            return;
        }

        let member_id = |region: &BrainRegion, area_id: &str| -> Option<String> {
            let cortical_id = CorticalID::try_from_base_64(area_id).ok()?;
            if region.contains_area(&cortical_id) {
                Some(cortical_id.as_base_64())
            } else {
                None
            }
        };
        let mut inputs: Vec<String> = classifier
            .input_area_ids()
            .iter()
            .filter_map(|id| member_id(region, id))
            .collect();
        if inputs.is_empty() {
            for core in [&classifier.sample_memory_id, &classifier.class_memory_id] {
                if let Some(area_id) = member_id(region, core) {
                    inputs.push(area_id);
                }
            }
        }
        let mut outputs = Vec::new();
        for answer_id in [&classifier.error_area_id, &classifier.correct_area_id] {
            if let Some(area_id) = member_id(region, answer_id) {
                outputs.push(area_id);
            }
        }
        for binding in &classifier.class_bindings {
            if let Some(area_id) = member_id(region, &binding.class_output_area_id) {
                outputs.push(area_id);
            }
        }
        if inputs.is_empty() && outputs.is_empty() {
            return;
        }

        let Some(region) = self.get_brain_region_mut(&region_id) else {
            return;
        };
        for (key, derived) in [
            (crate::region_io_designation::DESIGNATED_INPUTS_KEY, inputs),
            (
                crate::region_io_designation::DESIGNATED_OUTPUTS_KEY,
                outputs,
            ),
        ] {
            let mut merged: Vec<String> = region
                .properties
                .get(key)
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            merged.extend(derived);
            merged.sort();
            merged.dedup();
            if !merged.is_empty() {
                region
                    .properties
                    .insert(key.to_string(), serde_json::json!(merged));
            }
        }
        self.refresh_brain_regions_hash();
    }

    /// Rebuild the live scan after the classifier record changes.
    pub fn reconfigure_classifier_scan(&self, kernel_memory_id: &str) {
        #[cfg(feature = "plasticity")]
        {
            let Ok(memory_id) = CorticalID::try_from_base_64(kernel_memory_id) else {
                return;
            };
            let Some(executor) = &self.plasticity_executor else {
                return;
            };
            let Ok(exec) = executor.lock() else {
                return;
            };
            self.configure_memory_scan_on_executor(&*exec, &memory_id);
        }
        #[cfg(not(feature = "plasticity"))]
        {
            let _ = kernel_memory_id;
        }
    }

    pub fn get_classifier(
        &self,
        classifier_id: &str,
    ) -> Option<&feagi_structures::genomic::classifiers::Classifier> {
        self.classifiers.get(classifier_id)
    }

    pub fn list_classifiers(
        &self,
    ) -> HashMap<String, feagi_structures::genomic::classifiers::Classifier> {
        self.classifiers.clone()
    }

    pub fn remove_classifier(
        &mut self,
        classifier_id: &str,
    ) -> Option<feagi_structures::genomic::classifiers::Classifier> {
        let removed = self.classifiers.remove(classifier_id);
        if removed.is_some() {
            self.refresh_classifiers_hash();
            self.resync_classifier_watches();
        }
        removed
    }

    /// Classifiers that own `area_id` as an internal.
    pub fn classifiers_owning_area(
        &self,
        area_id: &str,
    ) -> Vec<feagi_structures::genomic::classifiers::Classifier> {
        self.classifiers
            .values()
            .filter(|classifier| classifier.owns_area(area_id))
            .cloned()
            .collect()
    }

    /// Drop input references when a non-owned area is deleted.
    pub fn clear_classifier_inputs_for_area(&mut self, area_id: &str) -> usize {
        let mut updated = Vec::new();
        let mut removed_outputs = Vec::new();
        for classifier in self.classifiers.values_mut() {
            if classifier.references_input(area_id) {
                if let Some(output_id) = classifier.clear_input(area_id) {
                    removed_outputs.push(output_id);
                }
                updated.push(classifier.clone());
            }
        }
        let count = updated.len();
        for classifier in &updated {
            if let Ok(sample_mem_id) = CorticalID::try_from_base_64(&classifier.sample_memory_id) {
                if self.cortical_areas.contains_key(&sample_mem_id) {
                    self.apply_loaded_classifier_assembly(classifier);
                }
            }
        }
        for output_id in removed_outputs {
            if let Err(error) = self.delete_classifier_class_output(&output_id) {
                warn!(
                    target: "feagi-bdu",
                    "Failed to delete class output {} after input {} was removed: {}",
                    output_id,
                    area_id,
                    error
                );
            }
        }
        if count > 0 {
            self.refresh_classifiers_hash();
            self.resync_classifier_watches();
        }
        count
    }

    /// Bind or clear classifier inputs when a mapping to an owned internal changes.
    ///
    /// A `classifier_class` edge creates a class output matching the class input.
    /// Removing that edge deletes the output. Returns the deleted output ids.
    pub fn apply_classifier_mapping_change(
        &mut self,
        src_area_id: &str,
        dst_area_id: &str,
        morphology_id: &str,
        removed: bool,
    ) -> Vec<String> {
        use feagi_structures::genomic::classifiers::CLASSIFIER_CLASS_MORPHOLOGY;

        let mut updated = 0usize;
        let mut removed_outputs = Vec::new();
        let mut class_adds = Vec::new();
        for classifier in self.classifiers.values_mut() {
            match classifier.apply_mapping_change(src_area_id, dst_area_id, morphology_id, removed)
            {
                Ok(effect) if effect.applied => {
                    updated += 1;
                    if let Some(output_id) = effect.removed_output_id {
                        removed_outputs.push(output_id);
                    } else if !removed && morphology_id == CLASSIFIER_CLASS_MORPHOLOGY {
                        class_adds.push(classifier.classifier_id.clone());
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    warn!(
                        target: "feagi-bdu",
                        "Classifier mapping {} -> {} ({}) was not recorded: {}",
                        src_area_id,
                        dst_area_id,
                        morphology_id,
                        error
                    );
                }
            }
        }
        for output_id in &removed_outputs {
            if let Err(error) = self.delete_classifier_class_output(output_id) {
                warn!(
                    target: "feagi-bdu",
                    "Failed to delete class output {}: {}",
                    output_id,
                    error
                );
            }
        }
        for classifier_id in class_adds {
            if let Err(error) = self.ensure_classifier_class_output(&classifier_id, src_area_id) {
                warn!(
                    target: "feagi-bdu",
                    "Failed to create class output for {} on {}: {}",
                    src_area_id,
                    classifier_id,
                    error
                );
            }
        }
        if updated > 0 {
            self.refresh_classifiers_hash();
            self.resync_classifier_watches();
        }
        removed_outputs
    }

    /// Create the class output for one class input and register it as the replay twin.
    fn ensure_classifier_class_output(
        &mut self,
        classifier_id: &str,
        class_area_id: &str,
    ) -> BduResult<()> {
        use feagi_structures::genomic::classifiers::class_output_area_name;

        let classifier = self
            .classifiers
            .get(classifier_id)
            .cloned()
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Classifier {classifier_id} not found"))
            })?;
        let class_id = CorticalID::try_from_base_64(class_area_id).map_err(|error| {
            BduError::InvalidArea(format!("Invalid class area {class_area_id}: {error}"))
        })?;
        let class_mem_id =
            CorticalID::try_from_base_64(&classifier.class_memory_id).map_err(|error| {
                BduError::InvalidArea(format!(
                    "Invalid class memory {}: {error}",
                    classifier.class_memory_id
                ))
            })?;
        let class_area = self.cortical_areas.get(&class_id).cloned().ok_or_else(|| {
            BduError::InvalidArea(format!("Class area {class_area_id} not found"))
        })?;
        let memory_area = self.cortical_areas.get(&class_mem_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Class memory {} not found",
                classifier.class_memory_id
            ))
        })?;
        let output_id = self.build_class_output_id(&class_mem_id, &class_id)?;
        let output_position = self.build_memory_twin_position(memory_area, &class_area);
        if !self.cortical_areas.contains_key(&output_id) {
            let mut output_area = CorticalArea::new(
                output_id,
                0,
                class_output_area_name(&classifier.name, &class_area.name),
                class_area.dimensions,
                output_position,
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )?;
            output_area
                .properties
                .insert("classifier_assembly".to_string(), serde_json::json!(true));
            output_area.properties.insert(
                "classifier_role".to_string(),
                serde_json::json!("class_output"),
            );
            output_area.properties.insert(
                "memory_twin_of".to_string(),
                serde_json::json!(class_area_id),
            );
            output_area.properties.insert(
                "memory_twin_for".to_string(),
                serde_json::json!(classifier.class_memory_id),
            );
            output_area
                .properties
                .insert("burst_engine_active".to_string(), serde_json::json!(true));
            output_area
                .properties
                .insert("mp_driven_psp".to_string(), serde_json::json!(false));
            output_area
                .properties
                .insert("leak_coefficient".to_string(), serde_json::json!(1.0));
            self.add_cortical_area(output_area)?;
            let _ = self.create_neurons_for_area(&output_id);
            if let Some(region) = self.get_brain_region_mut(&classifier.parent_region_id) {
                region.add_area(output_id);
            }
        }
        self.set_memory_twin_mapping(&class_mem_id, &class_id, &output_id);
        if let Some(classifier) = self.classifiers.get_mut(classifier_id) {
            classifier
                .set_class_output(class_area_id, output_id.as_base_64())
                .map_err(BduError::InvalidArea)?;
        }
        if let Some(classifier) = self.classifiers.get(classifier_id).cloned() {
            self.apply_loaded_classifier_assembly(&classifier);
            self.register_class_output_replay(&classifier, class_area_id, &output_id)?;
        }
        Ok(())
    }

    fn build_class_output_id(
        &self,
        class_memory_id: &CorticalID,
        class_area_id: &CorticalID,
    ) -> BduResult<CorticalID> {
        let mut hasher = Xxh64::new(DATA_HASH_SEED);
        hasher.write(class_memory_id.as_base_64().as_bytes());
        hasher.write(class_area_id.as_base_64().as_bytes());
        hasher.write(b"class_output");
        let hash = hasher.finish();
        let mut bytes = hash.to_be_bytes();
        // Class output is a custom area. Prefix `c` is the custom cortical type.
        bytes[0] = b'c';
        CorticalID::try_from_bytes(&bytes).map_err(|error| {
            BduError::Internal(format!("Failed to build class output id: {error}"))
        })
    }

    fn register_class_output_replay(
        &mut self,
        classifier: &feagi_structures::genomic::classifiers::Classifier,
        class_area_id: &str,
        output_id: &CorticalID,
    ) -> BduResult<()> {
        use crate::models::CorticalAreaExt;

        let Some(npu) = self.npu.as_ref() else {
            return Ok(());
        };
        let class_mem_id =
            CorticalID::try_from_base_64(&classifier.class_memory_id).map_err(|error| {
                BduError::InvalidArea(format!(
                    "Invalid class memory {}: {error}",
                    classifier.class_memory_id
                ))
            })?;
        let class_id = CorticalID::try_from_base_64(class_area_id).map_err(|error| {
            BduError::InvalidArea(format!("Invalid class area {class_area_id}: {error}"))
        })?;
        let memory_idx = *self.cortical_id_to_idx.get(&class_mem_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Class memory idx missing for {}",
                classifier.class_memory_id
            ))
        })?;
        let class_idx = *self.cortical_id_to_idx.get(&class_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Class area idx missing for {class_area_id}"))
        })?;
        let output_idx = *self.cortical_id_to_idx.get(output_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "Class output idx missing for {}",
                output_id.as_base_64()
            ))
        })?;
        let output_area = self.cortical_areas.get(output_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Class output {} not found", output_id.as_base_64()))
        })?;
        let potential = output_area.firing_threshold() + output_area.firing_threshold_increment();
        if let Ok(mut npu_lock) = npu.lock() {
            npu_lock.register_memory_twin_mapping(memory_idx, class_idx, output_idx, potential);
        }
        Ok(())
    }

    fn delete_classifier_class_output(&mut self, output_area_id: &str) -> BduResult<()> {
        let output_id = CorticalID::try_from_base_64(output_area_id).map_err(|error| {
            BduError::InvalidArea(format!("Invalid class output {output_area_id}: {error}"))
        })?;
        let Some(output_area) = self.cortical_areas.get(&output_id) else {
            return Ok(());
        };
        let class_area_id = output_area
            .properties
            .get("memory_twin_of")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let class_memory_id = output_area
            .properties
            .get("memory_twin_for")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        if let (Some(class_area_id), Some(class_memory_id)) = (class_area_id, class_memory_id) {
            if let (Ok(class_id), Ok(memory_id)) = (
                CorticalID::try_from_base_64(&class_area_id),
                CorticalID::try_from_base_64(&class_memory_id),
            ) {
                if let (Some(&memory_idx), Some(&class_idx)) = (
                    self.cortical_id_to_idx.get(&memory_id),
                    self.cortical_id_to_idx.get(&class_id),
                ) {
                    if let Some(npu) = &self.npu {
                        if let Ok(mut npu_lock) = npu.lock() {
                            npu_lock.unregister_memory_twin_mapping(memory_idx, class_idx);
                        }
                    }
                }
                self.remove_memory_twin_mapping(&class_memory_id, &class_area_id)?;
            }
        }
        for region_id in self
            .get_brain_region_ids()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Some(region) = self.get_brain_region_mut(&region_id) {
                region.remove_area(&output_id);
            }
        }
        if self.cortical_areas.contains_key(&output_id) {
            self.remove_cortical_area(&output_id)?;
        }
        Ok(())
    }

    /// Bursts from a class input firing to its class output answering it, from the
    /// synaptic delay of the class input -> class memory rule (the longest across classes).
    pub fn classifier_answer_delay_bursts(
        &self,
        classifier: &feagi_structures::genomic::classifiers::Classifier,
    ) -> u32 {
        let input_delay = classifier
            .class_bindings
            .iter()
            .filter_map(|binding| {
                let class_id = CorticalID::try_from_base_64(&binding.class_area_id).ok()?;
                let rules = self
                    .cortical_areas
                    .get(&class_id)?
                    .properties
                    .get("cortical_mapping_dst")?
                    .get(&classifier.class_memory_id)?
                    .as_array()?;
                rules
                    .iter()
                    .filter_map(|rule| rule.get("synaptic_delay_bursts")?.as_u64())
                    .max()
            })
            .max()
            .unwrap_or(1) as u32;
        feagi_structures::genomic::classifiers::classifier_answer_delay_bursts(input_delay)
    }

    /// Refresh everything derived from the circuit's classifier timing: the reward mappings'
    /// eligibility, then the error watches.
    fn resync_classifier_watches(&mut self) {
        self.refresh_classifier_reward_eligibility();
        self.sync_classifier_error_watches();
    }

    /// Recompute `eligibility_decay_bursts` on the sample memory -> class memory reward rule of
    /// every classifier with `reward_training` on, from the circuit's current answer delay (the
    /// same rule `sync_classifier_reward_mapping` applies). Only rules whose stored value
    /// differs are changed: the genome-side rule is updated, and a registered NPU mapping is
    /// refreshed in place. Synapses, weights and eligibility traces are not touched.
    pub fn refresh_classifier_reward_eligibility(&mut self) {
        let classifiers: Vec<_> = self
            .classifiers
            .values()
            .filter(|classifier| classifier.reward_training)
            .cloned()
            .collect();
        for classifier in classifiers {
            let (Ok(src_id), Ok(dst_id)) = (
                CorticalID::try_from_base_64(&classifier.sample_memory_id),
                CorticalID::try_from_base_64(&classifier.class_memory_id),
            ) else {
                continue;
            };
            let Some(mut rules) = self.get_mapping_rules(&src_id, &dst_id) else {
                continue;
            };
            let wanted =
                feagi_structures::genomic::classifiers::classifier_reward_eligibility_bursts(
                    self.classifier_answer_delay_bursts(&classifier),
                );
            let mut old_value = None;
            for rule in rules.iter_mut() {
                let Some(object) = rule.as_object_mut() else {
                    continue;
                };
                let is_reward_rule = object.get("morphology_id").and_then(|v| v.as_str())
                    == Some("associative_memory")
                    && object.get("plasticity_mode").and_then(|v| v.as_str()) == Some("rstdp");
                if !is_reward_rule {
                    continue;
                }
                let current = object
                    .get("eligibility_decay_bursts")
                    .and_then(|v| v.as_u64());
                if current != Some(u64::from(wanted)) {
                    old_value = Some(current);
                    object.insert(
                        "eligibility_decay_bursts".to_string(),
                        serde_json::json!(wanted),
                    );
                }
            }
            let Some(old_value) = old_value else {
                continue;
            };
            if let Err(error) = self.update_cortical_mapping(&src_id, &dst_id, rules) {
                warn!(
                    target: "feagi-bdu",
                    "Classifier '{}': reward eligibility update rejected: {}",
                    classifier.name,
                    error
                );
                continue;
            }
            // Refresh the NPU registration only when one exists; a mapping not registered yet
            // (genome load) is registered later from the stored rule.
            let registered = match (
                self.npu.as_ref(),
                self.cortical_id_to_idx.get(&src_id),
                self.cortical_id_to_idx.get(&dst_id),
            ) {
                (Some(npu), Some(&src_idx), Some(&dst_idx)) => npu
                    .lock()
                    .map(|npu| npu.stdp_mapping_params(src_idx, dst_idx).is_some())
                    .unwrap_or(false),
                _ => false,
            };
            if registered {
                if let Err(error) = self.apply_mapping_plasticity_in_place(&src_id, &dst_id) {
                    warn!(
                        target: "feagi-bdu",
                        "Classifier '{}': NPU reward mapping refresh failed: {}",
                        classifier.name,
                        error
                    );
                }
            }
            info!(
                target: "feagi-bdu",
                "Classifier '{}': reward eligibility_decay_bursts {} -> {}",
                classifier.name,
                old_value.map_or("unset".to_string(), |v| v.to_string()),
                wanted
            );
        }
    }

    fn sync_classifier_error_watches(&self) {
        let Some(npu) = self.npu.as_ref() else {
            return;
        };
        let mut watches = Vec::new();
        for classifier in self.classifiers.values() {
            let Ok(error_id) = CorticalID::try_from_base_64(&classifier.error_area_id) else {
                continue;
            };
            let Some(&error_idx) = self.cortical_id_to_idx.get(&error_id) else {
                continue;
            };
            let mut pairs = Vec::new();
            for binding in &classifier.class_bindings {
                let Ok(class_id) = CorticalID::try_from_base_64(&binding.class_area_id) else {
                    continue;
                };
                let Ok(output_id) = CorticalID::try_from_base_64(&binding.class_output_area_id)
                else {
                    continue;
                };
                let Some(&class_idx) = self.cortical_id_to_idx.get(&class_id) else {
                    continue;
                };
                let Some(&output_idx) = self.cortical_id_to_idx.get(&output_id) else {
                    continue;
                };
                pairs.push(feagi_npu_burst_engine::ClassifierErrorPair {
                    input_area_idx: class_idx,
                    output_area_idx: output_idx,
                });
            }
            if !pairs.is_empty() {
                let correct_area_idx = CorticalID::try_from_base_64(&classifier.correct_area_id)
                    .ok()
                    .and_then(|id| self.cortical_id_to_idx.get(&id).copied());
                watches.push(feagi_npu_burst_engine::ClassifierErrorWatch {
                    error_area_idx: error_idx,
                    correct_area_idx,
                    answer_delay_bursts: self.classifier_answer_delay_bursts(classifier),
                    pairs,
                    input_history: Default::default(),
                });
            }
        }
        if let Ok(npu_lock) = npu.lock() {
            npu_lock.set_classifier_error_watches(watches);
        }
    }

    /// Change the parent of an existing brain region.
    pub fn change_brain_region_parent(
        &mut self,
        region_id: &str,
        new_parent_id: &str,
    ) -> BduResult<()> {
        self.brain_regions.change_parent(region_id, new_parent_id)?;
        self.refresh_brain_regions_hash();
        Ok(())
    }

    /// The one membership-change primitive: move cortical areas and/or whole regions into
    /// `to_region`, keeping every mapping.
    ///
    /// Rules (board model): a moved area that was a port is dropped from its old region's lists;
    /// where the move makes a mapping of a moved area cross an edge without a port, the area is
    /// auto-designated (a notice is returned). The change is refused, and fully rolled back, if it
    /// would add violations that auto-designation cannot fix (those on areas that did not move).
    /// Violations that already existed are allowed and returned.
    pub fn change_membership(
        &mut self,
        areas: &[CorticalID],
        regions: &[String],
        to_region: &str,
    ) -> BduResult<MembershipOutcome> {
        use crate::region_io_designation as rid;

        if self.brain_regions.get_region(to_region).is_none() {
            return Err(BduError::InvalidArea(format!(
                "Brain region {} not found",
                to_region
            )));
        }
        for area in areas {
            if !self.cortical_areas.contains_key(area) {
                return Err(BduError::InvalidArea(format!(
                    "Cortical area {} not found",
                    area.as_base_64()
                )));
            }
        }
        for region_id in regions {
            if self.brain_regions.get_region(region_id).is_none() {
                return Err(BduError::InvalidArea(format!(
                    "Brain region {} not found",
                    region_id
                )));
            }
            if region_id == to_region || self.brain_regions.is_descendant(to_region, region_id) {
                return Err(BduError::InvalidArea(
                    "A region cannot be moved into itself or its own descendant".to_string(),
                ));
            }
            if self.brain_regions.get_parent(region_id).is_none() {
                return Err(BduError::InvalidArea(
                    "The root brain region cannot be moved".to_string(),
                ));
            }
        }

        let before = self.all_crossing_violations();
        let hierarchy_backup = self.brain_regions.clone();
        let area_props_backup: Vec<(CorticalID, Option<serde_json::Value>)> = areas
            .iter()
            .map(|id| {
                (
                    *id,
                    self.cortical_areas
                        .get(id)
                        .and_then(|a| a.properties.get("parent_region_id").cloned()),
                )
            })
            .collect();

        let mut moved: HashSet<CorticalID> = areas.iter().copied().collect();
        for region_id in regions {
            for b64 in self.brain_regions.get_all_areas_recursive(region_id) {
                if let Ok(id) = CorticalID::try_from_base_64(&b64) {
                    moved.insert(id);
                }
            }
        }
        let mut notices: Vec<String> = Vec::new();

        for area in areas {
            let old = self.brain_regions.find_region_containing_area(area);
            if old.as_deref() == Some(to_region) {
                continue;
            }
            let all_ids: Vec<String> = self
                .brain_regions
                .get_all_region_ids()
                .into_iter()
                .cloned()
                .collect();
            let area_name = rid::area_label(self, area);
            for region_id in all_ids {
                let name = rid::region_name(self, &region_id);
                let Some(region) = self.brain_regions.get_region_mut(&region_id) else {
                    continue;
                };
                if !region.remove_area(area) {
                    continue;
                }
                for (key, word) in [
                    (rid::DESIGNATED_INPUTS_KEY, "input"),
                    (rid::DESIGNATED_OUTPUTS_KEY, "output"),
                ] {
                    let b64 = area.as_base_64();
                    let Some(list) = region.properties.get(key).and_then(|v| v.as_array()) else {
                        continue;
                    };
                    if list.iter().any(|v| v.as_str() == Some(b64.as_str())) {
                        let kept: Vec<serde_json::Value> = list
                            .iter()
                            .filter(|v| v.as_str() != Some(b64.as_str()))
                            .cloned()
                            .collect();
                        region
                            .properties
                            .insert(key.to_string(), serde_json::Value::Array(kept));
                        notices.push(format!(
                            "{} was an {} port of {} and was removed from its ports",
                            area_name, word, name
                        ));
                    }
                }
            }
            if let Some(target) = self.brain_regions.get_region_mut(to_region) {
                target.add_area(*area);
            }
            if let Some(a) = self.cortical_areas.get_mut(area) {
                a.properties
                    .insert("parent_region_id".to_string(), serde_json::json!(to_region));
            }
        }
        for region_id in regions {
            if let Err(e) = self.brain_regions.change_parent(region_id, to_region) {
                self.brain_regions = hierarchy_backup;
                return Err(e);
            }
            if let Some(region) = self.brain_regions.get_region_mut(region_id) {
                region.add_property("parent_region_id".to_string(), serde_json::json!(to_region));
            }
        }

        // Auto-designate the moved areas whose mappings now cross an edge.
        let added = rid::added_violations(self, &before);
        for (area, side, region_ids) in rid::auto_designation_plan(self, &added, &moved) {
            let key = match side {
                rid::PortSide::Input => rid::DESIGNATED_INPUTS_KEY,
                rid::PortSide::Output => rid::DESIGNATED_OUTPUTS_KEY,
            };
            let word = match side {
                rid::PortSide::Input => "input",
                rid::PortSide::Output => "output",
            };
            let b64 = area.as_base_64();
            for region_id in region_ids {
                let name = rid::region_name(self, &region_id);
                let label = rid::area_label(self, &area);
                let Some(region) = self.brain_regions.get_region_mut(&region_id) else {
                    continue;
                };
                let mut list: Vec<serde_json::Value> = region
                    .properties
                    .get(key)
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if list.iter().any(|v| v.as_str() == Some(b64.as_str())) {
                    continue;
                }
                list.push(serde_json::json!(b64));
                region
                    .properties
                    .insert(key.to_string(), serde_json::Value::Array(list));
                notices.push(format!(
                    "{} was designated as an {} port of {} because its mappings cross that region's edge",
                    label, word, name
                ));
            }
        }

        let still_added = rid::added_violations(self, &before);
        if !still_added.is_empty() {
            let error = rid::violations_error(self, &still_added);
            self.brain_regions = hierarchy_backup;
            for (id, old) in area_props_backup {
                if let Some(a) = self.cortical_areas.get_mut(&id) {
                    match old {
                        Some(v) => {
                            a.properties.insert("parent_region_id".to_string(), v);
                        }
                        None => {
                            a.properties.remove("parent_region_id");
                        }
                    }
                }
            }
            self.refresh_brain_regions_hash();
            return Err(error);
        }

        self.refresh_brain_regions_hash();
        let io_registry = self.recompute_brain_region_io_registry()?;
        let remaining = self.all_crossing_violations();
        Ok(MembershipOutcome {
            notices,
            violations: remaining,
            io_registry,
        })
    }

    /// Get a brain region by ID
    pub fn get_brain_region(&self, region_id: &str) -> Option<&BrainRegion> {
        self.brain_regions.get_region(region_id)
    }

    /// Get a mutable reference to a brain region
    pub fn get_brain_region_mut(&mut self, region_id: &str) -> Option<&mut BrainRegion> {
        self.brain_regions.get_region_mut(region_id)
    }

    /// Get all brain region IDs
    pub fn get_brain_region_ids(&self) -> Vec<&String> {
        self.brain_regions.get_all_region_ids()
    }

    /// Get the brain region hierarchy
    pub fn get_brain_region_hierarchy(&self) -> &BrainRegionHierarchy {
        &self.brain_regions
    }

    // ========================================================================
    // MORPHOLOGY ACCESS
    // ========================================================================

    /// Get all morphologies from the loaded genome
    pub fn get_morphologies(&self) -> &feagi_evolutionary::MorphologyRegistry {
        &self.morphology_registry
    }

    /// Get morphology count
    pub fn get_morphology_count(&self) -> usize {
        self.morphology_registry.count()
    }

    /// Insert or overwrite a morphology definition in the in-memory registry.
    ///
    /// NOTE: This updates the runtime registry used by mapping/synapse generation.
    /// Callers that also maintain a RuntimeGenome (source of truth) MUST update it too.
    pub fn upsert_morphology(
        &mut self,
        morphology_id: String,
        morphology: feagi_evolutionary::Morphology,
    ) {
        self.morphology_registry
            .add_morphology(morphology_id, morphology);
        self.refresh_morphologies_hash();
    }

    /// Remove a morphology definition from the in-memory registry.
    ///
    /// Returns true if the morphology existed and was removed.
    ///
    /// NOTE: Callers that also maintain a RuntimeGenome (source of truth) MUST update it too.
    pub fn remove_morphology(&mut self, morphology_id: &str) -> bool {
        let removed = self.morphology_registry.remove_morphology(morphology_id);
        if removed {
            self.refresh_morphologies_hash();
        }
        removed
    }

    // ========================================================================
    // CORTICAL MAPPING UPDATES
    // ========================================================================

    /// Update cortical mapping properties between two cortical areas
    ///
    /// Updates only the source area's `cortical_mapping_dst` entry for this destination.
    /// Associative memory mappings are **directed**: a reverse edge (if any) is stored only when
    /// the client updates that pair explicitly (separate PUT).
    ///
    /// # Arguments
    /// * `src_area_id` - Source cortical area ID
    /// * `dst_area_id` - Destination cortical area ID
    /// * `mapping_data` - List of connection specifications
    ///
    /// # Returns
    /// * `BduResult<()>` - Ok if successful, Err otherwise
    pub fn update_cortical_mapping(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        mapping_data: Vec<serde_json::Value>,
    ) -> BduResult<()> {
        self.update_cortical_mapping_with_policy(src_area_id, dst_area_id, mapping_data, true)
    }

    /// Suspend or resume the board rule for mapping writes (genome import paths). Returns the
    /// previous state so a caller can restore it.
    pub fn set_board_rule_suspended(&mut self, suspended: bool) -> bool {
        std::mem::replace(&mut self.board_rule_suspended, suspended)
    }

    /// True while the board rule is suspended for a genome import.
    pub fn board_rule_is_suspended(&self) -> bool {
        self.board_rule_suspended
    }

    /// Same as [`Self::update_cortical_mapping`], with the region IO designation check optional.
    /// Internal callers that write core-generated edges pass `enforce_region_io = false`.
    fn update_cortical_mapping_with_policy(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        mapping_data: Vec<serde_json::Value>,
        enforce_region_io: bool,
    ) -> BduResult<()> {
        use tracing::info;

        self.validate_memory_outbound_mapping_contract(src_area_id, dst_area_id, &mapping_data)?;
        self.validate_sequential_memory_mapping(src_area_id, dst_area_id, &mapping_data)?;
        if enforce_region_io && !self.board_rule_suspended {
            crate::region_io_designation::validate_cross_region_mapping_proposal(
                self,
                src_area_id,
                dst_area_id,
                &mapping_data,
            )?;
        }

        debug!(target: "feagi-bdu", "Updating cortical mapping: {} -> {}", src_area_id, dst_area_id);

        // A `randomizer` rule that arrives without a seed is given one here, once, so the
        // stored rule (and any save that reads it) carries it.
        let mut mapping_data = mapping_data;
        feagi_evolutionary::ensure_randomizer_seeds_in_rules(&mut mapping_data);

        {
            // Get source area (must exist)
            let src_area = self.cortical_areas.get_mut(src_area_id).ok_or_else(|| {
                crate::types::BduError::InvalidArea(format!(
                    "Source area not found: {}",
                    src_area_id
                ))
            })?;

            // Get or create cortical_mapping_dst property
            let cortical_mapping_dst =
                if let Some(existing) = src_area.properties.get_mut("cortical_mapping_dst") {
                    existing.as_object_mut().ok_or_else(|| {
                        crate::types::BduError::InvalidMorphology(
                            "cortical_mapping_dst is not an object".to_string(),
                        )
                    })?
                } else {
                    // Create new cortical_mapping_dst
                    src_area
                        .properties
                        .insert("cortical_mapping_dst".to_string(), serde_json::json!({}));
                    src_area
                        .properties
                        .get_mut("cortical_mapping_dst")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                };

            // Update or add the mapping for this destination
            if mapping_data.is_empty() {
                // Empty mapping_data = delete the connection
                cortical_mapping_dst.remove(&dst_area_id.as_base_64());
                info!(target: "feagi-bdu", "Removed mapping from {} to {}", src_area_id, dst_area_id);
            } else {
                cortical_mapping_dst.insert(
                    dst_area_id.as_base_64(),
                    serde_json::Value::Array(mapping_data.clone()),
                );
                debug!(target: "feagi-bdu", "Updated mapping from {} to {} with {} connections",
                      src_area_id, dst_area_id, mapping_data.len());
            }
        }

        self.refresh_cortical_mappings_hash();

        // A class input -> class memory edge sets the classifier answer delay (and through it
        // the reward eligibility). The sample memory -> class memory edge that the resync
        // itself rewrites is not a class-input edge, so this does not recurse.
        if self.is_classifier_class_input_edge(src_area_id, dst_area_id) {
            self.resync_classifier_watches();
        }

        Ok(())
    }

    /// True when `src -> dst` is a class input -> class memory edge of any classifier.
    fn is_classifier_class_input_edge(&self, src: &CorticalID, dst: &CorticalID) -> bool {
        let (src, dst) = (src.as_base_64(), dst.as_base_64());
        self.classifiers.values().any(|classifier| {
            classifier.class_memory_id == dst
                && classifier
                    .class_bindings
                    .iter()
                    .any(|binding| binding.class_area_id == src)
        })
    }

    /// True when `new_rules` equals `old_rules` rule-for-rule (same count and order) except for
    /// plasticity-only keys, so the update can be applied with
    /// [`Self::apply_mapping_plasticity_in_place`] instead of rebuilding synapses.
    /// Non-object (array-format) rules are never treated as plasticity-only.
    pub fn mapping_rules_differ_only_in_plasticity(
        old_rules: &[serde_json::Value],
        new_rules: &[serde_json::Value],
    ) -> bool {
        if old_rules.is_empty() || old_rules.len() != new_rules.len() {
            return false;
        }
        old_rules.iter().zip(new_rules).all(|(old, new)| {
            let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
                return false;
            };
            let structural = |obj: &serde_json::Map<String, serde_json::Value>| {
                obj.iter()
                    .filter(|(k, _)| !crate::mapping_rule_schema::is_plasticity_only_key(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<serde_json::Map<String, serde_json::Value>>()
            };
            structural(old) == structural(new)
        })
    }

    /// Refresh the plasticity registration of mapping `src -> dst` from its stored rules without
    /// touching synapses or their weights. The registration is dropped first, then re-created for
    /// plastic rules, so turning plasticity off stops learning and turning it on resumes from the
    /// current weights.
    pub fn apply_mapping_plasticity_in_place(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> BduResult<()> {
        let Some(npu_arc) = self.npu.clone() else {
            return Ok(());
        };
        let rules: Vec<serde_json::Value> = self
            .cortical_areas
            .get(src_area_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|v| v.as_object())
            .and_then(|map| Self::get_mapping_rules_for_destination(map, dst_area_id))
            .cloned()
            .unwrap_or_default();
        let src_idx = *self.cortical_id_to_idx.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("No cortical idx for source area {}", src_area_id))
        })?;
        let dst_idx = *self.cortical_id_to_idx.get(dst_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "No cortical idx for destination area {}",
                dst_area_id
            ))
        })?;
        npu_arc
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?
            .unregister_stdp_mapping(src_idx, dst_idx);
        for rule in &rules {
            let Some(rule_obj) = rule.as_object() else {
                continue;
            };
            let plastic = rule_obj
                .get("plasticity_flag")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || rule_obj.get("morphology_id").and_then(|v| v.as_str())
                    == Some("associative_memory");
            if !plastic {
                continue;
            }
            let (_weight, psp, synapse_type, delay_bursts) =
                self.resolve_synapse_params_for_rule(src_area_id, rule)?;
            Self::register_stdp_mapping_for_rule(
                &npu_arc,
                src_area_id,
                dst_area_id,
                src_idx,
                dst_idx,
                rule_obj,
                false,
                psp,
                synapse_type,
                delay_bursts,
            )?;
        }
        Ok(())
    }

    /// Rules stored for the mapping `src -> dst`, if the mapping exists.
    pub fn get_mapping_rules(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> Option<Vec<serde_json::Value>> {
        let mapping_dst = self
            .cortical_areas
            .get(src_area_id)?
            .properties
            .get("cortical_mapping_dst")?
            .as_object()?;
        Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id).cloned()
    }

    /// A rule takes part in plasticity when it is flagged plastic or is an associative
    /// memory rule (the same test the STDP registration path applies).
    fn mapping_rule_is_plastic(rule: &serde_json::Map<String, serde_json::Value>) -> bool {
        rule.get("plasticity_flag")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || rule.get("morphology_id").and_then(|v| v.as_str()) == Some("associative_memory")
    }

    /// Freeze or unfreeze plasticity on `src -> dst` without changing its rule parameters.
    ///
    /// The switch is brain-instance runtime state held by the NPU (saved with the connectome,
    /// never written to the genome). The end-of-burst plasticity pass skips a frozen mapping;
    /// no synapse is pruned or regenerated, so learned weights are kept, and the switch
    /// survives a mapping update because it is keyed by the area pair.
    ///
    /// Returns the number of plastic rules of the mapping; errors when it has none.
    pub fn set_mapping_plasticity_frozen(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        frozen: bool,
    ) -> BduResult<usize> {
        let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Source area not found: {}", src_area_id))
        })?;
        let rules = src_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&dst_area_id.as_base_64()))
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                BduError::InvalidArea(format!(
                    "No mapping from {} to {}",
                    src_area_id.as_base_64(),
                    dst_area_id.as_base_64()
                ))
            })?;
        let plastic_rules = rules
            .iter()
            .filter_map(|rule| rule.as_object())
            .filter(|obj| Self::mapping_rule_is_plastic(obj))
            .count();
        if plastic_rules == 0 {
            return Err(BduError::InvalidMorphology(format!(
                "Mapping {} -> {} has no plastic rule to freeze",
                src_area_id.as_base_64(),
                dst_area_id.as_base_64()
            )));
        }

        let src_idx = self.cortical_id_to_idx.get(src_area_id).copied();
        let dst_idx = self.cortical_id_to_idx.get(dst_area_id).copied();
        if let (Some(npu_arc), Some(src_idx), Some(dst_idx)) = (self.npu.clone(), src_idx, dst_idx)
        {
            let registered = npu_arc
                .lock()
                .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?
                .set_stdp_mapping_frozen(src_idx, dst_idx, frozen);
            if !registered {
                // A plastic rule whose plasticity_mode is `off` is not registered; the switch
                // is still stored so it applies when the mode is switched on.
                tracing::warn!(
                    target: "feagi-bdu",
                    "Mapping {} -> {} is not registered for plasticity in the NPU; learning_frozen={} stored for the pair",
                    src_area_id.as_base_64(),
                    dst_area_id.as_base_64(),
                    frozen
                );
            }
        }
        tracing::info!(
            target: "feagi-bdu",
            "Plasticity on mapping {} -> {} is now {}",
            src_area_id.as_base_64(),
            dst_area_id.as_base_64(),
            if frozen { "frozen" } else { "active" }
        );
        Ok(plastic_rules)
    }

    /// `Some(frozen)` from the NPU's learning-freeze switch for an existing mapping,
    /// `None` when there is no mapping.
    pub fn mapping_plasticity_frozen(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> Option<bool> {
        self.get_mapping_rules(src_area_id, dst_area_id)?;
        let src_idx = self.cortical_id_to_idx.get(src_area_id).copied()?;
        let dst_idx = self.cortical_id_to_idx.get(dst_area_id).copied()?;
        let npu = self.npu.as_ref()?.lock().ok()?;
        Some(
            npu.learning_frozen_mapping_switches()
                .contains(&(src_idx, dst_idx)),
        )
    }

    /// Switch a memory area's learning freeze on or off (brain-instance runtime state in the
    /// NPU). Errors when the area does not exist or is not a memory area.
    pub fn set_memory_area_learning_frozen(
        &mut self,
        area_id: &CorticalID,
        frozen: bool,
    ) -> BduResult<()> {
        let area = self
            .cortical_areas
            .get(area_id)
            .ok_or_else(|| BduError::InvalidArea(format!("Area not found: {}", area_id)))?;
        if !matches!(area.cortical_type, CorticalAreaType::Memory(_)) {
            return Err(BduError::InvalidArea(format!(
                "Area {} is not a memory area",
                area_id.as_base_64()
            )));
        }
        let idx = self
            .cortical_id_to_idx
            .get(area_id)
            .copied()
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Area {} has no NPU index", area_id.as_base_64()))
            })?;
        if let Some(npu_arc) = self.npu.as_ref() {
            npu_arc
                .lock()
                .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?
                .set_area_learning_frozen(idx, frozen);
        }
        Ok(())
    }

    /// Learning-freeze switches as cortical ids: `(memory areas, mappings)`.
    pub fn learning_frozen_switches(&self) -> (Vec<CorticalID>, Vec<(CorticalID, CorticalID)>) {
        let Some(npu_arc) = self.npu.as_ref() else {
            return (Vec::new(), Vec::new());
        };
        let Ok(npu) = npu_arc.lock() else {
            return (Vec::new(), Vec::new());
        };
        let areas = npu
            .learning_frozen_area_switches()
            .into_iter()
            .filter_map(|idx| self.cortical_idx_to_id.get(&idx).copied())
            .collect();
        let mappings = npu
            .learning_frozen_mapping_switches()
            .into_iter()
            .filter_map(|(s, d)| {
                Some((
                    self.cortical_idx_to_id.get(&s).copied()?,
                    self.cortical_idx_to_id.get(&d).copied()?,
                ))
            })
            .collect();
        (areas, mappings)
    }

    /// Restore learning-freeze switches from ids (connectome import). Unknown ids are skipped.
    pub fn restore_learning_frozen_switches(
        &self,
        areas: &[CorticalID],
        mappings: &[(CorticalID, CorticalID)],
    ) {
        let Some(npu_arc) = self.npu.as_ref() else {
            return;
        };
        let Ok(npu) = npu_arc.lock() else {
            return;
        };
        let area_idx = areas
            .iter()
            .filter_map(|id| self.cortical_id_to_idx.get(id).copied())
            .collect();
        let mapping_idx = mappings
            .iter()
            .filter_map(|(s, d)| {
                Some((
                    self.cortical_id_to_idx.get(s).copied()?,
                    self.cortical_id_to_idx.get(d).copied()?,
                ))
            })
            .collect();
        npu.restore_learning_frozen(area_idx, mapping_idx);
    }

    /// Clear every mapping rule into and out of `area_id` and prune the synapses they created.
    ///
    /// Used before an area is removed. A side that has no cortical idx (an area that was
    /// already dropped from the NPU index, or a stale `cortical_mapping_dst` entry) has no
    /// synapses to prune, so its rules are cleared without touching the NPU instead of
    /// failing the whole operation. If pruning does fail, every rule cleared so far is put
    /// back before the error returns, so unrelated mappings stay intact.
    ///
    /// Returns `(cleared_mappings, pruned_incoming_synapses, pruned_outgoing_synapses)`.
    pub fn detach_cortical_area_mappings(
        &mut self,
        area_id: &CorticalID,
    ) -> BduResult<(usize, usize, usize)> {
        let area_b64 = area_id.as_base_64();
        let mut pairs: Vec<(CorticalID, CorticalID, Vec<serde_json::Value>)> = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            if src_id == area_id {
                continue;
            }
            if let Some(rules) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
                .and_then(|mapping| mapping.get(&area_b64))
                .and_then(|value| value.as_array())
            {
                pairs.push((*src_id, *area_id, rules.clone()));
            }
        }
        if let Some(mapping) = self
            .cortical_areas
            .get(area_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|value| value.as_object())
        {
            for (dst_b64, rules) in mapping {
                let Ok(dst_id) = CorticalID::try_from_base_64(dst_b64) else {
                    continue;
                };
                let rules = rules.as_array().cloned().unwrap_or_default();
                pairs.push((*area_id, dst_id, rules));
            }
        }

        let mut cleared: Vec<(CorticalID, CorticalID, Vec<serde_json::Value>)> = Vec::new();
        let mut pruned_incoming = 0usize;
        let mut pruned_outgoing = 0usize;
        for (src_id, dst_id, rules) in pairs {
            let step = (|| -> BduResult<usize> {
                self.update_cortical_mapping(&src_id, &dst_id, Vec::new())?;
                let both_indexed = self.cortical_id_to_idx.contains_key(&src_id)
                    && self.cortical_id_to_idx.contains_key(&dst_id);
                if !both_indexed {
                    warn!(
                        target: "feagi-bdu",
                        "Mapping {} -> {} cleared without synapse pruning: one side has no cortical idx (stale entry)",
                        src_id, dst_id
                    );
                    return Ok(0);
                }
                self.regenerate_synapses_for_mapping(&src_id, &dst_id)
            })();
            match step {
                Ok(pruned) => {
                    if &dst_id == area_id {
                        pruned_incoming += pruned;
                    } else {
                        pruned_outgoing += pruned;
                    }
                    cleared.push((src_id, dst_id, rules));
                }
                Err(err) => {
                    // Restore the rule arrays already removed so other mappings keep their
                    // genome state; their synapses were pruned only when regeneration ran,
                    // which re-creates them from the restored rules.
                    for (src_id, dst_id, rules) in cleared.iter().rev() {
                        if let Err(restore_err) =
                            self.update_cortical_mapping(src_id, dst_id, rules.clone())
                        {
                            warn!(
                                target: "feagi-bdu",
                                "Failed to restore mapping {} -> {} after detach error: {}",
                                src_id, dst_id, restore_err
                            );
                            continue;
                        }
                        if let Err(regen_err) = self.regenerate_synapses_for_mapping(src_id, dst_id)
                        {
                            warn!(
                                target: "feagi-bdu",
                                "Failed to regenerate restored mapping {} -> {}: {}",
                                src_id, dst_id, regen_err
                            );
                        }
                    }
                    return Err(err);
                }
            }
        }
        Ok((cleared.len(), pruned_incoming, pruned_outgoing))
    }

    /// Enforce the directed memory retrieval contract for outbound memory mappings.
    ///
    /// A memory area can connect to a non-memory area only through associative plasticity,
    /// except for its generated episodic edge to one of its own replay twins. A legacy
    /// `memory_replay` rule on that same twin is still accepted until it is rewritten.
    /// Associative rules start without physical synapses; the NPU creates directed synapses
    /// only when source and destination neurons co-fire within the configured plasticity window.
    pub fn validate_memory_outbound_mapping_contract(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        mapping_data: &[serde_json::Value],
    ) -> BduResult<()> {
        if mapping_data.is_empty() {
            return Ok(());
        }
        let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Source area not found: {}", src_area_id))
        })?;
        let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Destination area not found: {}", dst_area_id))
        })?;
        if !matches!(src_area.cortical_type, CorticalAreaType::Memory(_))
            || matches!(dst_area.cortical_type, CorticalAreaType::Memory(_))
        {
            return Ok(());
        }

        for rule in mapping_data {
            let morphology_id = rule
                .as_object()
                .and_then(|rule_obj| rule_obj.get("morphology_id"))
                .and_then(|value| value.as_str())
                .or_else(|| {
                    rule.as_array()
                        .and_then(|rule_array| rule_array.first())
                        .and_then(|value| value.as_str())
                });
            let owns_destination_twin = dst_area
                .properties
                .get("memory_twin_for")
                .and_then(|value| value.as_str())
                == Some(src_area_id.as_base_64().as_str());
            let is_generated_twin_recall = owns_destination_twin
                && matches!(
                    morphology_id,
                    Some("episodic_memory") | Some("memory_replay")
                );
            if morphology_id != Some("associative_memory") && !is_generated_twin_recall {
                return Err(BduError::InvalidMorphology(format!(
                    "Memory-to-non-memory mapping {} -> {} only supports associative_memory \
                     (or episodic_memory to its own twin)",
                    src_area_id, dst_area_id
                )));
            }
        }
        Ok(())
    }

    /// Enforce the `sequential_memory` contract: it is the episode-link loop of one MEMORY
    /// area, so source and destination must be the same memory area, and an area holds at most
    /// one such rule. Mappings without a `sequential_memory` rule are not checked.
    pub fn validate_sequential_memory_mapping(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        mapping_data: &[serde_json::Value],
    ) -> BduResult<()> {
        let count = mapping_data
            .iter()
            .filter(|rule| {
                rule.as_object()
                    .and_then(|rule_obj| rule_obj.get("morphology_id"))
                    .and_then(|value| value.as_str())
                    .or_else(|| {
                        rule.as_array()
                            .and_then(|rule_array| rule_array.first())
                            .and_then(|value| value.as_str())
                    })
                    == Some("sequential_memory")
            })
            .count();
        if count == 0 {
            return Ok(());
        }
        if src_area_id != dst_area_id {
            return Err(BduError::InvalidMorphology(format!(
                "sequential_memory must map a memory area to itself, got {} -> {}",
                src_area_id, dst_area_id
            )));
        }
        let area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Source area not found: {}", src_area_id))
        })?;
        if !matches!(area.cortical_type, CorticalAreaType::Memory(_)) {
            return Err(BduError::InvalidMorphology(format!(
                "sequential_memory is only allowed on a memory area; {} is not a memory area",
                src_area_id
            )));
        }
        if count > 1 {
            return Err(BduError::InvalidMorphology(format!(
                "a memory area may have at most one sequential_memory mapping; {} has {}",
                src_area_id, count
            )));
        }
        Ok(())
    }

    /// Number of synapses that currently exist for the mapping `src` -> `dst`.
    pub fn count_mapping_synapses(&self, src: &CorticalID, dst: &CorticalID) -> usize {
        let (Some(npu), Some(src_idx), Some(dst_idx)) = (
            self.npu.as_ref(),
            self.cortical_id_to_idx.get(src).copied(),
            self.cortical_id_to_idx.get(dst).copied(),
        ) else {
            return 0;
        };
        npu.lock()
            .map(|npu| npu.count_synapses_between_areas(src_idx, dst_idx))
            .unwrap_or(0)
    }

    /// Reads a rule's `one_sided_firing` (`"decrement"` default, or `"ignore"`). Absent or null
    /// resolves to the default; any other value is an error naming the mapping.
    pub fn parse_one_sided_firing(
        rule: &serde_json::Map<String, serde_json::Value>,
        src: &str,
        dst: &str,
    ) -> Result<feagi_npu_burst_engine::npu::OneSidedFiring, String> {
        match rule.get("one_sided_firing") {
            None | Some(serde_json::Value::Null) => {
                Ok(feagi_npu_burst_engine::npu::OneSidedFiring::default())
            }
            Some(serde_json::Value::String(s)) => {
                feagi_npu_burst_engine::npu::OneSidedFiring::parse(s).ok_or_else(|| {
                    format!(
                        "Unknown one_sided_firing '{s}' in mapping rule {src} -> {dst}; expected 'decrement' or 'ignore'"
                    )
                })
            }
            Some(other) => Err(format!(
                "one_sided_firing must be the string 'decrement' or 'ignore' (got {other}) on mapping {src} -> {dst}"
            )),
        }
    }

    /// Checks the plasticity options of one plastic mapping rule that the synapse build would
    /// reject, so a caller can refuse the update before anything is stored. `src` and `dst`
    /// only label the messages.
    pub fn validate_plastic_rule_options(
        rule: &serde_json::Map<String, serde_json::Value>,
        src: &str,
        dst: &str,
    ) -> Result<(), String> {
        let mode = match rule.get("plasticity_mode").and_then(|v| v.as_str()) {
            Some(s) if s.eq_ignore_ascii_case("rstdp") || s.eq_ignore_ascii_case("r-stdp") => {
                "rstdp"
            }
            Some(s) if s.eq_ignore_ascii_case("stdp") => "stdp",
            Some(s) if s.eq_ignore_ascii_case("off") => "off",
            Some(other) => {
                return Err(format!(
                    "Unknown plasticity_mode '{other}' in mapping rule {src} -> {dst}"
                ));
            }
            None => "stdp",
        };
        Self::parse_one_sided_firing(rule, src, dst)?;
        let present = |key: &str| rule.get(key).is_some_and(|v| !v.is_null());
        let eligibility = rule
            .get("eligibility_decay_bursts")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if mode != "rstdp" && eligibility != 0 {
            return Err(format!(
                "eligibility_decay_bursts is only valid when plasticity_mode='rstdp' on mapping {src} -> {dst}"
            ));
        }
        if present("max_weight") {
            let raw = rule.get("max_weight").and_then(|v| v.as_f64());
            match raw {
                None => {
                    return Err(format!(
                        "max_weight must be a number on mapping {src} -> {dst}"
                    ))
                }
                Some(v) if !crate::mapping_rule_schema::MAX_WEIGHT.accepts_number(v) => {
                    return Err(format!(
                        "max_weight must be strictly positive (got {v}) on mapping {src} -> {dst}"
                    ));
                }
                Some(_) => {}
            }
            if mode == "off" {
                return Err(format!(
                    "max_weight is only valid when plasticity_mode is 'stdp' or 'rstdp' (got off) on mapping {src} -> {dst}"
                ));
            }
        }
        if present("plasticity_eta") {
            match rule.get("plasticity_eta").and_then(|v| v.as_f64()) {
                None => {
                    return Err(format!(
                        "plasticity_eta must be a number on mapping {src} -> {dst}"
                    ))
                }
                Some(v) if !crate::mapping_rule_schema::PLASTICITY_ETA.accepts_number(v) => {
                    return Err(format!(
                        "plasticity_eta must be finite and strictly positive (got {v}) on mapping {src} -> {dst}"
                    ));
                }
                Some(_) => {}
            }
            if mode == "off" {
                return Err(format!(
                    "plasticity_eta is only valid when plasticity_mode is 'stdp' or 'rstdp' (got off) on mapping {src} -> {dst}"
                ));
            }
        }
        Ok(())
    }

    /// Regenerate synapses for a specific cortical mapping
    ///
    /// Creates new synapses based on mapping rules. Only removes existing synapses if
    /// a mapping already existed (update case), not for new mappings (allows multiple
    /// synapses between the same neurons).
    ///
    /// # Arguments
    /// * `src_area_id` - Source cortical area ID
    /// * `dst_area_id` - Destination cortical area ID
    ///
    /// # Returns
    /// * `BduResult<usize>` - Number of synapses created
    pub fn regenerate_synapses_for_mapping(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> BduResult<usize> {
        use tracing::info;

        debug!(target: "feagi-bdu", "Regenerating synapses: {} -> {}", src_area_id, dst_area_id);

        let mapping_rules_len = self
            .cortical_areas
            .get(src_area_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&dst_area_id.as_base_64()))
            .and_then(|v| v.as_array())
            .map(|arr| arr.len())
            .unwrap_or(0);
        tracing::debug!(
            target: "feagi-bdu",
            "Mapping rules for {} -> {}: {}",
            src_area_id,
            dst_area_id,
            mapping_rules_len
        );

        // If NPU is available, regenerate synapses
        let Some(npu_arc) = self.npu.clone() else {
            info!(target: "feagi-bdu", "NPU not available - skipping synapse regeneration");
            return Ok(0);
        };

        // Mapping regeneration must be deterministic:
        // - On mapping deletion: prune all synapses from A→B, then attempt synaptogenesis (which yields 0).
        // - On rule removal/updates: prune all synapses from A→B, then re-run synaptogenesis using the *current*
        //   mapping rules. This guarantees stale synapses from removed rules do not persist, while preserving
        //   other A→B mappings by re-creating them from the remaining rules.
        //
        // NOTE: This pruning requires retrieving neuron IDs in each area. Today, that can be O(all_neurons)
        // via `get_neurons_in_cortical_area()`. This is the safest correctness-first behavior.

        let src_idx = *self.cortical_id_to_idx.get(src_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!("No cortical idx for source area {}", src_area_id))
        })?;
        let dst_idx = *self.cortical_id_to_idx.get(dst_area_id).ok_or_else(|| {
            BduError::InvalidArea(format!(
                "No cortical idx for destination area {}",
                dst_area_id
            ))
        })?;

        // Prune all existing synapses from src_area→dst_area before (re)creating based on current rules.
        // This prevents stale synapses when rules are removed/edited.
        let mut pruned_synapse_count: usize = 0;
        use std::time::Instant;
        let start = Instant::now();

        // Get neuron lists (may be slow; see note above).
        //
        // IMPORTANT: Do not rely on per-area cached neuron counts here. Pruning must be correct even if
        // caches are stale (e.g., in tests or during partial initialization). If either side is empty,
        // pruning is a no-op anyway.
        let (sources, targets) = {
            let lock_start = std::time::Instant::now();
            let npu = npu_arc.lock().unwrap();
            let lock_wait = lock_start.elapsed();
            tracing::debug!(
                target: "feagi-bdu",
                "[NPU-LOCK] prune list lock wait {:.2}ms for {} -> {}",
                lock_wait.as_secs_f64() * 1000.0,
                src_area_id,
                dst_area_id
            );
            // Dynamic memory neurons live outside dense neuron storage but their learned
            // associative synapses sit in the same synapse array; without them the prune
            // leaves those synapses (and their plastic weights) behind, so deleting and
            // recreating a mapping restores the old weights.
            let sources: Vec<NeuronId> = npu
                .get_neurons_in_cortical_area(src_idx)
                .into_iter()
                .chain(npu.dynamic_memory_neuron_ids_in_area(src_idx))
                .map(NeuronId)
                .collect();
            let targets: Vec<NeuronId> = npu
                .get_neurons_in_cortical_area(dst_idx)
                .into_iter()
                .chain(npu.dynamic_memory_neuron_ids_in_area(dst_idx))
                .map(NeuronId)
                .collect();
            (sources, targets)
        };

        tracing::debug!(
            target: "feagi-bdu",
            "Prune synapses: {} sources, {} targets",
            sources.len(),
            targets.len()
        );

        if !sources.is_empty() && !targets.is_empty() {
            let remove_start = Instant::now();
            pruned_synapse_count = {
                let lock_start = std::time::Instant::now();
                let mut npu = npu_arc.lock().unwrap();
                let lock_wait = lock_start.elapsed();
                tracing::debug!(
                    target: "feagi-bdu",
                    "[NPU-LOCK] prune remove lock wait {:.2}ms for {} -> {}",
                    lock_wait.as_secs_f64() * 1000.0,
                    src_area_id,
                    dst_area_id
                );
                // Use direct source-target batch removal here rather than index-based removal.
                // This avoids false "Pruned 0" outcomes when propagation synapse_index is stale
                // during repeated rapid remap operations.
                // Episode links (memory.capture) are spared: only deleting the loop removes them.
                npu.remove_synapses_between_sparing(
                    sources,
                    targets,
                    feagi_npu_neural::synapse::SYNAPSE_EDGE_SEQUENTIAL_MEMORY,
                )
            };
            let remove_time = remove_start.elapsed();
            let total_time = start.elapsed();

            info!(
                target: "feagi-bdu",
                "Pruned {} existing synapses for mapping {} -> {} (total={}ms, remove={}ms)",
                pruned_synapse_count,
                src_area_id,
                dst_area_id,
                total_time.as_millis(),
                remove_time.as_millis()
            );

            // Update StateManager synapse count (health_check endpoint)
            if pruned_synapse_count > 0 {
                let pruned_u32 = u32::try_from(pruned_synapse_count).map_err(|_| {
                    BduError::Internal(format!(
                        "Pruned synapse count overflow (usize -> u32): {}",
                        pruned_synapse_count
                    ))
                })?;
                let state_manager = StateManager::instance();
                let state_manager = state_manager.read();
                let core_state = state_manager.get_core_state();
                core_state.subtract_synapse_count(pruned_u32);
                state_manager.subtract_cortical_area_outgoing_synapses(
                    &src_area_id.as_base_64(),
                    pruned_synapse_count,
                );
                state_manager.subtract_cortical_area_incoming_synapses(
                    &dst_area_id.as_base_64(),
                    pruned_synapse_count,
                );

                // Best-effort: adjust per-area outgoing synapse count cache for the source area.
                // (Cache is used for lock-free health-check reads; correctness is eventually
                // consistent via periodic refresh of global count from NPU.)
                {
                    let mut cache = self.cached_synapse_counts_per_area.write();
                    let entry = cache
                        .entry(*src_area_id)
                        .or_insert_with(|| AtomicUsize::new(0));
                    let mut current = entry.load(Ordering::Relaxed);
                    loop {
                        let next = current.saturating_sub(pruned_synapse_count);
                        match entry.compare_exchange(
                            current,
                            next,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(v) => current = v,
                        }
                    }
                }
            }
        }

        // Apply cortical mapping rules to create synapses (may be 0 for memory areas).
        //
        // IMPORTANT:
        // - We already pruned A→B synapses above to ensure no stale synapses remain after a rule removal/update.
        // - `apply_cortical_mapping_for_pair()` returns the created synapse count but does not update
        //   StateManager/caches; we do that immediately after the call.
        let synapse_count = self.apply_cortical_mapping_for_pair(src_area_id, dst_area_id)?;
        if src_idx == dst_idx
            && self
                .cortical_areas
                .get(src_area_id)
                .is_some_and(|a| matches!(a.cortical_type, CorticalAreaType::Memory(_)))
        {
            self.sync_sequential_loop_after_edit(&npu_arc, src_area_id, src_idx);
        }
        tracing::debug!(
            target: "feagi-bdu",
            "Synaptogenesis created {} synapses for {} -> {}",
            synapse_count,
            src_area_id,
            dst_area_id
        );

        // Update synapse count caches and StateManager based on synapses created.
        // NOTE: apply_cortical_mapping_for_pair() does not touch caches/StateManager.
        if synapse_count > 0 {
            let created_u32 = u32::try_from(synapse_count).map_err(|_| {
                BduError::Internal(format!(
                    "Created synapse count overflow (usize -> u32): {}",
                    synapse_count
                ))
            })?;

            // Update per-area outgoing synapse count cache (source area)
            {
                let mut cache = self.cached_synapse_counts_per_area.write();
                cache
                    .entry(*src_area_id)
                    .or_insert_with(|| AtomicUsize::new(0))
                    .fetch_add(synapse_count, Ordering::Relaxed);
            }

            // Update StateManager synapse count (health_check endpoint)
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.add_synapse_count(created_u32);
            state_manager
                .add_cortical_area_outgoing_synapses(&src_area_id.as_base_64(), synapse_count);
            state_manager
                .add_cortical_area_incoming_synapses(&dst_area_id.as_base_64(), synapse_count);
        }

        // Update upstream area tracking based on MAPPING existence, not synapse count
        // Memory areas have 0 synapses but still need upstream tracking for pattern detection
        let src_idx_for_upstream = src_idx;

        // Check if mapping exists by looking at cortical_mapping_dst property (after update)
        let has_mapping = self
            .cortical_areas
            .get(src_area_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&dst_area_id.as_base_64()))
            .is_some();

        debug!(target: "feagi-bdu",
            "Mapping result: {} synapses, {} -> {} (mapping_exists={}, will {}update upstream)",
            synapse_count,
            src_area_id.as_base_64(),
            dst_area_id.as_base_64(),
            has_mapping,
            if has_mapping { "" } else { "NOT " }
        );

        if has_mapping {
            // Mapping exists - add to upstream tracking (for both memory and regular areas)
            self.add_upstream_area(dst_area_id, src_idx_for_upstream);

            if let Some(dst_area) = self.cortical_areas.get(dst_area_id) {
                if matches!(dst_area.cortical_type, CorticalAreaType::Memory(_))
                    && !Self::area_belongs_to_classifier_assembly(dst_area)
                    // Memory -> memory links (e.g. associative_memory) have no twin.
                    && !self.cortical_areas.get(src_area_id).is_some_and(|src| {
                        matches!(src.cortical_type, CorticalAreaType::Memory(_))
                    })
                {
                    let is_scan = self.mapping_from_src_to_dst_has_scan(src_area_id, dst_area_id);
                    let twin_result = if is_scan {
                        self.ensure_scan_twin_area(dst_area_id, src_area_id)
                    } else {
                        self.ensure_memory_twin_area(dst_area_id, src_area_id)
                    };
                    if let Err(e) = twin_result {
                        return Err(BduError::InvalidArea(format!(
                            "Failed to ensure {} twin for {} -> {}: {}",
                            if is_scan { "scan" } else { "memory" },
                            src_area_id.as_base_64(),
                            dst_area_id.as_base_64(),
                            e
                        )));
                    }
                }
            }

            // If destination is a memory area, register it with PlasticityExecutor (automatic)
            #[cfg(feature = "plasticity")]
            if let Some(ref executor) = self.plasticity_executor {
                use feagi_evolutionary::extract_memory_properties;

                if let Some(dst_area) = self.cortical_areas.get(dst_area_id) {
                    if let Some(mem_props) = extract_memory_properties(&dst_area.properties) {
                        let upstream_areas =
                            self.get_episodic_memory_upstream_cortical_areas(dst_area_id);
                        debug!(
                            target: "feagi-bdu",
                            "Registering memory area idx={} id={} upstream={} depth={}",
                            dst_area.cortical_idx,
                            dst_area_id.as_base_64(),
                            upstream_areas.len(),
                            mem_props.temporal_depth
                        );

                        // Ensure FireLedger tracks the upstream areas with at least the required temporal depth.
                        // Dense, burst-aligned tracking is required for correct memory pattern hashing.
                        if let Some(ref npu_arc) = self.npu {
                            if let Ok(mut npu) = npu_arc.lock() {
                                let existing_configs = npu.get_all_fire_ledger_configs();
                                for &upstream_idx in &upstream_areas {
                                    let existing = existing_configs
                                        .iter()
                                        .find(|(idx, _)| *idx == upstream_idx)
                                        .map(|(_, w)| *w)
                                        .unwrap_or(0);

                                    let desired = mem_props.temporal_depth as usize;
                                    let resolved = existing.max(desired);
                                    if resolved != existing {
                                        if let Err(e) =
                                            npu.configure_fire_ledger_window(upstream_idx, resolved)
                                        {
                                            warn!(
                                                target: "feagi-bdu",
                                                "Failed to configure FireLedger window for upstream area idx={} (requested={}): {}",
                                                upstream_idx,
                                                resolved,
                                                e
                                            );
                                        }
                                    }
                                }
                            } else {
                                warn!(target: "feagi-bdu", "Failed to lock NPU for FireLedger configuration");
                            }
                        }

                        self.sync_memory_associative_lif_params(dst_area_id);
                        if let Ok(exec) = executor.lock() {
                            use feagi_npu_plasticity::PlasticityExecutor;

                            let lifecycle_config = crate::memory_lifecycle_config(&mem_props);

                            match crate::memory_mp_mode(&dst_area.properties, &mem_props) {
                                Ok(mp_mode) => {
                                    exec.register_memory_area(
                                        dst_area.cortical_idx,
                                        dst_area_id.as_base_64(),
                                        mem_props.temporal_depth,
                                        upstream_areas.clone(),
                                        Some(lifecycle_config),
                                        mp_mode,
                                    );
                                    self.configure_memory_scan_on_executor(&*exec, dst_area_id);
                                }
                                Err(e) => error!(
                                    target: "feagi-bdu",
                                    "Memory area {} not registered: {}",
                                    dst_area_id.as_base_64(),
                                    e
                                ),
                            }
                        } else {
                            warn!(target: "feagi-bdu", "Failed to lock PlasticityExecutor");
                        }
                    } else {
                        debug!(
                            target: "feagi-bdu",
                            "Skipping plasticity registration: no memory properties for area {}",
                            dst_area_id.as_base_64()
                        );
                    }
                } else {
                    warn!(target: "feagi-bdu", "Destination area {} not found in cortical_areas", dst_area_id.as_base_64());
                }
            } else {
                warn!(
                    target: "feagi-bdu",
                    "PlasticityExecutor not available; memory area {} not registered",
                    dst_area_id.as_base_64()
                );
            }

            #[cfg(not(feature = "plasticity"))]
            {
                info!(target: "feagi-bdu", "Plasticity feature disabled at compile time");
            }
        } else {
            // Mapping deleted - remove from upstream tracking
            self.remove_upstream_area(dst_area_id, src_idx_for_upstream);

            let destination_is_memory = self
                .cortical_areas
                .get(dst_area_id)
                .is_some_and(|area| matches!(area.cortical_type, CorticalAreaType::Memory(_)));
            if destination_is_memory {
                self.teardown_owned_memory_twin_for_mapping(dst_area_id, src_area_id)?;
            }

            // Ensure any STDP mapping parameters for this pair are removed when the mapping is gone.
            let mut npu = npu_arc.lock().unwrap();
            let _was_registered = npu.unregister_stdp_mapping(src_idx, dst_idx);
            // The freeze switch belongs to the mapping: a mapping created later starts unfrozen.
            npu.clear_learning_frozen_for_mapping(src_idx, dst_idx);
        }

        debug!(
            target: "feagi-bdu",
            "Created {} new synapses: {} -> {}",
            synapse_count,
            src_area_id,
            dst_area_id
        );

        // CRITICAL: Rebuild synapse index so removals are reflected in propagation and query paths.
        // Many morphology paths rebuild the index after creation, but pruning requires an explicit rebuild.
        if pruned_synapse_count > 0 || synapse_count == 0 {
            let mut npu = npu_arc.lock().unwrap();
            npu.rebuild_synapse_index();
            info!(
                target: "feagi-bdu",
                "Rebuilt synapse index after regenerating {} -> {} (pruned={}, created={})",
                src_area_id,
                dst_area_id,
                pruned_synapse_count,
                synapse_count
            );
        } else {
            debug!(
                target: "feagi-bdu",
                "Skipped synapse index rebuild for mapping {} -> {} (created={}, pruned=0; index rebuilt during synaptogenesis)",
                src_area_id,
                dst_area_id,
                synapse_count
            );
        }

        // Refresh the global synapse count cache from NPU (deterministic after prune/create).
        {
            let npu = npu_arc.lock().unwrap();
            let fresh_count = npu.get_synapse_count();
            self.cached_synapse_count
                .store(fresh_count, Ordering::Relaxed);
        }

        Ok(synapse_count)
    }

    /// Whole numbers often arrive as JSON floats (e.g. `1.0`); `as_i64`/`as_u64` return None for those.
    fn json_number_as_i64_for_stdp(v: &serde_json::Value) -> Option<i64> {
        v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
    }

    fn json_number_as_usize_for_stdp(v: &serde_json::Value) -> Option<usize> {
        v.as_u64()
            .map(|n| n as usize)
            .or_else(|| v.as_f64().map(|f| f as usize))
    }

    /// Follow a genome modulator rename in the burst engine's modulation groups and area
    /// subscriptions. Call before `sync_modulators_from_genome` pushes the renamed bindings.
    pub fn rename_modulator_in_runtime(&self, old_id: &str, new_id: &str) -> BduResult<()> {
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;
        npu.lock()
            .map_err(|err| BduError::Internal(format!("Failed to lock NPU for modulators: {err}")))?
            .rename_modulator_instance(old_id, new_id);
        Ok(())
    }

    /// Drop a deleted genome modulator from the burst engine's modulation groups and area
    /// subscriptions. Call before `sync_modulators_from_genome` pushes the remaining bindings.
    pub fn remove_modulator_from_runtime(&self, id: &str) -> BduResult<()> {
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;
        npu.lock()
            .map_err(|err| BduError::Internal(format!("Failed to lock NPU for modulators: {err}")))?
            .remove_modulator_instance(id);
        Ok(())
    }

    /// Register STDP mapping parameters for a plastic rule
    #[allow(clippy::too_many_arguments)]
    /// Push genome modulator instances, area subscriptions, and spike-train areas into the NPU.
    pub fn sync_modulators_from_genome(
        &self,
        genome: &feagi_evolutionary::RuntimeGenome,
    ) -> BduResult<()> {
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;
        let mut bindings = Vec::new();
        for (instance_id, instance) in genome.modulators.iter() {
            let driver_cortical_idx = *self
                .cortical_id_to_idx
                .get(&instance.driver_cortical_id)
                .ok_or_else(|| {
                    BduError::Internal(format!(
                        "modulator '{}' driver area {} is not in the connectome",
                        instance_id, instance.driver_cortical_id
                    ))
                })?;
            let full_scale_potential = if instance.graded {
                instance.full_scale_potential.ok_or_else(|| {
                    BduError::Internal(format!(
                        "graded modulator '{}' is missing full_scale_potential",
                        instance_id
                    ))
                })?
            } else {
                0.0
            };
            bindings.push(feagi_npu_burst_engine::modulator_engine::ModulatorBinding {
                instance_id: instance_id.clone(),
                kind: instance.kind,
                magnitude_percent: instance.magnitude_percent,
                graded: instance.graded,
                full_scale_potential,
                driver_cortical_idx,
                recency_window_bursts: instance.recency_window_bursts,
            });
        }
        let mut area_subscriptions = ahash::AHashMap::new();
        let mut spike_train_areas = ahash::AHashSet::new();
        let mut homeostatic_leak_areas = ahash::AHashSet::new();
        for (cortical_id, area) in &genome.cortical_areas {
            let Some(cortical_idx) = self.cortical_id_to_idx.get(cortical_id).copied() else {
                continue;
            };
            if area
                .properties
                .get("spike_train")
                .and_then(|value| value.as_bool())
                == Some(true)
            {
                spike_train_areas.insert(cortical_idx);
            }
            if let Some(value) = area.properties.get("rate_modulated_leak") {
                // Leak-current areas never write the leak coefficient, so they are not modulator
                // baseline owners.
                if feagi_npu_burst_engine::rate_modulated_leak::RateModulatedLeakConfig::parse_from_cortical_property(value)
                    .is_some_and(|c| c.leak_target == feagi_npu_burst_engine::rate_modulated_leak::LeakTarget::Coefficient)
                {
                    homeostatic_leak_areas.insert(cortical_idx);
                }
            }
            if let Some(list) = area
                .properties
                .get("modulators")
                .and_then(|value| value.as_array())
            {
                let ids: Vec<String> = list
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect();
                if !ids.is_empty() {
                    area_subscriptions.insert(cortical_idx, ids);
                }
            }
        }
        let npu = npu.lock().map_err(|err| {
            BduError::Internal(format!("Failed to lock NPU for modulators: {err}"))
        })?;
        npu.set_modulator_bindings(bindings);
        npu.set_modulator_area_subscriptions(area_subscriptions);
        // Both bindings and subscriptions are now current: restore and drop the baseline of
        // any parameter an area no longer subscribes to.
        npu.release_unused_modulator_baselines();
        npu.set_spike_train_areas(spike_train_areas);
        npu.set_homeostatic_leak_areas(homeostatic_leak_areas);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn register_stdp_mapping_for_rule(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        rule_obj: &serde_json::Map<String, serde_json::Value>,
        bidirectional_stdp: bool,
        synapse_psp: f32,
        synapse_type: feagi_npu_neural::SynapseType,
        synapse_delay_bursts: u8,
    ) -> BduResult<()> {
        if rule_obj.contains_key("plasticity_frozen") {
            tracing::info!(
                target: "feagi-bdu",
                "Mapping {} -> {}: ignoring `plasticity_frozen` in the rule; the learning freeze is brain-instance state (PUT /v1/cortical_mapping/plasticity_frozen)",
                src_area_id.as_base_64(),
                dst_area_id.as_base_64()
            );
        }
        let plasticity_window = rule_obj
            .get("plasticity_window")
            .and_then(Self::json_number_as_usize_for_stdp)
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "Missing plasticity_window in plastic mapping rule {} -> {}",
                    src_area_id, dst_area_id
                ))
            })?;
        let plasticity_constant = rule_obj
            .get("plasticity_constant")
            .and_then(Self::json_number_as_i64_for_stdp)
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "Missing plasticity_constant in plastic mapping rule {} -> {}",
                    src_area_id, dst_area_id
                ))
            })?;
        let ltp_i64 = rule_obj
            .get("ltp_multiplier")
            .and_then(Self::json_number_as_i64_for_stdp)
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "Missing ltp_multiplier in plastic mapping rule {} -> {}",
                    src_area_id, dst_area_id
                ))
            })?;
        let ltp_multiplier = i8::try_from(ltp_i64)
            .ok()
            .filter(|v| crate::mapping_rule_schema::LTP_MULTIPLIER.accepts_number(*v as f64))
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "ltp_multiplier must fit in i8 range {}..={} (got {}) on mapping {} -> {}",
                    i8::MIN,
                    i8::MAX,
                    ltp_i64,
                    src_area_id,
                    dst_area_id
                ))
            })?;
        let ltd_i64 = rule_obj
            .get("ltd_multiplier")
            .and_then(Self::json_number_as_i64_for_stdp)
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "Missing ltd_multiplier in plastic mapping rule {} -> {}",
                    src_area_id, dst_area_id
                ))
            })?;
        let ltd_multiplier = i8::try_from(ltd_i64)
            .ok()
            .filter(|v| crate::mapping_rule_schema::LTD_MULTIPLIER.accepts_number(*v as f64))
            .ok_or_else(|| {
                BduError::Internal(format!(
                    "ltd_multiplier must fit in i8 range {}..={} (got {}) on mapping {} -> {}",
                    i8::MIN,
                    i8::MAX,
                    ltd_i64,
                    src_area_id,
                    dst_area_id
                ))
            })?;

        // Resolve plasticity_mode with legacy fallback (auto-migrate strategy):
        //   - new genomes set `plasticity_mode: "off" | "stdp" | "rstdp"` directly;
        //   - legacy genomes only have `plasticity_flag: bool` -> Stdp / Off mapping.
        let plasticity_mode = match rule_obj.get("plasticity_mode").and_then(|v| v.as_str()) {
            Some(s) if s.eq_ignore_ascii_case("rstdp") || s.eq_ignore_ascii_case("r-stdp") => {
                feagi_npu_burst_engine::npu::PlasticityMode::RStdp
            }
            Some(s) if s.eq_ignore_ascii_case("stdp") => {
                feagi_npu_burst_engine::npu::PlasticityMode::Stdp
            }
            Some(s) if s.eq_ignore_ascii_case("off") => {
                feagi_npu_burst_engine::npu::PlasticityMode::Off
            }
            Some(other) => {
                return Err(BduError::Internal(format!(
                    "Unknown plasticity_mode '{}' in mapping rule {} -> {}",
                    other, src_area_id, dst_area_id
                )));
            }
            None => feagi_npu_burst_engine::npu::PlasticityMode::Stdp,
        };

        // R-STDP-only fields. Strings name cortical areas by 6-char base-64 ID; resolve via NPU.
        let eligibility_decay_bursts = rule_obj
            .get("eligibility_decay_bursts")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .unwrap_or(0);

        // Optional upper-bound clamp for plasticity weight commits. Absent / null means no
        // clamp (legacy unbounded behaviour). When provided, must be a strictly positive
        // f32 (finite or `+inf`); `NaN`, zero, and negatives are rejected so the runtime
        // never sees a malformed sentinel.
        let max_weight_provided = rule_obj.get("max_weight").is_some()
            && !rule_obj
                .get("max_weight")
                .map(|v| v.is_null())
                .unwrap_or(true);
        let max_weight: f32 = if max_weight_provided {
            let raw = rule_obj
                .get("max_weight")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| {
                    BduError::Internal(format!(
                        "max_weight must be a number on mapping {} -> {}",
                        src_area_id, dst_area_id
                    ))
                })?;
            if !crate::mapping_rule_schema::MAX_WEIGHT.accepts_number(raw) {
                return Err(BduError::Internal(format!(
                    "max_weight must be strictly positive (got {}) on mapping {} -> {}",
                    raw, src_area_id, dst_area_id
                )));
            }
            raw as f32
        } else {
            f32::INFINITY
        };

        // Optional f32 learning-rate scale on the end-of-burst weight commit: w += eta * R * e.
        // Omitted / null → 1.0. Must be finite, strictly positive, and not +inf.
        let plasticity_eta_provided = rule_obj.get("plasticity_eta").is_some()
            && !rule_obj
                .get("plasticity_eta")
                .map(|v| v.is_null())
                .unwrap_or(true);
        let plasticity_eta: f32 = if plasticity_eta_provided {
            let raw = rule_obj
                .get("plasticity_eta")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| {
                    BduError::Internal(format!(
                        "plasticity_eta must be a number on mapping {} -> {}",
                        src_area_id, dst_area_id
                    ))
                })?;
            if !crate::mapping_rule_schema::PLASTICITY_ETA.accepts_number(raw) {
                return Err(BduError::Internal(format!(
                    "plasticity_eta must be finite and strictly positive (got {}) on mapping {} -> {}",
                    raw, src_area_id, dst_area_id
                )));
            }
            raw as f32
        } else {
            1.0
        };

        let one_sided_firing = Self::parse_one_sided_firing(
            rule_obj,
            &src_area_id.to_string(),
            &dst_area_id.to_string(),
        )
        .map_err(BduError::Internal)?;

        // Validate R-STDP fields are absent when not in RStdp mode (catches genome typos early).
        if !matches!(
            plasticity_mode,
            feagi_npu_burst_engine::npu::PlasticityMode::RStdp
        ) && eligibility_decay_bursts != 0
        {
            return Err(BduError::Internal(format!(
                "eligibility_decay_bursts is only valid when plasticity_mode='rstdp' on mapping {} -> {}",
                src_area_id, dst_area_id
            )));
        }

        // `max_weight` is only meaningful when plasticity is active. Reject explicit values
        // on Off-mode mappings to surface genome typos early; an absent field silently
        // resolves to `f32::INFINITY` above and is fine.
        if matches!(
            plasticity_mode,
            feagi_npu_burst_engine::npu::PlasticityMode::Off
        ) && max_weight_provided
        {
            return Err(BduError::Internal(format!(
                "max_weight is only valid when plasticity_mode is 'stdp' or 'rstdp' (got off) on mapping {} -> {}",
                src_area_id, dst_area_id
            )));
        }

        if matches!(
            plasticity_mode,
            feagi_npu_burst_engine::npu::PlasticityMode::Off
        ) && plasticity_eta_provided
        {
            return Err(BduError::Internal(format!(
                "plasticity_eta is only valid when plasticity_mode is 'stdp' or 'rstdp' (got off) on mapping {} -> {}",
                src_area_id, dst_area_id
            )));
        }

        trace!(target: "feagi-bdu", "[LOCK-TRACE] create_neurons_for_area: attempting NPU lock");
        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
        trace!(target: "feagi-bdu", "[LOCK-TRACE] create_neurons_for_area: acquired NPU lock");

        // Off-mode mappings are skipped (no NPU registration, no fire-ledger tracking).
        if matches!(
            plasticity_mode,
            feagi_npu_burst_engine::npu::PlasticityMode::Off
        ) {
            return Ok(());
        }

        let params = feagi_npu_burst_engine::npu::StdpMappingParams {
            plasticity_window,
            plasticity_constant,
            ltp_multiplier,
            ltd_multiplier,
            bidirectional_stdp,
            associative_memory_mapping: rule_obj
                .get("morphology_id")
                .and_then(|value| value.as_str())
                == Some("associative_memory"),
            synapse_psp,
            synapse_type,
            synapse_delay_bursts,
            plasticity_mode,
            eligibility_decay_bursts,
            max_weight,
            plasticity_eta,
            one_sided_firing,
            modulation_group: {
                let ids = rule_modulator_ids(rule_obj);
                let group = npu_lock.allocate_modulation_group(&ids);
                if !ids.is_empty() && group == 0 {
                    return Err(BduError::Internal(format!(
                        "mapping {} -> {} lists modulators that are not synaptic instances",
                        src_area_id, dst_area_id
                    )));
                }
                group
            },
        };

        npu_lock
            .register_stdp_mapping(src_cortical_idx, dst_cortical_idx, params)
            .map_err(|e| {
                BduError::Internal(format!(
                    "Failed to register STDP mapping {} -> {}: {}",
                    src_area_id, dst_area_id, e
                ))
            })?;

        // FireLedger tracking: depth=plasticity_window on src+dst.
        let areas_to_track: Vec<(u32, usize)> = vec![
            (src_cortical_idx, plasticity_window),
            (dst_cortical_idx, plasticity_window),
        ];

        let existing_configs = npu_lock.get_all_fire_ledger_configs();
        for (area_idx, required_depth) in areas_to_track {
            let existing = existing_configs
                .iter()
                .find(|(idx, _)| *idx == area_idx)
                .map(|(_, w)| *w)
                .unwrap_or(0);
            let resolved = existing.max(required_depth);
            if resolved != existing {
                npu_lock
                    .configure_fire_ledger_window(area_idx, resolved)
                    .map_err(|e| {
                        BduError::Internal(format!(
                            "Failed to configure FireLedger window for area idx={} (requested={}): {}",
                            area_idx, resolved, e
                        ))
                    })?;
            }
        }

        Ok(())
    }

    /// Resolve synapse weight, PSP, type, and per-synapse delay (bursts) from a mapping rule.
    fn resolve_synapse_params_for_rule(
        &self,
        src_area_id: &CorticalID,
        rule: &serde_json::Value,
    ) -> BduResult<(f32, f32, feagi_npu_neural::SynapseType, u8)> {
        // Get source area to access PSP property
        let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!("Source area not found: {}", src_area_id))
        })?;

        // Extract weight from rule (`postSynapticCurrent_multiplier`) as full-precision float.
        let (weight, synapse_type) = {
            let parse_f64 = |v: &serde_json::Value| -> Option<f64> {
                if let Some(i) = v.as_i64() {
                    return Some(i as f64);
                }
                v.as_f64()
            };

            let mult: f64 = if let Some(obj) = rule.as_object() {
                obj.get("postSynapticCurrent_multiplier")
                    .and_then(parse_f64)
                    .unwrap_or(1.0)
            } else if let Some(arr) = rule.as_array() {
                arr.get(2).and_then(parse_f64).unwrap_or(1.0)
            } else {
                128.0
            };

            if mult < 0.0 {
                (mult.abs() as f32, feagi_npu_neural::SynapseType::Inhibitory)
            } else {
                (mult as f32, feagi_npu_neural::SynapseType::Excitatory)
            }
        };

        // PSP from source cortical area (float; stored as f32 on synapses)
        use crate::models::cortical_area::CorticalAreaExt;
        let psp_f32 = src_area.postsynaptic_current();

        let delay_bursts: u8 = if let Some(obj) = rule.as_object() {
            obj.get("synaptic_delay_bursts")
                .and_then(|v| v.as_u64())
                .map(|d| u8::try_from(d).unwrap_or(1))
                .unwrap_or(1)
        } else if let Some(arr) = rule.as_array() {
            arr.get(8)
                .and_then(|v| v.as_u64())
                .map(|d| u8::try_from(d).unwrap_or(1))
                .unwrap_or(1)
        } else {
            1
        };
        if delay_bursts < 1 {
            return Err(crate::types::BduError::Internal(format!(
                "synaptic_delay_bursts must be >= 1 (src area {})",
                src_area_id.as_base_64()
            )));
        }

        tracing::debug!(
            target: "feagi-bdu",
            "Resolved synapse params src={} weight={} psp={} type={:?} delay_bursts={}",
            src_area_id.as_base_64(),
            weight,
            psp_f32,
            synapse_type,
            delay_bursts
        );

        Ok((weight, psp_f32, synapse_type, delay_bursts))
    }

    /// Initial synapse weight synaptogenesis assigns for the stored mapping `src -> dst`.
    ///
    /// The weight is `abs(postSynapticCurrent_multiplier)` of the mapping rule (see
    /// `resolve_synapse_params_for_rule`). Plastic rules (`plasticity_flag`, or the
    /// `associative_memory` morphology) are the ones whose weights can drift, so they are
    /// used when present; otherwise every rule is considered.
    ///
    /// Returns `Ok(None)` when the source area has no rules for that destination. Errors with
    /// `InvalidMorphology` when the considered rules disagree on the initial weight (the
    /// synapses of the mapping cannot be told apart per rule).
    pub fn mapping_initial_weight(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> BduResult<Option<f32>> {
        let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!("Source area not found: {}", src_area_id))
        })?;
        let Some(mapping_dst) = src_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
        else {
            return Ok(None);
        };
        let Some(rules) = Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id) else {
            return Ok(None);
        };
        if rules.is_empty() {
            return Ok(None);
        }
        let is_plastic = |rule: &serde_json::Value| -> bool {
            rule.as_object().is_some_and(|obj| {
                obj.get("plasticity_flag")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    || obj.get("morphology_id").and_then(|v| v.as_str())
                        == Some("associative_memory")
            })
        };
        let plastic: Vec<&serde_json::Value> = rules.iter().filter(|r| is_plastic(r)).collect();
        let considered: Vec<&serde_json::Value> = if plastic.is_empty() {
            rules.iter().collect()
        } else {
            plastic
        };
        let mut weight: Option<f32> = None;
        for rule in considered {
            let (w, _psp, _ty, _delay) = self.resolve_synapse_params_for_rule(src_area_id, rule)?;
            match weight {
                None => weight = Some(w),
                Some(prev) if (prev - w).abs() > f32::EPSILON => {
                    return Err(crate::types::BduError::InvalidMorphology(format!(
                        "Mapping {} -> {} has rules with different initial weights ({} vs {}); \
                         weight reset is ambiguous",
                        src_area_id, dst_area_id, prev, w
                    )));
                }
                Some(_) => {}
            }
        }
        Ok(weight)
    }

    /// Cortical areas that have a stored, non-empty mapping into `dst_area_id`.
    pub fn incoming_mapping_sources(&self, dst_area_id: &CorticalID) -> Vec<CorticalID> {
        let mut out: Vec<CorticalID> = Vec::new();
        for (src_id, area) in &self.cortical_areas {
            let Some(mapping_dst) = area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            if Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id)
                .is_some_and(|rules| !rules.is_empty())
            {
                out.push(*src_id);
            }
        }
        out
    }

    /// Register the `sequential_memory` loop of a memory area with the NPU: the PSP, type and
    /// delay of the rule and its modulation group, which every episode link carries.
    fn register_sequential_loop_for_rule(
        &self,
        npu_arc: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        area_id: &CorticalID,
        area_idx: u32,
        rule: &serde_json::Value,
    ) -> BduResult<()> {
        let (weight, psp, synapse_type, delay_bursts) =
            self.resolve_synapse_params_for_rule(area_id, rule)?;
        let ids = rule.as_object().map(rule_modulator_ids).unwrap_or_default();
        let npu = npu_arc
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
        let modulation_group = npu.allocate_modulation_group(&ids);
        if !ids.is_empty() && modulation_group == 0 {
            warn!(
                target: "feagi-bdu",
                "sequential_memory on {} lists modulator ids {:?}, but none is a defined synaptic modulator; episode links run without modulation",
                area_id, ids
            );
        }
        npu.register_sequential_loop(
            area_idx,
            feagi_npu_burst_engine::SequentialLoopParams {
                weight,
                psp,
                synapse_type,
                delay_bursts,
                modulation_group,
            },
        );
        Ok(())
    }

    /// Register every memory area's `sequential_memory` loop from the stored mappings, push
    /// each area's `capture_max_bursts`, then re-stamp the loop's modulation group and PSP onto
    /// the episode links already in the NPU. Run after a connectome load: lite rows carry the
    /// edge flag but no modulation group, and a full load resets the NPU's loop table.
    /// Returns the number of links stamped.
    pub fn refresh_sequential_loops(&self) -> usize {
        let Some(npu_arc) = self.npu.clone() else {
            return 0;
        };
        let memory_ids: Vec<CorticalID> = self
            .cortical_areas
            .iter()
            .filter(|(_, area)| matches!(area.cortical_type, CorticalAreaType::Memory(_)))
            .map(|(id, _)| *id)
            .collect();
        for id in &memory_ids {
            self.sync_memory_associative_lif_params(id);
            let Some(&idx) = self.cortical_id_to_idx.get(id) else {
                continue;
            };
            let Some(rules) = self.get_mapping_rules(id, id) else {
                continue;
            };
            let loop_rule = rules.iter().find(|rule| {
                rule.as_object()
                    .and_then(|obj| obj.get("morphology_id"))
                    .and_then(|v| v.as_str())
                    == Some("sequential_memory")
            });
            if let Some(rule) = loop_rule {
                if let Err(e) = self.register_sequential_loop_for_rule(&npu_arc, id, idx, rule) {
                    warn!(
                        target: "feagi-bdu",
                        "Could not register the sequential_memory loop of {}: {}",
                        id, e
                    );
                }
            }
        }
        npu_arc
            .lock()
            .map(|npu| npu.restamp_sequential_links())
            .unwrap_or(0)
    }

    /// After a mapping of a memory area to itself changed: a present `sequential_memory` rule
    /// keeps its links (they are re-stamped from the rule); a mapping without one is the loop
    /// being deleted, so the loop registration and the episode links go.
    fn sync_sequential_loop_after_edit(
        &self,
        npu_arc: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        area_id: &CorticalID,
        area_idx: u32,
    ) {
        let has_loop = self
            .get_mapping_rules(area_id, area_id)
            .is_some_and(|rules| {
                rules.iter().any(|rule| {
                    rule.as_object()
                        .and_then(|obj| obj.get("morphology_id"))
                        .and_then(|v| v.as_str())
                        == Some("sequential_memory")
                })
            });
        let Ok(npu) = npu_arc.lock() else {
            return;
        };
        if has_loop {
            npu.restamp_sequential_links();
        } else if npu.unregister_sequential_loop(area_idx) {
            let removed = npu.remove_sequential_links(area_idx);
            info!(
                target: "feagi-bdu",
                "sequential_memory loop of {} deleted: {} episode link(s) removed",
                area_id, removed
            );
        } else {
            // No loop was registered, but links may remain from an earlier load.
            npu.remove_sequential_links(area_idx);
        }
    }

    /// Start a bulk synapse build: while the returned guard is alive, the mapping-application
    /// path ([`Self::apply_cortical_mapping`] and everything below it) skips its per-rule
    /// rebuild of the NPU synapse index (and the STDP mapping index rebuilt with it). The
    /// caller must call `NPU::rebuild_synapse_index()` once after the last mapping, before
    /// anything queries or propagates through the index.
    ///
    /// Safe because nothing in the mapping-application path reads the synapse index between
    /// rules: morphologies read neuron storage and area geometry, plastic-mapping registration
    /// scans synapse storage directly, and the modulation-group stamp uses the raw storage
    /// count. Dropping the guard (also on error or panic) restores immediate rebuilds.
    ///
    /// Only a full genome load should use this; single mappings (REST update, regeneration)
    /// keep rebuilding immediately.
    pub fn begin_bulk_synapse_build(&self) -> BulkSynapseBuildGuard {
        #[cfg(test)]
        if self.bulk_synapse_build_disabled_for_test {
            return BulkSynapseBuildGuard { flag: None };
        }
        self.bulk_synapse_build.store(true, Ordering::SeqCst);
        BulkSynapseBuildGuard {
            flag: Some(Arc::clone(&self.bulk_synapse_build)),
        }
    }

    /// Test switch: keep the old behaviour (rebuild after every rule) during a full load.
    #[cfg(test)]
    pub(crate) fn set_bulk_synapse_build_disabled_for_test(&mut self, disabled: bool) {
        self.bulk_synapse_build_disabled_for_test = disabled;
    }

    /// Test counter: synapse-index rebuilds done by the mapping-application path.
    #[cfg(test)]
    pub(crate) fn mapping_index_rebuilds_for_test(&self) -> usize {
        self.mapping_index_rebuilds.load(Ordering::Relaxed)
    }

    /// Rebuild the NPU synapse index after a morphology created synapses, unless a bulk
    /// synapse build is active (then the caller rebuilds once at the end).
    fn rebuild_synapse_index_unless_bulk(&self, npu: &mut feagi_npu_burst_engine::DynamicNPU) {
        if self.bulk_synapse_build.load(Ordering::SeqCst) {
            return;
        }
        #[cfg(test)]
        self.mapping_index_rebuilds.fetch_add(1, Ordering::Relaxed);
        npu.rebuild_synapse_index();
    }

    /// Apply cortical mapping for a specific area pair
    fn apply_cortical_mapping_for_pair(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> BduResult<usize> {
        // Clone the rules to avoid borrow checker issues.
        //
        // IMPORTANT: absence of mapping rules is a valid state (e.g. mapping deletion).
        // In that case, return Ok(0) rather than an error so API callers can treat
        // "deleted mapping" as success (and BV can update its cache/UI).
        let rules = {
            let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                crate::types::BduError::InvalidArea(format!(
                    "Source area not found: {}",
                    src_area_id
                ))
            })?;

            let Some(mapping_dst) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
            else {
                return Ok(0);
            };

            let Some(rules) = Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id)
            else {
                return Ok(0);
            };

            rules.clone()
        }; // Borrow ends here

        if rules.is_empty() {
            return Ok(0);
        }

        // Get indices for STDP handling
        let src_cortical_idx = *self.cortical_id_to_idx.get(src_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!("No index for {}", src_area_id))
        })?;
        let dst_cortical_idx = *self.cortical_id_to_idx.get(dst_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!("No index for {}", dst_area_id))
        })?;

        // Clone NPU Arc for STDP handling (Arc::clone is cheap - just increments ref count)
        let npu_arc = self
            .npu
            .as_ref()
            .ok_or_else(|| crate::types::BduError::Internal("NPU not connected".to_string()))?
            .clone();

        tracing::debug!(
            target: "feagi-bdu",
            "Applying {} mapping rule(s) for {} -> {}",
            rules.len(),
            src_area_id,
            dst_area_id
        );
        // Apply each morphology rule
        let mut total_synapses = 0;
        for rule in &rules {
            let morphology_id = if let Some(rule_obj) = rule.as_object() {
                rule_obj
                    .get("morphology_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string()
            } else if let Some(rule_arr) = rule.as_array() {
                rule_arr
                    .first()
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string()
            } else {
                "unknown".to_string()
            };

            let rule_keys: Vec<String> = rule
                .as_object()
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default();

            // Handle STDP/plasticity configuration if needed
            let mut plasticity_flag = rule
                .as_object()
                .and_then(|obj| obj.get("plasticity_flag"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if morphology_id == "associative_memory" {
                plasticity_flag = true;
            }
            if plasticity_flag {
                let Some(rule_obj) = rule.as_object() else {
                    return Err(crate::types::BduError::InvalidMorphology(
                        "Plasticity mapping rule must be an object format".to_string(),
                    ));
                };
                let (_weight, psp, synapse_type, delay_bursts) =
                    self.resolve_synapse_params_for_rule(src_area_id, rule)?;
                // Associative-memory mappings are directional.
                // Bidirectional behavior requires two explicit mappings (A->B and B->A).
                let bidirectional_stdp = false;
                if let Err(e) = Self::register_stdp_mapping_for_rule(
                    &npu_arc,
                    src_area_id,
                    dst_area_id,
                    src_cortical_idx,
                    dst_cortical_idx,
                    rule_obj,
                    bidirectional_stdp,
                    psp,
                    synapse_type,
                    delay_bursts,
                ) {
                    tracing::error!(
                        target: "feagi-bdu",
                        "STDP mapping registration failed for {} -> {} (morphology={}, keys={:?}): {}",
                        src_area_id,
                        dst_area_id,
                        morphology_id,
                        rule_keys,
                        e
                    );
                    return Err(e);
                }
            }

            // The loop of a memory area holds its episode links, created at runtime by
            // memory.capture; its rule is registered with the NPU even though it builds no
            // synapses (the modulation group is allocated here, not when links appear).
            if morphology_id == "sequential_memory" {
                self.register_sequential_loop_for_rule(
                    &npu_arc,
                    src_area_id,
                    src_cortical_idx,
                    rule,
                )?;
            }

            // Apply the morphology rule
            let synapse_count = match self.apply_single_morphology_rule(
                src_area_id,
                dst_area_id,
                rule,
            ) {
                Ok(count) => count,
                Err(e) => {
                    tracing::error!(
                        target: "feagi-bdu",
                        "Mapping rule application failed for {} -> {} (morphology={}, keys={:?}): {}",
                        src_area_id,
                        dst_area_id,
                        morphology_id,
                        rule_keys,
                        e
                    );
                    return Err(e);
                }
            };
            if let Some(rule_obj) = rule.as_object() {
                let ids = rule_modulator_ids(rule_obj);
                if !ids.is_empty() && synapse_count > 0 {
                    let npu_lock = npu_arc.lock().map_err(|_| {
                        crate::types::BduError::Internal(
                            "Failed to lock NPU to stamp modulation groups".to_string(),
                        )
                    })?;
                    let group = npu_lock.allocate_modulation_group(&ids);
                    if group == 0 {
                        tracing::warn!(
                            target: "feagi-bdu",
                            "Mapping {} -> {} lists modulator ids {:?}, but none is a defined synaptic modulator; the mapping runs without modulation",
                            src_area_id,
                            dst_area_id,
                            ids
                        );
                    }
                    let end = npu_lock.synapse_count();
                    let start = end.saturating_sub(synapse_count);
                    npu_lock.stamp_synapse_modulation_group(start, end, group);
                }
            }
            total_synapses += synapse_count;
            tracing::debug!(
                target: "feagi-bdu",
                "Rule {} created {} synapses for {} -> {}",
                morphology_id,
                synapse_count,
                src_area_id,
                dst_area_id
            );
        }

        Ok(total_synapses)
    }

    /// Apply a function-type morphology (projector, memory, block_to_block, etc.)
    ///
    /// This helper consolidates all function-type morphology logic in one place.
    /// Function-type morphologies are code-driven and require code changes to add new ones.
    ///
    /// # Arguments
    /// * `morphology_id` - The morphology ID string (e.g., "projector", "block_to_block")
    /// * `rule` - The morphology rule JSON value
    /// * `npu_arc` - Arc to the NPU (for batched operations)
    /// * `npu` - Locked NPU reference
    /// * `src_area_id`, `dst_area_id` - Source and destination area IDs
    /// * `src_idx`, `dst_idx` - Source and destination area indices
    /// * `weight`, `psp`, `synapse_attractivity` - Synapse parameters
    #[allow(clippy::too_many_arguments)]
    fn apply_function_morphology(
        &self,
        morphology_id: &str,
        rule: &serde_json::Value,
        npu_arc: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        npu: &mut feagi_npu_burst_engine::DynamicNPU,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        src_idx: u32,
        dst_idx: u32,
        weight: f32,
        psp: f32,
        synapse_attractivity: u8,
        synapse_type: feagi_npu_neural::SynapseType,
        delay_bursts: u8,
    ) -> BduResult<usize> {
        match morphology_id {
            "projector" | "transpose_xy" | "transpose_yz" | "transpose_xz" => {
                // Get dimensions from cortical areas (no neuron scanning!)
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;

                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                // Legacy-compatible transpose mappings from Python FEAGI:
                // projector_xy -> (y, x, z), projector_yz -> (x, z, y), projector_xz -> (z, y, x)
                let transpose = match morphology_id {
                    "transpose_xy" => Some((1, 0, 2)),
                    "transpose_yz" => Some((0, 2, 1)),
                    "transpose_xz" => Some((2, 1, 0)),
                    _ => None,
                };

                use crate::connectivity::core_morphologies::apply_projector_morphology_with_dimensions;
                let count = apply_projector_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    src_dimensions,
                    dst_dimensions,
                    transpose,
                    None, // project_last_layer_of
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    0,
                    delay_bursts,
                )?;
                // Ensure the propagation engine sees the newly created synapses immediately
                self.rebuild_synapse_index_unless_bulk(npu);
                Ok(count as usize)
            }
            "centered_projector" => {
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;

                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count = crate::connectivity::core_morphologies::apply_centered_projector_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    src_dimensions,
                    dst_dimensions,
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    delay_bursts,
                )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "episodic_memory" | "classifier_sample" | "classifier_class" => {
                // Episodic encode: no physical synapses. Classifier sample and class
                // rules are the same encode, selected by which memory they target.
                use tracing::trace;
                trace!(
                    target: "feagi-bdu",
                    "Episodic encode morphology: {} -> {} (no physical synapses, plasticity-driven)",
                    src_idx, dst_idx
                );
                Ok(0)
            }
            "episodic_scan" => {
                use tracing::trace;
                trace!(
                    target: "feagi-bdu",
                    "Episodic scan morphology: {} -> {} (no physical synapses, plasticity-driven)",
                    src_idx, dst_idx
                );
                Ok(0)
            }
            "memory_replay" => {
                // Replay mapping: semantic only, no physical synapses
                use tracing::trace;
                trace!(
                    target: "feagi-bdu",
                    "Memory replay morphology: {} -> {} (no physical synapses)",
                    src_idx, dst_idx
                );
                Ok(0)
            }
            "sequential_memory" => {
                // Episode-link loop of one memory area: it holds links created at runtime by
                // memory.capture, never at mapping time, so no synapses are created here. The
                // rule's PSP, type and delay are read by the caller like for any other mapping.
                use tracing::trace;
                trace!(
                    target: "feagi-bdu",
                    "Sequential memory morphology: {} -> {} (no synapses at mapping time)",
                    src_idx, dst_idx
                );
                Ok(0)
            }
            "associative_memory" => {
                // Associative memory (bi-directional STDP) mapping:
                // If both ends are memory areas, create synapses between LIF twins to enable associations.
                // Otherwise, no initial synapses are created (STDP will update existing synapses).
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;

                if matches!(src_area.cortical_type, CorticalAreaType::Memory(_))
                    && matches!(dst_area.cortical_type, CorticalAreaType::Memory(_))
                {
                    let src_dimensions = (
                        src_area.dimensions.width as usize,
                        src_area.dimensions.height as usize,
                        src_area.dimensions.depth as usize,
                    );
                    let dst_dimensions = (
                        dst_area.dimensions.width as usize,
                        dst_area.dimensions.height as usize,
                        dst_area.dimensions.depth as usize,
                    );
                    use crate::connectivity::core_morphologies::apply_projector_morphology_with_dimensions;
                    let count = apply_projector_morphology_with_dimensions(
                        npu,
                        src_idx,
                        dst_idx,
                        src_dimensions,
                        dst_dimensions,
                        None,
                        None,
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                        delay_bursts,
                    )?;
                    self.rebuild_synapse_index_unless_bulk(npu);
                    Ok(count as usize)
                } else {
                    Ok(0)
                }
            }
            "block_to_block" => {
                tracing::warn!(
                    target: "feagi-bdu",
                    "🔍 DEBUG apply_function_morphology: block_to_block case reached with src_idx={}, dst_idx={}",
                    src_idx, dst_idx
                );
                // Get dimensions from cortical areas (no neuron scanning!)
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;

                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                // Extract scalar from rule (morphology_scalar)
                let scalar = if let Some(obj) = rule.as_object() {
                    // Object format: get from morphology_scalar array
                    if let Some(scalar_arr) =
                        obj.get("morphology_scalar").and_then(|v| v.as_array())
                    {
                        // Use first element as scalar (or default to 1)
                        scalar_arr.first().and_then(|v| v.as_i64()).unwrap_or(1) as u32
                    } else {
                        1 // @architecture:acceptable - default scalar
                    }
                } else if let Some(arr) = rule.as_array() {
                    // Array format: [morphology_id, scalar, multiplier, ...]
                    arr.get(1).and_then(|v| v.as_i64()).unwrap_or(1) as u32
                } else {
                    1 // @architecture:acceptable - default scalar
                };

                // CRITICAL: Do NOT call get_neurons_in_cortical_area to check neuron count!
                // Use dimensions to estimate: if area is large, use batched version
                let estimated_neurons = src_dimensions.0 * src_dimensions.1 * src_dimensions.2;
                let count = if estimated_neurons > 100_000 {
                    // Release lock and use batched version
                    let _ = npu;

                    crate::connectivity::synaptogenesis::apply_block_connection_morphology_batched(
                        npu_arc,
                        src_idx,
                        dst_idx,
                        src_dimensions,
                        dst_dimensions,
                        scalar, // scaling_factor
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        delay_bursts,
                    )? as usize
                } else {
                    // Small area: use regular version (faster for small counts)
                    tracing::warn!(
                        target: "feagi-bdu",
                        "🔍 DEBUG connectome_manager: Calling apply_block_connection_morphology with src_idx={}, dst_idx={}, src_dim={:?}, dst_dim={:?}",
                        src_idx, dst_idx, src_dimensions, dst_dimensions
                    );
                    let count =
                        crate::connectivity::synaptogenesis::apply_block_connection_morphology(
                            npu,
                            src_idx,
                            dst_idx,
                            src_dimensions,
                            dst_dimensions,
                            scalar, // scaling_factor
                            weight,
                            psp,
                            synapse_attractivity,
                            synapse_type,
                            delay_bursts,
                        )? as usize;
                    tracing::warn!(
                        target: "feagi-bdu",
                        "🔍 DEBUG connectome_manager: apply_block_connection_morphology returned count={}",
                        count
                    );
                    // Rebuild synapse index while we still have the lock
                    if count > 0 {
                        self.rebuild_synapse_index_unless_bulk(npu);
                    }
                    count
                };

                // Ensure the propagation engine sees the newly created synapses immediately (batched version only)
                if count > 0 && estimated_neurons > 100_000 {
                    let mut npu_lock = npu_arc.lock().unwrap();
                    self.rebuild_synapse_index_unless_bulk(&mut npu_lock);
                }

                Ok(count)
            }
            "bitmask_encoder_x" | "bitmask_encoder_y" | "bitmask_encoder_z"
            | "bitmask_decoder_x" | "bitmask_decoder_y" | "bitmask_decoder_z" => {
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;

                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let (axis, mode) = match morphology_id {
                    "bitmask_encoder_x" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::X,
                        crate::connectivity::core_morphologies::BitmaskMode::Encoder,
                    ),
                    "bitmask_encoder_y" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::Y,
                        crate::connectivity::core_morphologies::BitmaskMode::Encoder,
                    ),
                    "bitmask_encoder_z" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::Z,
                        crate::connectivity::core_morphologies::BitmaskMode::Encoder,
                    ),
                    "bitmask_decoder_x" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::X,
                        crate::connectivity::core_morphologies::BitmaskMode::Decoder,
                    ),
                    "bitmask_decoder_y" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::Y,
                        crate::connectivity::core_morphologies::BitmaskMode::Decoder,
                    ),
                    "bitmask_decoder_z" => (
                        crate::connectivity::core_morphologies::BitmaskAxis::Z,
                        crate::connectivity::core_morphologies::BitmaskMode::Decoder,
                    ),
                    _ => unreachable!("matched bitmask morphology above"),
                };

                let count =
                    crate::connectivity::core_morphologies::apply_bitmask_morphology_with_dimensions(
                        npu,
                        src_idx,
                        dst_idx,
                        src_dimensions,
                        dst_dimensions,
                        axis,
                        mode,
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        delay_bursts,
                    )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "sweeper" => {
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count =
                    crate::connectivity::core_morphologies::apply_sweeper_morphology_with_dimensions(
                        npu,
                        src_idx,
                        dst_idx,
                        dst_dimensions,
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        delay_bursts,
                    )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "last_to_first" => {
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;
                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count = crate::connectivity::core_morphologies::apply_last_to_first_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    src_dimensions,
                    dst_dimensions,
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    delay_bursts,
                )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "first_to_last" => {
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;
                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count = crate::connectivity::core_morphologies::apply_first_to_last_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    src_dimensions,
                    dst_dimensions,
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    delay_bursts,
                )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "rotator_z" => {
                let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Source area not found: {}",
                        src_area_id
                    ))
                })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;
                let src_dimensions = (
                    src_area.dimensions.width as usize,
                    src_area.dimensions.height as usize,
                    src_area.dimensions.depth as usize,
                );
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count = crate::connectivity::core_morphologies::apply_rotator_z_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    src_dimensions,
                    dst_dimensions,
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    delay_bursts,
                )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            "randomizer" => {
                // The draw is seeded by the rule itself (not by area ids), so a rule without a
                // seed cannot be built: genome load and rule creation or update give it one.
                let seed = rule
                    .as_object()
                    .and_then(feagi_evolutionary::rule_seed)
                    .ok_or_else(|| {
                        crate::types::BduError::InvalidMorphology(format!(
                            "randomizer rule {} -> {} has no `seed` (dict-format rule with an \
                             unsigned integer `seed` required)",
                            src_area_id, dst_area_id
                        ))
                    })?;
                let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                    crate::types::BduError::InvalidArea(format!(
                        "Destination area not found: {}",
                        dst_area_id
                    ))
                })?;
                let dst_dimensions = (
                    dst_area.dimensions.width as usize,
                    dst_area.dimensions.height as usize,
                    dst_area.dimensions.depth as usize,
                );

                let count = crate::connectivity::core_morphologies::apply_randomizer_morphology_with_dimensions(
                    npu,
                    src_idx,
                    dst_idx,
                    dst_dimensions,
                    seed,
                    weight,
                    psp,
                    synapse_attractivity,
                    synapse_type,
                    delay_bursts,
                )?;
                if count > 0 {
                    self.rebuild_synapse_index_unless_bulk(npu);
                }
                Ok(count as usize)
            }
            _ => {
                // Other function morphologies not yet implemented
                // NOTE: To add a new function-type morphology, add a case here
                use tracing::debug;
                debug!(target: "feagi-bdu", "Function morphology {} not yet implemented", morphology_id);
                Ok(0)
            }
        }
    }

    /// Apply a single morphology rule
    fn apply_single_morphology_rule(
        &mut self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
        rule: &serde_json::Value,
    ) -> BduResult<usize> {
        // Extract morphology_id from rule (array or dict format)
        let morphology_id = if let Some(arr) = rule.as_array() {
            arr.first().and_then(|v| v.as_str()).unwrap_or("")
        } else if let Some(obj) = rule.as_object() {
            obj.get("morphology_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
        } else {
            return Ok(0);
        };

        if morphology_id.is_empty() {
            return Ok(0);
        }

        // Classifier sample and class are episodic encodes, not catalog morphologies.
        if morphology_id == feagi_structures::genomic::classifiers::CLASSIFIER_SAMPLE_MORPHOLOGY
            || morphology_id == feagi_structures::genomic::classifiers::CLASSIFIER_CLASS_MORPHOLOGY
        {
            return Ok(0);
        }

        // Get morphology from registry
        let morphology = self.morphology_registry.get(morphology_id).ok_or_else(|| {
            crate::types::BduError::InvalidMorphology(format!(
                "Morphology not found: {}",
                morphology_id
            ))
        })?;

        // Convert area IDs to cortical indices (required by NPU functions)
        let src_idx = self.cortical_id_to_idx.get(src_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!(
                "Source area ID not found: {}",
                src_area_id
            ))
        })?;
        let dst_idx = self.cortical_id_to_idx.get(dst_area_id).ok_or_else(|| {
            crate::types::BduError::InvalidArea(format!(
                "Destination area ID not found: {}",
                dst_area_id
            ))
        })?;

        // Apply morphology based on type
        if let Some(ref npu_arc) = self.npu {
            let lock_start = std::time::Instant::now();
            let mut npu = npu_arc.lock().unwrap();
            let lock_wait = lock_start.elapsed();
            tracing::debug!(
                target: "feagi-bdu",
                "[NPU-LOCK] synaptogenesis lock wait {:.2}ms for {} -> {} (morphology={})",
                lock_wait.as_secs_f64() * 1000.0,
                src_area_id,
                dst_area_id,
                morphology_id
            );

            let (weight, psp, synapse_type, delay_bursts) =
                self.resolve_synapse_params_for_rule(src_area_id, rule)?;

            // Extract synapse_attractivity from rule (probability 0-100)
            let synapse_attractivity = if let Some(obj) = rule.as_object() {
                obj.get("synapse_attractivity")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as u8
            } else {
                100 // @architecture:acceptable - default to always create when not specified
            };

            match morphology.morphology_type {
                feagi_evolutionary::MorphologyType::Functions => {
                    tracing::debug!(
                        target: "feagi-bdu",
                        "apply_single_morphology_rule: Functions type, morphology_id={}, calling apply_function_morphology",
                        morphology_id
                    );
                    // Function-based morphologies (projector, memory, block_to_block, etc.)
                    // Delegate to helper function to consolidate all function-type logic
                    self.apply_function_morphology(
                        morphology_id,
                        rule,
                        npu_arc,
                        &mut npu,
                        src_area_id,
                        dst_area_id,
                        *src_idx,
                        *dst_idx,
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        delay_bursts,
                    )
                }
                feagi_evolutionary::MorphologyType::Vectors => {
                    use crate::connectivity::synaptogenesis::apply_vectors_morphology_with_dimensions;

                    // Get dimensions from cortical areas (no neuron scanning!)
                    let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                        crate::types::BduError::InvalidArea(format!(
                            "Destination area not found: {}",
                            dst_area_id
                        ))
                    })?;

                    let dst_dimensions = (
                        dst_area.dimensions.width as usize,
                        dst_area.dimensions.height as usize,
                        dst_area.dimensions.depth as usize,
                    );

                    if let feagi_evolutionary::MorphologyParameters::Vectors { ref vectors } =
                        morphology.parameters
                    {
                        // Convert Vec<[i32; 3]> to Vec<(i32, i32, i32)>
                        let vectors_tuples: Vec<(i32, i32, i32)> =
                            vectors.iter().map(|v| (v[0], v[1], v[2])).collect();

                        let count = apply_vectors_morphology_with_dimensions(
                            &mut npu,
                            *src_idx,
                            *dst_idx,
                            vectors_tuples,
                            dst_dimensions,
                            weight,               // From rule, not hardcoded
                            psp,                  // PSP from source area, NOT hardcoded!
                            synapse_attractivity, // From rule, not hardcoded
                            synapse_type,
                            delay_bursts,
                        )?;
                        // Ensure the propagation engine sees the newly created synapses immediately,
                        // and avoid a second outer NPU mutex acquisition later in the mapping update path.
                        self.rebuild_synapse_index_unless_bulk(&mut npu);
                        Ok(count as usize)
                    } else {
                        Ok(0)
                    }
                }
                feagi_evolutionary::MorphologyType::Patterns => {
                    use crate::connectivity::core_morphologies::apply_patterns_morphology;
                    use crate::connectivity::rules::patterns::{
                        Pattern3D, PatternElement as RulePatternElement,
                    };
                    use feagi_evolutionary::PatternElement as EvoPatternElement;

                    let feagi_evolutionary::MorphologyParameters::Patterns { ref patterns } =
                        morphology.parameters
                    else {
                        return Ok(0);
                    };

                    let convert_element =
                        |element: &EvoPatternElement|
                         -> crate::types::BduResult<RulePatternElement> {
                            match element {
                                EvoPatternElement::Value(value) => {
                                    if *value < 0 {
                                        return Err(crate::types::BduError::InvalidMorphology(
                                            format!(
                                                "Pattern morphology {} contains negative voxel coordinate {}",
                                                morphology_id, value
                                            ),
                                        ));
                                    }
                                    Ok(RulePatternElement::Exact(*value))
                                }
                                EvoPatternElement::Wildcard => Ok(RulePatternElement::Wildcard),
                                EvoPatternElement::Skip => Ok(RulePatternElement::Skip),
                                EvoPatternElement::Exclude => Ok(RulePatternElement::Exclude),
                                EvoPatternElement::DirectionPositive => {
                                    Ok(RulePatternElement::DirectionExclusive(
                                        crate::connectivity::rules::patterns::Direction::Positive,
                                    ))
                                }
                                EvoPatternElement::DirectionNegative => {
                                    Ok(RulePatternElement::DirectionExclusive(
                                        crate::connectivity::rules::patterns::Direction::Negative,
                                    ))
                                }
                                EvoPatternElement::DirectionPositiveInclusive => {
                                    Ok(RulePatternElement::DirectionInclusive(
                                        crate::connectivity::rules::patterns::Direction::Positive,
                                    ))
                                }
                                EvoPatternElement::DirectionNegativeInclusive => {
                                    Ok(RulePatternElement::DirectionInclusive(
                                        crate::connectivity::rules::patterns::Direction::Negative,
                                    ))
                                }
                                EvoPatternElement::Offset(off) => {
                                    Ok(RulePatternElement::Offset(*off))
                                }
                                EvoPatternElement::Range(lo, hi) => {
                                    Ok(RulePatternElement::Range(*lo, *hi))
                                }
                                EvoPatternElement::AbsoluteRange(lo, hi) => {
                                    Ok(RulePatternElement::AbsoluteRange(*lo, *hi))
                                }
                            }
                        };

                    let mut converted_patterns = Vec::with_capacity(patterns.len());
                    for pattern_pair in patterns {
                        if pattern_pair.len() != 2 {
                            return Err(crate::types::BduError::InvalidMorphology(format!(
                                "Pattern morphology {} must contain [src, dst] pairs",
                                morphology_id
                            )));
                        }

                        let src_pattern = &pattern_pair[0];
                        let dst_pattern = &pattern_pair[1];

                        if src_pattern.len() != 3 || dst_pattern.len() != 3 {
                            return Err(crate::types::BduError::InvalidMorphology(format!(
                                "Pattern morphology {} requires 3-axis patterns",
                                morphology_id
                            )));
                        }

                        let src: Pattern3D = (
                            convert_element(&src_pattern[0])?,
                            convert_element(&src_pattern[1])?,
                            convert_element(&src_pattern[2])?,
                        );
                        let dst: Pattern3D = (
                            convert_element(&dst_pattern[0])?,
                            convert_element(&dst_pattern[1])?,
                            convert_element(&dst_pattern[2])?,
                        );

                        converted_patterns.push((src, dst));
                    }

                    let count = apply_patterns_morphology(
                        &mut npu,
                        *src_idx,
                        *dst_idx,
                        converted_patterns,
                        weight,
                        psp,
                        synapse_attractivity,
                        synapse_type,
                        delay_bursts,
                    )?;
                    if count > 0 {
                        self.rebuild_synapse_index_unless_bulk(&mut npu);
                    }
                    Ok(count as usize)
                }
                feagi_evolutionary::MorphologyType::Composite => {
                    let feagi_evolutionary::MorphologyParameters::Composite { .. } =
                        morphology.parameters
                    else {
                        return Ok(0);
                    };

                    if morphology_id != "tile" {
                        use tracing::debug;
                        debug!(
                            target: "feagi-bdu",
                            "Composite morphology {} not yet implemented",
                            morphology_id
                        );
                        return Ok(0);
                    }

                    let src_area = self.cortical_areas.get(src_area_id).ok_or_else(|| {
                        crate::types::BduError::InvalidArea(format!(
                            "Source area not found: {}",
                            src_area_id
                        ))
                    })?;
                    let dst_area = self.cortical_areas.get(dst_area_id).ok_or_else(|| {
                        crate::types::BduError::InvalidArea(format!(
                            "Destination area not found: {}",
                            dst_area_id
                        ))
                    })?;
                    let src_dimensions = (
                        src_area.dimensions.width as usize,
                        src_area.dimensions.height as usize,
                        src_area.dimensions.depth as usize,
                    );
                    let dst_dimensions = (
                        dst_area.dimensions.width as usize,
                        dst_area.dimensions.height as usize,
                        dst_area.dimensions.depth as usize,
                    );

                    let count =
                        crate::connectivity::core_morphologies::apply_tile_morphology_with_dimensions(
                            &mut npu,
                            *src_idx,
                            *dst_idx,
                            src_dimensions,
                            dst_dimensions,
                            weight,
                            psp,
                            synapse_attractivity,
                            synapse_type,
                            delay_bursts,
                        )?;
                    if count > 0 {
                        self.rebuild_synapse_index_unless_bulk(&mut npu);
                    }
                    Ok(count as usize)
                }
            }
        } else {
            Ok(0) // NPU not available
        }
    }

    // ======================================================================
    // NPU Integration
    // ======================================================================

    /// Set the NPU reference for neuron/synapse queries
    ///
    /// This should be called once during FEAGI initialization after the NPU is created.
    ///
    /// # Arguments
    ///
    /// * `npu` - Arc to the Rust NPU (wrapped in TracingMutex for automatic lock tracing)
    ///
    pub fn set_npu(
        &mut self,
        npu: Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
    ) {
        self.npu = Some(Arc::clone(&npu));
        info!(target: "feagi-bdu","🔗 ConnectomeManager: NPU reference set");

        // CRITICAL: Update State Manager with capacity values (from config, never changes)
        // This ensures health check endpoint can read capacity without acquiring NPU lock
        #[cfg(not(feature = "wasm"))]
        {
            use feagi_state_manager::StateManager;
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            // Capacity comes from config (set at initialization, never changes)
            core_state.set_neuron_capacity(self.config.max_neurons as u32);
            core_state.set_synapse_capacity(self.config.max_synapses as u32);
            info!(
                target: "feagi-bdu",
                "📊 Updated State Manager with capacity: {} neurons, {} synapses",
                self.config.max_neurons, self.config.max_synapses
            );
        }

        // CRITICAL: Backfill cortical area registrations into NPU.
        //
        // Cortical areas can be created/loaded before the NPU is attached (startup ordering).
        // Those areas won't be registered via `add_cortical_area()` (it registers only if NPU is present),
        // which causes visualization encoding to fall back to "area_{idx}" and subsequently drop the area
        // (base64 decode fails), making BV appear to "miss" firing activity for that cortical area.
        match self.sync_cortical_ids_to_npu() {
            Ok(existing_area_count) => {
                if existing_area_count > 0 {
                    info!(
                        target: "feagi-bdu",
                        "Backfilled {} cortical area registrations into NPU",
                        existing_area_count
                    );
                }
            }
            Err(e) => {
                warn!(
                    target: "feagi-bdu",
                    "Failed to lock NPU for cortical area backfill registration: {}",
                    e
                );
            }
        }

        // Initialize cached stats immediately
        self.update_all_cached_stats();
        info!(target: "feagi-bdu","📊 Initialized cached stats: {} neurons, {} synapses",
            self.get_neuron_count(), self.get_synapse_count());
    }

    /// Register a cortical area in the NPU and count any neuron the NPU creates for it.
    ///
    /// `register_cortical_area` creates the single neuron of each core area (indexes 0..=6)
    /// itself, directly in NPU storage, so no add/subtract bookkeeping sees it. Every
    /// registration goes through here so that the neuron total, the cached count and the
    /// StateManager totals that health reads include those neurons. Re-registration of an
    /// area that already has its neuron creates nothing and changes no count.
    fn register_area_in_npu(
        &self,
        npu: &mut feagi_npu_burst_engine::DynamicNPU,
        cortical_idx: u32,
        cortical_id: &CorticalID,
    ) {
        let before = npu.get_neuron_count();
        npu.register_cortical_area(cortical_idx, cortical_id.as_base_64());
        let created = npu.get_neuron_count().saturating_sub(before);
        if created > 0 {
            self.cached_neuron_count
                .fetch_add(created, Ordering::Relaxed);
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.add_neuron_count(created as u32);
            core_state.add_regular_neuron_count(created as u32);
        }
    }

    /// Write every connectome cortical ID into the NPU name map.
    ///
    /// Sensory injection looks up areas in that map. An area that exists only
    /// in the connectome is invisible to injection.
    pub fn sync_cortical_ids_to_npu(&self) -> BduResult<usize> {
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;
        let mut npu_lock = npu.lock().map_err(|e| {
            BduError::Internal(format!("Failed to lock NPU for cortical ID sync: {}", e))
        })?;
        let count = self.cortical_id_to_idx.len();
        // Ascending index: core area `n` must register before `n + 1` to own neuron `n`.
        let mut entries: Vec<(&CorticalID, &u32)> = self.cortical_id_to_idx.iter().collect();
        entries.sort_by_key(|(_, cortical_idx)| **cortical_idx);
        for (cortical_id, cortical_idx) in entries {
            self.register_area_in_npu(&mut npu_lock, *cortical_idx, cortical_id);
        }
        Ok(count)
    }

    /// Check if NPU is connected
    pub fn has_npu(&self) -> bool {
        self.npu.is_some()
    }

    /// Get NPU reference (read-only access for queries)
    ///
    /// # Returns
    ///
    /// * `Option<&Arc<Mutex<RustNPU>>>` - Reference to NPU if connected
    ///
    pub fn get_npu(
        &self,
    ) -> Option<&Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>>
    {
        self.npu.as_ref()
    }

    /// Rebuild the rate-modulated leak homeostat from the live cortical areas.
    ///
    /// Clears the NPU registry, then registers every area whose properties carry an enabled
    /// `rate_modulated_leak` (neuron indices from the NPU, base leak from the area). Used after a
    /// full connectome snapshot apply, which replaces neuron storage and so invalidates the
    /// registry's neuron indices. Returns the number of areas registered.
    pub fn reregister_rate_modulated_leak_for_all_areas(&self) -> usize {
        use crate::models::CorticalAreaExt;
        let Some(npu) = &self.npu else {
            return 0;
        };
        let Ok(mut npu_lock) = npu.lock() else {
            return 0;
        };
        npu_lock.clear_rate_modulated_leak();
        let mut homeostatic_areas = ahash::AHashSet::new();
        for area in self.cortical_areas.values() {
            let Some(value) = area.properties.get("rate_modulated_leak") else {
                continue;
            };
            let idxs: Vec<usize> = npu_lock
                .get_neurons_in_cortical_area(area.cortical_idx)
                .into_iter()
                .map(|id| id as usize)
                .collect();
            npu_lock.sync_rate_modulated_leak_from_cortical_property(
                area.cortical_idx,
                value,
                area.leak_coefficient(),
                idxs,
            );
            if npu_lock.is_homeostatic_leak_area(area.cortical_idx) {
                homeostatic_areas.insert(area.cortical_idx);
            }
        }
        let count = homeostatic_areas.len();
        npu_lock.set_homeostatic_leak_areas(homeostatic_areas);
        count
    }

    /// Bulk per-neuron runtime state for one cortical area (dense neurons only).
    /// `None` when there is no NPU.
    pub fn neuron_state_columns(
        &self,
        cortical_idx: u32,
        fields: &[feagi_npu_burst_engine::NeuronStateField],
    ) -> Option<feagi_npu_burst_engine::NeuronStateColumns> {
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;
        Some(npu_lock.read_neuron_state_columns(cortical_idx, fields))
    }

    /// Re-register NPU runtime that `apply_connectome_snapshot` clears.
    ///
    /// Neurons, synapses, and LTM rows are restored from the snapshot. Twin routes,
    /// STDP mapping parameters, and memory-area fire-ledger *windows* come from the
    /// live genome/manager. Fire-ledger *contents* are not restored.
    pub fn rebind_npu_runtime_after_connectome_apply(&mut self) -> BduResult<()> {
        #[cfg(feature = "plasticity")]
        if let Some(executor) = self.plasticity_executor.as_ref() {
            executor
                .lock()
                .map_err(|_| {
                    BduError::Internal(
                        "Failed to lock PlasticityExecutor for registration reset".to_string(),
                    )
                })?
                .clear_memory_area_registrations()
                .map_err(BduError::Internal)?;
        }
        self.refresh_all_upstream_cortical_areas_from_mappings();
        self.rebuild_memory_twin_mappings()?;
        self.rebind_stdp_mappings_to_npu()?;
        #[cfg(feature = "plasticity")]
        self.reregister_memory_areas_with_plasticity()?;
        Ok(())
    }

    /// Rebuild `upstream_cortical_areas` for every area from live mapping rules.
    ///
    /// Connectome import copies `cortical_mapping_dst` but not the derived
    /// upstream index. Plasticity registration and STDP both read that index.
    /// Fire-ledger *contents* are not restored; only the watch list is.
    pub fn refresh_all_upstream_cortical_areas_from_mappings(&mut self) {
        let area_ids: Vec<CorticalID> = self.cortical_areas.keys().copied().collect();
        for area_id in area_ids {
            self.refresh_upstream_cortical_areas_from_mappings(&area_id);
        }
    }

    /// Move Custom and Memory areas that sit in root, or in no region, into one
    /// generated non-root region named [`RECOVERED_AREAS_REGION_NAME`].
    ///
    /// Root is reserved for core, IPU, OPU, and modulator areas, but a genome or
    /// connectome can list others there. Both entry points that rebuild memory
    /// twins (genome load and connectome import) call this first, so twins then
    /// place normally. The region is created only when a stray exists and is
    /// reused when already present. Generated twins are skipped: twin placement
    /// owns them. Returns the number of areas moved.
    pub(crate) fn relocate_stray_custom_memory_areas(&mut self) -> BduResult<usize> {
        let Some(root_id) = self.get_root_region_id() else {
            return Ok(0);
        };
        let mut from_root: Vec<CorticalID> = Vec::new();
        let mut from_none: Vec<CorticalID> = Vec::new();
        for (area_id, area) in &self.cortical_areas {
            if Self::area_may_join_root(area) || area.properties.contains_key("memory_twin_for") {
                continue;
            }
            match self.get_parent_region_id_for_area(area_id) {
                Some(region) if region == root_id => from_root.push(*area_id),
                Some(_) => {}
                None => from_none.push(*area_id),
            }
        }
        if from_root.is_empty() && from_none.is_empty() {
            return Ok(0);
        }
        from_root.sort_by_key(|id| id.as_base_64());
        from_none.sort_by_key(|id| id.as_base_64());

        let existing = self
            .brain_regions
            .get_all_region_ids()
            .into_iter()
            .find(|id| {
                id.as_str() != root_id.as_str()
                    && self
                        .brain_regions
                        .get_region(id)
                        .is_some_and(|region| region.name == RECOVERED_AREAS_REGION_NAME)
            })
            .cloned();
        let target_id = match existing {
            Some(id) => id,
            None => {
                let region = BrainRegion::new(
                    feagi_structures::genomic::brain_regions::RegionID::new(),
                    RECOVERED_AREAS_REGION_NAME.to_string(),
                    feagi_structures::genomic::RegionType::Undefined,
                )
                .map_err(|e| BduError::InvalidArea(e.to_string()))?;
                let id = region.region_id.to_string();
                self.add_brain_region(region, Some(root_id.clone()))?;
                id
            }
        };

        for area_id in from_root.iter().chain(from_none.iter()) {
            if let Some(root) = self.get_brain_region_mut(&root_id) {
                root.remove_area(area_id);
            }
            if let Some(region) = self.get_brain_region_mut(&target_id) {
                region.add_area(*area_id);
            }
            if let Some(area) = self.cortical_areas.get_mut(area_id) {
                area.properties
                    .insert("parent_region_id".to_string(), serde_json::json!(target_id));
            }
        }
        self.refresh_brain_regions_hash();
        if !from_root.is_empty() {
            info!(
                target: "feagi-bdu",
                "Moved {} Custom/Memory areas from root into region '{}' (root is reserved for core, IPU, OPU and modulator areas).",
                from_root.len(),
                RECOVERED_AREAS_REGION_NAME
            );
        }
        if !from_none.is_empty() {
            info!(
                target: "feagi-bdu",
                "Placed {} Custom/Memory areas that had no region into region '{}'.",
                from_none.len(),
                RECOVERED_AREAS_REGION_NAME
            );
        }
        Ok(from_root.len() + from_none.len())
    }

    /// Rebuild `memory_twin_areas` from existing twins and episodic mappings.
    ///
    /// Connectome import copies twin cortical areas and the memory-to-twin rule but
    /// often omits the reverse index on the memory area. NPU rebind, twin
    /// diagnostics, and replay injection all key off that index, so recall cannot
    /// target the saved twin neurons until it is restored.
    ///
    /// Existing twins are re-indexed in place. Synapses are not regenerated when
    /// an episodic memory-to-twin mapping is already present. A legacy
    /// `memory_replay` rule is rewritten to `episodic_memory`.
    pub fn rebuild_memory_twin_mappings(&mut self) -> BduResult<usize> {
        self.relocate_stray_custom_memory_areas()?;
        self.purge_classifier_auto_twins()?;
        let jobs = self.collect_memory_twin_rebuild_jobs()?;
        let mut restored = 0usize;
        for (memory_id, upstream_id, known_twin) in jobs {
            match known_twin {
                Some(twin_id) => {
                    self.restore_memory_twin_index(&memory_id, &upstream_id, &twin_id)?;
                    restored += 1;
                }
                None => {
                    self.ensure_memory_twin_area(&memory_id, &upstream_id)?;
                    restored += 1;
                }
            }
        }
        if restored > 0 {
            info!(
                target: "feagi-bdu",
                "Rebuilt {} memory twin mapping(s) after connectome apply",
                restored
            );
            self.refresh_cortical_mappings_hash();
        }
        self.rebuild_scan_twin_mappings()?;
        // Register every indexed twin route with the NPU. Saved twins are only re-indexed above
        // (no synapse regeneration), so without this replay to twins stays off after a load.
        self.rebind_memory_twin_mappings_to_npu()?;
        Ok(restored)
    }

    fn rebuild_scan_twin_mappings(&mut self) -> BduResult<usize> {
        let mut pairs: Vec<(CorticalID, CorticalID)> = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            if Self::area_is_memory(src_area) {
                continue;
            }
            let Some(dstmap) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
            else {
                continue;
            };
            for (dst_b64, rules) in dstmap {
                if !Self::mapping_rules_use_morphology(rules, "episodic_scan") {
                    continue;
                }
                let Ok(memory_id) = CorticalID::try_from_base_64(dst_b64) else {
                    continue;
                };
                pairs.push((memory_id, *src_id));
            }
        }
        let mut restored = 0usize;
        for (memory_id, field_id) in pairs {
            if self.ensure_scan_twin_area(&memory_id, &field_id).is_ok() {
                restored += 1;
            }
        }
        Ok(restored)
    }

    fn collect_memory_twin_rebuild_jobs(
        &self,
    ) -> BduResult<Vec<(CorticalID, CorticalID, Option<CorticalID>)>> {
        let mut jobs: Vec<(CorticalID, CorticalID, Option<CorticalID>)> = Vec::new();
        let mut seen: HashSet<(CorticalID, CorticalID)> = HashSet::new();

        for (memory_id, memory_area) in &self.cortical_areas {
            if !Self::area_is_memory(memory_area) {
                continue;
            }
            let Some(dstmap) = memory_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
            else {
                continue;
            };
            for (dst_b64, rules) in dstmap {
                if !Self::mapping_is_generated_twin_recall(rules) {
                    continue;
                }
                let twin_id = match CorticalID::try_from_base_64(dst_b64) {
                    Ok(id) => id,
                    Err(_) => continue,
                };
                let Some(twin_area) = self.cortical_areas.get(&twin_id) else {
                    continue;
                };
                // Classifier memory keeps only its detection stamps.
                if self.auto_memory_twin_forbidden(memory_id, Some(&twin_id)) {
                    continue;
                }
                let owned_by_this_memory =
                    Self::memory_owns_twin(memory_id, twin_area, &self.cortical_areas);
                if Self::mapping_rules_use_morphology(rules, "episodic_memory")
                    && !owned_by_this_memory
                {
                    continue;
                }
                let Some(upstream_b64) = twin_area
                    .properties
                    .get("memory_twin_of")
                    .and_then(|value| value.as_str())
                else {
                    continue;
                };
                let upstream_id = CorticalID::try_from_base_64(upstream_b64).map_err(|error| {
                    BduError::InvalidArea(format!(
                        "Invalid memory_twin_of '{}' on {}: {}",
                        upstream_b64,
                        twin_id.as_base_64(),
                        error
                    ))
                })?;
                // Orphan twin: its upstream area no longer exists, so there is nothing to rebind.
                if !self.cortical_areas.contains_key(&upstream_id) {
                    continue;
                }
                if seen.insert((*memory_id, upstream_id)) {
                    jobs.push((*memory_id, upstream_id, Some(twin_id)));
                }
            }
        }

        for (twin_id, twin_area) in &self.cortical_areas {
            let Some(upstream_b64) = twin_area
                .properties
                .get("memory_twin_of")
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let Some(memory_b64) = twin_area
                .properties
                .get("memory_twin_for")
                .and_then(|value| value.as_str())
            else {
                continue;
            };
            let upstream_id = CorticalID::try_from_base_64(upstream_b64).map_err(|error| {
                BduError::InvalidArea(format!(
                    "Invalid memory_twin_of '{}' on {}: {}",
                    upstream_b64,
                    twin_id.as_base_64(),
                    error
                ))
            })?;
            let memory_id = CorticalID::try_from_base_64(memory_b64).map_err(|error| {
                BduError::InvalidArea(format!(
                    "Invalid memory_twin_for '{}' on {}: {}",
                    memory_b64,
                    twin_id.as_base_64(),
                    error
                ))
            })?;
            if !self.cortical_areas.contains_key(&memory_id)
                || !self.cortical_areas.contains_key(&upstream_id)
            {
                continue;
            }
            if seen.insert((memory_id, upstream_id)) {
                jobs.push((memory_id, upstream_id, Some(*twin_id)));
            }
        }

        let mut episodic_pairs: Vec<(CorticalID, CorticalID)> = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            if Self::area_is_memory(src_area) {
                continue;
            }
            let Some(dstmap) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
            else {
                continue;
            };
            for (dst_b64, rules) in dstmap {
                if !Self::mapping_rules_use_morphology(rules, "episodic_memory") {
                    continue;
                }
                let Ok(memory_id) = CorticalID::try_from_base_64(dst_b64) else {
                    continue;
                };
                let Some(memory_area) = self.cortical_areas.get(&memory_id) else {
                    continue;
                };
                if !Self::area_is_memory(memory_area) {
                    continue;
                }
                if Self::area_belongs_to_classifier_assembly(memory_area) {
                    continue;
                }
                episodic_pairs.push((memory_id, *src_id));
            }
        }

        for (memory_id, upstream_id) in episodic_pairs {
            if !seen.insert((memory_id, upstream_id)) {
                continue;
            }
            let indexed_twin = self
                .cortical_areas
                .get(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.as_object())
                .and_then(|map| map.get(&upstream_id.as_base_64()))
                .and_then(|value| value.as_str())
                .and_then(|twin_b64| CorticalID::try_from_base_64(twin_b64).ok());
            if let Some(twin_id) = indexed_twin {
                jobs.push((memory_id, upstream_id, Some(twin_id)));
                continue;
            }
            if let Ok(hash_twin_id) = self.build_memory_twin_id(&memory_id, &upstream_id) {
                if self.cortical_areas.contains_key(&hash_twin_id) {
                    jobs.push((memory_id, upstream_id, Some(hash_twin_id)));
                    continue;
                }
            }
            jobs.push((memory_id, upstream_id, None));
        }

        Ok(jobs)
    }

    /// True when `memory_id` owns `twin_area` as its recall twin.
    ///
    /// Genomes persist `memory_twin_of` (`twinrf-t`) but not `memory_twin_for`, so a
    /// reloaded twin has no owner field. In that case the memory owns the twin when
    /// the twin's upstream feeds that memory through `episodic_memory`.
    pub(crate) fn memory_owns_twin(
        memory_id: &CorticalID,
        twin_area: &CorticalArea,
        areas: &HashMap<CorticalID, CorticalArea>,
    ) -> bool {
        let memory_b64 = memory_id.as_base_64();
        if let Some(owner) = twin_area
            .properties
            .get("memory_twin_for")
            .and_then(|value| value.as_str())
        {
            return owner == memory_b64;
        }
        let Some(upstream_id) = twin_area
            .properties
            .get("memory_twin_of")
            .and_then(|value| value.as_str())
            .and_then(|b64| CorticalID::try_from_base_64(b64).ok())
        else {
            return false;
        };
        areas
            .get(&upstream_id)
            .and_then(|upstream| upstream.properties.get("cortical_mapping_dst"))
            .and_then(|value| value.as_object())
            .and_then(|dstmap| dstmap.get(&memory_b64))
            .is_some_and(|rules| Self::mapping_rules_use_morphology(rules, "episodic_memory"))
    }

    pub(crate) fn restore_memory_twin_index(
        &mut self,
        memory_area_id: &CorticalID,
        upstream_area_id: &CorticalID,
        twin_id: &CorticalID,
    ) -> BduResult<()> {
        let expected_source = upstream_area_id.as_base_64();
        let expected_target = memory_area_id.as_base_64();
        let Some(existing) = self.cortical_areas.get_mut(twin_id) else {
            return Err(BduError::InvalidArea(format!(
                "Twin area {} not found while restoring memory twin index",
                twin_id.as_base_64()
            )));
        };
        let existing_source = existing
            .properties
            .get("memory_twin_of")
            .and_then(|value| value.as_str())
            .map(ToString::to_string);
        let existing_target = existing
            .properties
            .get("memory_twin_for")
            .and_then(|value| value.as_str())
            .map(ToString::to_string);
        if existing_source.as_deref() != Some(expected_source.as_str())
            || existing_target.as_deref() != Some(expected_target.as_str())
        {
            existing.properties.insert(
                "memory_twin_of".to_string(),
                serde_json::json!(expected_source),
            );
            existing.properties.insert(
                "memory_twin_for".to_string(),
                serde_json::json!(expected_target),
            );
        }
        self.set_memory_twin_mapping(memory_area_id, upstream_area_id, twin_id);

        let has_replay = self
            .cortical_areas
            .get(memory_area_id)
            .and_then(|area| area.properties.get("cortical_mapping_dst"))
            .and_then(|value| value.as_object())
            .and_then(|map| map.get(&twin_id.as_base_64()))
            .is_some_and(|rules| Self::mapping_rules_use_morphology(rules, "episodic_memory"));
        if !has_replay {
            // Restore path: keep the synapses the connectome snapshot already carries.
            self.write_memory_twin_episodic_mapping(memory_area_id, twin_id, false)?;
        }
        self.assign_generated_twin_region(twin_id, upstream_area_id, memory_area_id)?;
        Ok(())
    }

    fn area_is_memory(area: &CorticalArea) -> bool {
        matches!(area.cortical_type, CorticalAreaType::Memory(_))
            || area
                .properties
                .get("is_mem_type")
                .and_then(|value| value.as_bool())
                == Some(true)
    }

    /// True for the generated memory-to-twin recall rule.
    ///
    /// New twins use `episodic_memory`. Genomes saved before that change still
    /// carry `memory_replay` on the same edge.
    fn mapping_is_generated_twin_recall(rules: &serde_json::Value) -> bool {
        Self::mapping_rules_use_morphology(rules, "episodic_memory")
            || Self::mapping_rules_use_morphology(rules, "memory_replay")
    }

    fn mapping_rules_use_morphology(rules: &serde_json::Value, morphology_id: &str) -> bool {
        rules.as_array().is_some_and(|arr| {
            arr.iter().any(|rule| {
                rule.as_object()
                    .and_then(|obj| obj.get("morphology_id"))
                    .and_then(|value| value.as_str())
                    == Some(morphology_id)
            })
        })
    }

    fn rebind_memory_twin_mappings_to_npu(&mut self) -> BduResult<()> {
        use crate::models::CorticalAreaExt;

        let Some(npu_arc) = self.npu.clone() else {
            return Ok(());
        };
        let mut bindings: Vec<(u32, u32, u32, f32)> = Vec::new();
        for (memory_id, area) in &self.cortical_areas {
            if !matches!(area.cortical_type, CorticalAreaType::Memory(_)) {
                continue;
            }
            let Some(twins) = area
                .properties
                .get("memory_twin_areas")
                .and_then(|value| value.as_object())
            else {
                continue;
            };
            let Some(&memory_idx) = self.cortical_id_to_idx.get(memory_id) else {
                continue;
            };
            for (upstream_b64, twin_val) in twins {
                let Some(twin_b64) = twin_val.as_str() else {
                    return Err(BduError::InvalidArea(format!(
                        "memory_twin_areas entry for {} is not a string",
                        upstream_b64
                    )));
                };
                let upstream_id = CorticalID::try_from_base_64(upstream_b64).map_err(|error| {
                    BduError::InvalidArea(format!(
                        "Invalid upstream cortical ID {}: {}",
                        upstream_b64, error
                    ))
                })?;
                let twin_id = CorticalID::try_from_base_64(twin_b64).map_err(|error| {
                    BduError::InvalidArea(format!(
                        "Invalid twin cortical ID {}: {}",
                        twin_b64, error
                    ))
                })?;
                let Some(&upstream_idx) = self.cortical_id_to_idx.get(&upstream_id) else {
                    continue;
                };
                let Some(&twin_idx) = self.cortical_id_to_idx.get(&twin_id) else {
                    continue;
                };
                let Some(twin_area) = self.cortical_areas.get(&twin_id) else {
                    continue;
                };
                let potential =
                    twin_area.firing_threshold() + twin_area.firing_threshold_increment();
                bindings.push((memory_idx, upstream_idx, twin_idx, potential));
            }
        }
        let mut npu = npu_arc.lock().unwrap();
        for (memory_idx, upstream_idx, twin_idx, potential) in bindings {
            npu.register_memory_twin_mapping(memory_idx, upstream_idx, twin_idx, potential);
        }
        Ok(())
    }

    fn rebind_stdp_mappings_to_npu(&mut self) -> BduResult<()> {
        let Some(npu_arc) = self.npu.clone() else {
            return Ok(());
        };
        let mut jobs: Vec<(CorticalID, CorticalID, u32, u32, Vec<serde_json::Value>)> = Vec::new();
        for (src_id, src_area) in &self.cortical_areas {
            let Some(dst_map) = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|value| value.as_object())
            else {
                continue;
            };
            let Some(&src_idx) = self.cortical_id_to_idx.get(src_id) else {
                continue;
            };
            for (dst_b64, rules) in dst_map {
                let dst_id = CorticalID::try_from_base_64(dst_b64).map_err(|error| {
                    BduError::InvalidArea(format!(
                        "Invalid destination cortical ID {}: {}",
                        dst_b64, error
                    ))
                })?;
                let Some(&dst_idx) = self.cortical_id_to_idx.get(&dst_id) else {
                    continue;
                };
                let Some(rules_arr) = rules.as_array() else {
                    continue;
                };
                jobs.push((*src_id, dst_id, src_idx, dst_idx, rules_arr.clone()));
            }
        }

        for (src_id, dst_id, src_idx, dst_idx, rules) in jobs {
            for rule in &rules {
                let morphology_id = rule
                    .as_object()
                    .and_then(|obj| obj.get("morphology_id"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let mut plasticity_flag = rule
                    .as_object()
                    .and_then(|obj| obj.get("plasticity_flag"))
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                if morphology_id == "associative_memory" {
                    plasticity_flag = true;
                }
                if !plasticity_flag {
                    continue;
                }
                let Some(rule_obj) = rule.as_object() else {
                    return Err(BduError::InvalidMorphology(
                        "Plasticity mapping rule must be an object format".to_string(),
                    ));
                };
                let (_weight, psp, synapse_type, delay_bursts) =
                    self.resolve_synapse_params_for_rule(&src_id, rule)?;
                Self::register_stdp_mapping_for_rule(
                    &npu_arc,
                    &src_id,
                    &dst_id,
                    src_idx,
                    dst_idx,
                    rule_obj,
                    false,
                    psp,
                    synapse_type,
                    delay_bursts,
                )?;
            }
        }
        Ok(())
    }

    #[cfg(feature = "plasticity")]
    fn reregister_memory_areas_with_plasticity(&mut self) -> BduResult<()> {
        use feagi_evolutionary::extract_memory_properties;
        use feagi_npu_plasticity::PlasticityExecutor;

        let Some(executor) = self.plasticity_executor.clone() else {
            return Ok(());
        };
        let memory_ids: Vec<CorticalID> = self
            .cortical_areas
            .iter()
            .filter(|(_, area)| matches!(area.cortical_type, CorticalAreaType::Memory(_)))
            .map(|(id, _)| *id)
            .collect();

        for memory_id in memory_ids {
            let Some(area) = self.cortical_areas.get(&memory_id) else {
                continue;
            };
            let Some(mem_props) = extract_memory_properties(&area.properties) else {
                continue;
            };
            let Some(&area_idx) = self.cortical_id_to_idx.get(&memory_id) else {
                continue;
            };
            let area_name = memory_id.as_base_64();
            let upstream_areas = self.get_episodic_memory_upstream_cortical_areas(&memory_id);
            let lifecycle_config = crate::memory_lifecycle_config(&mem_props);
            let mp_mode = match crate::memory_mp_mode(&area.properties, &mem_props) {
                Ok(mode) => mode,
                Err(e) => {
                    error!(
                        target: "feagi-bdu",
                        "Memory area {} not registered: {}",
                        area_name,
                        e
                    );
                    continue;
                }
            };
            self.sync_memory_associative_lif_params(&memory_id);
            let exec = executor.lock().map_err(|_| {
                BduError::Internal(
                    "Failed to lock PlasticityExecutor for memory-area rebind".to_string(),
                )
            })?;
            exec.register_memory_area(
                area_idx,
                area_name,
                mem_props.temporal_depth,
                upstream_areas,
                Some(lifecycle_config),
                mp_mode,
            );
            self.configure_memory_scan_on_executor(&*exec, &memory_id);
        }
        Ok(())
    }

    /// Push a memory area's own neuron properties into the NPU's associative sparse LIF.
    ///
    /// Memory neurons fire through `MemoryAssociativeLifParams` (per `cortical_idx`), not the dense
    /// neuron arrays, so without this every memory area would use the LIF defaults. Properties are
    /// read through the same accessors (and encodings) as regular neurons: threshold limit 0 means
    /// no limit, consecutive fire limit 0 means unlimited, excitability is clamped to 0..=1.
    pub fn sync_memory_associative_lif_params(&self, memory_id: &CorticalID) {
        use crate::models::CorticalAreaExt;
        let (Some(npu), Some(area), Some(&idx)) = (
            self.npu.as_ref(),
            self.cortical_areas.get(memory_id),
            self.cortical_id_to_idx.get(memory_id),
        ) else {
            return;
        };
        let limit = area.firing_threshold_limit();
        let consecutive = area.consecutive_fire_count().min(u16::MAX as u32) as u16;
        let params = feagi_npu_burst_engine::MemoryAssociativeLifParams {
            threshold: area.firing_threshold(),
            threshold_limit: if limit == 0.0 { f32::MAX } else { limit },
            excitability: area.neuron_excitability().clamp(0.0, 1.0),
            refractory_period: area.refractory_period(),
            consecutive_fire_limit: if consecutive == 0 {
                u16::MAX
            } else {
                consecutive
            },
            snooze_period: area.snooze_period(),
            replay_recall_only: feagi_evolutionary::extract_memory_properties(&area.properties)
                .is_some_and(|p| p.replay_trigger == feagi_evolutionary::ReplayTrigger::RecallOnly),
        };
        let capture_max_bursts = feagi_evolutionary::extract_memory_properties(&area.properties)
            .and_then(|p| p.capture_max_bursts);
        match npu.lock() {
            Ok(mut npu) => {
                npu.set_memory_associative_lif_params(idx, params);
                // The area's memory.capture piece cap rides along with its other runtime params.
                npu.set_memory_capture_max_bursts(idx, capture_max_bursts);
            }
            Err(e) => warn!(
                target: "feagi-bdu",
                "Failed to lock NPU to set memory LIF params for {}: {}",
                memory_id.as_base_64(),
                e
            ),
        }
    }

    #[cfg(feature = "plasticity")]
    pub(crate) fn configure_memory_scan_on_executor(
        &self,
        exec: &dyn feagi_npu_plasticity::PlasticityExecutor,
        memory_id: &CorticalID,
    ) {
        let Some(scan) = self.build_memory_scan_config(memory_id) else {
            if let Some(&area_idx) = self.cortical_id_to_idx.get(memory_id) {
                exec.configure_memory_scan(area_idx, None);
            }
            return;
        };
        let Some(&area_idx) = self.cortical_id_to_idx.get(memory_id) else {
            return;
        };
        exec.configure_memory_scan(area_idx, Some(scan));
    }

    #[cfg(feature = "plasticity")]
    fn build_memory_scan_config(
        &self,
        memory_id: &CorticalID,
    ) -> Option<feagi_npu_plasticity::MemoryScanConfig> {
        // Classifier recall is the class-memory replay onto each class output.
        // Scanner and kernel scan configs are no longer built.
        let _ = memory_id;
        None
    }

    #[cfg(feature = "plasticity")]
    #[allow(dead_code)]
    fn mapping_from_src_to_dst_has_associative(
        &self,
        src_area_id: &CorticalID,
        dst_area_id: &CorticalID,
    ) -> bool {
        let Some(src_area) = self.cortical_areas.get(src_area_id) else {
            return false;
        };
        let Some(mapping_dst) = src_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let Some(rules) = Self::get_mapping_rules_for_destination(mapping_dst, dst_area_id) else {
            return false;
        };
        Self::mapping_has_morphology_rule(rules, "associative_memory")
    }

    /// Set the PlasticityExecutor reference (optional, only if plasticity feature enabled)
    /// The executor is passed as Arc<Mutex<dyn Any>> for feature-gating compatibility
    #[cfg(feature = "plasticity")]
    pub fn set_plasticity_executor(
        &mut self,
        executor: Arc<std::sync::Mutex<feagi_npu_plasticity::AsyncPlasticityExecutor>>,
    ) {
        if let Ok(mut exec) = executor.lock() {
            use feagi_npu_plasticity::executor::PlasticityExecutor;
            if !exec.is_running() {
                exec.start();
            }
        } else {
            warn!(target: "feagi-bdu", "⚠️ Failed to lock PlasticityExecutor for startup");
        }
        self.plasticity_executor = Some(executor);
        info!(target: "feagi-bdu", "🔗 ConnectomeManager: PlasticityExecutor reference set");
    }

    /// Get the PlasticityExecutor reference (if plasticity feature enabled)
    #[cfg(feature = "plasticity")]
    pub fn get_plasticity_executor(
        &self,
    ) -> Option<&Arc<std::sync::Mutex<feagi_npu_plasticity::AsyncPlasticityExecutor>>> {
        self.plasticity_executor.as_ref()
    }

    /// Get neuron capacity from config (lock-free, never acquires NPU lock)
    ///
    /// # Returns
    ///
    /// * `usize` - Maximum neuron capacity from config (single source of truth)
    ///
    /// # Performance
    ///
    /// This is a lock-free read from config that never blocks, even during burst processing.
    /// Capacity values are set at NPU initialization and never change.
    ///
    pub fn get_neuron_capacity(&self) -> usize {
        // CRITICAL: Read from config, NOT NPU - capacity never changes and should not acquire locks
        self.config.max_neurons
    }

    /// Get synapse capacity from config (lock-free, never acquires NPU lock)
    ///
    /// # Returns
    ///
    /// * `usize` - Maximum synapse capacity from config (single source of truth)
    ///
    /// # Performance
    ///
    /// This is a lock-free read from config that never blocks, even during burst processing.
    /// Capacity values are set at NPU initialization and never change.
    ///
    pub fn get_synapse_capacity(&self) -> usize {
        // CRITICAL: Read from config, NOT NPU - capacity never changes and should not acquire locks
        self.config.max_synapses
    }

    /// Update fatigue index based on utilization of neuron and synapse arrays
    ///
    /// Calculates fatigue index as max(regular_neuron_util%, memory_neuron_util%, synapse_util%)
    /// Applies hysteresis: triggers at 85%, clears at 80%
    /// Rate limited to max once per 2 seconds to protect against rapid changes
    ///
    /// # Safety
    ///
    /// This method is completely non-blocking and safe to call during genome loading.
    /// If StateManager is unavailable or locked, it will skip the calculation gracefully.
    ///
    /// # Returns
    ///
    /// * `Option<u8>` - New fatigue index (0-100) if calculation was performed, None if rate limited or StateManager unavailable
    pub fn update_fatigue_index(&self) -> Option<u8> {
        // Rate limiting: max once per 2 seconds
        let mut last_calc = match self.last_fatigue_calculation.lock() {
            Ok(guard) => guard,
            Err(_) => return None, // Lock poisoned, skip calculation
        };

        let now = std::time::Instant::now();
        if now.duration_since(*last_calc).as_secs() < 2 {
            return None; // Rate limited
        }
        *last_calc = now;
        drop(last_calc);

        // Get regular neuron utilization
        let regular_neuron_count = self.get_neuron_count();
        let regular_neuron_capacity = self.get_neuron_capacity();
        let regular_neuron_util = if regular_neuron_capacity > 0 {
            ((regular_neuron_count as f64 / regular_neuron_capacity as f64) * 100.0).round() as u8
        } else {
            0
        };

        // Get memory neuron utilization from state manager
        // Use try_read() to avoid blocking during neurogenesis
        // If StateManager singleton initialization fails or is locked, skip calculation entirely
        let memory_neuron_util = match StateManager::instance().try_read() {
            Some(state_manager) => state_manager.get_core_state().get_memory_neuron_util(),
            None => {
                // StateManager is locked or not ready - skip fatigue calculation
                return None;
            }
        };

        // Get synapse utilization
        let synapse_count = self.get_synapse_count();
        let synapse_capacity = self.get_synapse_capacity();
        let synapse_util = if synapse_capacity > 0 {
            ((synapse_count as f64 / synapse_capacity as f64) * 100.0).round() as u8
        } else {
            0
        };

        // Calculate fatigue index as max of all utilizations
        let fatigue_index = regular_neuron_util
            .max(memory_neuron_util)
            .max(synapse_util);

        // Apply hysteresis: trigger at 85%, clear at 80%
        let current_fatigue_active = {
            // Try to read current state - if unavailable, assume false
            StateManager::instance()
                .try_read()
                .map(|m| m.get_core_state().is_fatigue_active())
                .unwrap_or(false)
        };

        let new_fatigue_active = if fatigue_index >= 85 {
            true
        } else if fatigue_index < 80 {
            false
        } else {
            current_fatigue_active // Keep current state in hysteresis zone
        };

        // Update state manager with all values
        // Use try_write() to avoid blocking during neurogenesis
        // If StateManager is unavailable, skip update (non-blocking)
        if let Some(state_manager) = StateManager::instance().try_write() {
            let core_state = state_manager.get_core_state();
            core_state.set_fatigue_index(fatigue_index);
            core_state.set_fatigue_active(new_fatigue_active);
            core_state.set_regular_neuron_util(regular_neuron_util);
            core_state.set_memory_neuron_util(memory_neuron_util);
            core_state.set_synapse_util(synapse_util);
        } else {
            // StateManager is locked or not ready - skip update (non-blocking)
            trace!(target: "feagi-bdu", "[FATIGUE] StateManager unavailable, skipping update");
        }

        // Update NPU's atomic boolean
        if let Some(ref npu) = self.npu {
            if let Ok(mut npu_lock) = npu.lock() {
                npu_lock.set_fatigue_active(new_fatigue_active);
            }
        }

        trace!(
            target: "feagi-bdu",
            "[FATIGUE] Index={}, Active={}, Regular={}%, Memory={}%, Synapse={}%",
            fatigue_index, new_fatigue_active, regular_neuron_util, memory_neuron_util, synapse_util
        );

        Some(fatigue_index)
    }

    // ======================================================================
    // Neuron/Synapse Creation Methods (Delegates to NPU)
    // ======================================================================

    /// Create neurons for a cortical area
    ///
    /// This delegates to the NPU's optimized batch creation function.
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID (6-character string)
    ///
    /// # Returns
    ///
    /// Number of neurons created
    ///
    pub fn create_neurons_for_area(&mut self, cortical_id: &CorticalID) -> BduResult<u32> {
        // Get cortical area
        let area = self
            .cortical_areas
            .get(cortical_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Cortical area {} not found", cortical_id))
            })?
            .clone();

        // Get cortical index
        let cortical_idx = self.cortical_id_to_idx.get(cortical_id).ok_or_else(|| {
            BduError::InvalidArea(format!("No index for cortical area {}", cortical_id))
        })?;

        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        // Extract neural parameters from area properties using CorticalAreaExt trait
        // This ensures consistent defaults across the codebase
        use crate::models::CorticalAreaExt;
        let per_voxel_cnt = area.neurons_per_voxel();
        let firing_threshold = area.firing_threshold();
        let firing_threshold_increment_x = area.firing_threshold_increment_x();
        let firing_threshold_increment_y = area.firing_threshold_increment_y();
        let firing_threshold_increment_z = area.firing_threshold_increment_z();
        // SIMD-friendly encoding: 0.0 means no limit, convert to MAX
        let firing_threshold_limit_raw = area.firing_threshold_limit();
        let firing_threshold_limit = if firing_threshold_limit_raw == 0.0 {
            f32::MAX // SIMD-friendly encoding: MAX = no limit
        } else {
            firing_threshold_limit_raw
        };

        // DEBUG: Log the increment values
        if firing_threshold_increment_x != 0.0
            || firing_threshold_increment_y != 0.0
            || firing_threshold_increment_z != 0.0
        {
            info!(
                target: "feagi-bdu",
                "🔍 [DEBUG] Area {}: firing_threshold_increment = [{}, {}, {}]",
                cortical_id.as_base_64(),
                firing_threshold_increment_x,
                firing_threshold_increment_y,
                firing_threshold_increment_z
            );
        } else {
            // Check if properties exist but are just 0
            if area.properties.contains_key("firing_threshold_increment_x")
                || area.properties.contains_key("firing_threshold_increment_y")
                || area.properties.contains_key("firing_threshold_increment_z")
            {
                info!(
                    target: "feagi-bdu",
                    "🔍 [DEBUG] Area {}: INCREMENT PROPERTIES FOUND: x={:?}, y={:?}, z={:?}",
                    cortical_id.as_base_64(),
                    area.properties.get("firing_threshold_increment_x"),
                    area.properties.get("firing_threshold_increment_y"),
                    area.properties.get("firing_threshold_increment_z")
                );
            }
        }

        let leak_coefficient = area.leak_coefficient();
        let constant_leak = area.constant_leak();
        let excitability = area.neuron_excitability();
        let refractory_period = area.refractory_period();
        // SIMD-friendly encoding: 0 means no limit, convert to MAX
        let consecutive_fire_limit_raw = area.consecutive_fire_count() as u16;
        let consecutive_fire_limit = if consecutive_fire_limit_raw == 0 {
            u16::MAX // SIMD-friendly encoding: MAX = no limit
        } else {
            consecutive_fire_limit_raw
        };
        let snooze_length = area.snooze_period();
        let mp_charge_accumulation = area.mp_charge_accumulation();

        // Calculate expected neuron count for logging
        let voxels = area.dimensions.width as usize
            * area.dimensions.height as usize
            * area.dimensions.depth as usize;
        let expected_neurons = voxels * per_voxel_cnt as usize;

        trace!(
            target: "feagi-bdu",
            "Creating neurons for area {}: {}x{}x{} voxels × {} neurons/voxel = {} total neurons",
            cortical_id.as_base_64(),
            area.dimensions.width,
            area.dimensions.height,
            area.dimensions.depth,
            per_voxel_cnt,
            expected_neurons
        );

        // Call NPU to create neurons
        // NOTE: Cortical area should already be registered in NPU during corticogenesis
        // Scope the lock so it is released before the rate_modulated_leak block below, which
        // must take the same NPU mutex again (second lock while npu_lock lived = deadlock).
        let neuron_count: u32 = {
            let mut npu_lock = npu
                .lock()
                .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
            npu_lock
                .create_cortical_area_neurons(
                    *cortical_idx,
                    area.dimensions.width,
                    area.dimensions.height,
                    area.dimensions.depth,
                    per_voxel_cnt,
                    firing_threshold,
                    firing_threshold_increment_x,
                    firing_threshold_increment_y,
                    firing_threshold_increment_z,
                    firing_threshold_limit,
                    leak_coefficient,
                    constant_leak,
                    0.0, // resting_potential (LIF default)
                    0,   // neuron_type (excitatory)
                    refractory_period,
                    excitability,
                    consecutive_fire_limit,
                    snooze_length,
                    mp_charge_accumulation,
                )
                .map_err(|e| BduError::Internal(format!("NPU neuron creation failed: {}", e)))?
        };

        trace!(
            target: "feagi-bdu",
            "Created {} neurons for area {} via NPU",
            neuron_count,
            cortical_id.as_base_64()
        );

        // CRITICAL: Update per-area neuron count cache (lock-free for readers)
        // This allows healthcheck endpoints to read counts without NPU lock
        {
            let mut cache = self.cached_neuron_counts_per_area.write();
            cache
                .entry(*cortical_id)
                .or_insert_with(|| AtomicUsize::new(0))
                .store(neuron_count as usize, Ordering::Relaxed);
        }

        // @cursor:critical-path - Keep BV-facing stats in StateManager.
        {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            state_manager
                .set_cortical_area_neuron_count(&cortical_id.as_base_64(), neuron_count as usize);
        }

        // Update total neuron count cache
        self.cached_neuron_count
            .fetch_add(neuron_count as usize, Ordering::Relaxed);

        // CRITICAL: Update StateManager neuron count (for health_check endpoint)
        {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.add_neuron_count(neuron_count);
            core_state.add_regular_neuron_count(neuron_count);
        }

        // Opt-in homeostatic leak: register on NPU (cold pass only when enabled; see `neural/docs/rate_modulated_leak.md`).
        if let Some(npu) = &self.npu {
            if let Ok(mut npl) = npu.lock() {
                if let Some(v) = area.properties.get("rate_modulated_leak") {
                    use crate::models::CorticalAreaExt;
                    let idxs: Vec<usize> = npl
                        .get_neurons_in_cortical_area(*cortical_idx)
                        .into_iter()
                        .map(|id| id as usize)
                        .collect();
                    npl.sync_rate_modulated_leak_from_cortical_property(
                        *cortical_idx,
                        v,
                        area.leak_coefficient(),
                        idxs,
                    );
                } else {
                    npl.remove_rate_modulated_leak(*cortical_idx);
                }
            }
        }

        // Trigger fatigue index recalculation after neuron creation
        // NOTE: Disabled during genome loading to prevent blocking
        // Fatigue calculation will be enabled after genome loading completes
        // if neuron_count > 0 {
        //     let _ = self.update_fatigue_index();
        // }

        Ok(neuron_count)
    }

    /// Add a single neuron to a cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID
    /// * `x` - X coordinate
    /// * `y` - Y coordinate
    /// * `z` - Z coordinate
    /// * `firing_threshold` - Firing threshold (minimum MP to fire)
    /// * `firing_threshold_limit` - Firing threshold limit (maximum MP to fire, 0 = no limit)
    /// * `leak_coefficient` - Per-burst fraction of V lost (0..1): V_t = V_{t-1}*(1-g) + I_t, applied lazily as V*(1-g)^(t - t_last) when the neuron next gets input
    /// * `resting_potential` - Resting membrane potential
    /// * `neuron_type` - Neuron type (0=excitatory, 1=inhibitory)
    /// * `refractory_period` - Refractory period
    /// * `excitability` - Excitability multiplier
    /// * `consecutive_fire_limit` - Maximum consecutive fires
    /// * `snooze_length` - Snooze duration after consecutive fire limit
    /// * `mp_charge_accumulation` - Whether membrane potential accumulates
    ///
    /// # Returns
    ///
    /// The newly created neuron ID
    ///
    #[allow(clippy::too_many_arguments)]
    pub fn add_neuron(
        &mut self,
        cortical_id: &CorticalID,
        x: u32,
        y: u32,
        z: u32,
        firing_threshold: f32,
        firing_threshold_limit: f32,
        leak_coefficient: f32,
        resting_potential: f32,
        neuron_type: u8,
        refractory_period: u16,
        excitability: f32,
        consecutive_fire_limit: u16,
        snooze_length: u16,
        mp_charge_accumulation: bool,
    ) -> BduResult<u64> {
        self.add_neuron_with_area_stats(
            cortical_id,
            x,
            y,
            z,
            firing_threshold,
            firing_threshold_limit,
            leak_coefficient,
            resting_potential,
            neuron_type,
            refractory_period,
            excitability,
            consecutive_fire_limit,
            snooze_length,
            mp_charge_accumulation,
            true,
        )
    }

    /// Add an NPU neuron that participates in global capacity accounting but does not
    /// increment per-cortical-area stats.
    ///
    /// Used for LTM bridge twins in memory areas: the plasticity-layer memory neuron is
    /// already counted in `MemoryNeuronArray`; the twin is auxiliary NPU infrastructure.
    #[allow(clippy::too_many_arguments)]
    pub fn add_auxiliary_neuron(
        &mut self,
        cortical_id: &CorticalID,
        x: u32,
        y: u32,
        z: u32,
        firing_threshold: f32,
        firing_threshold_limit: f32,
        leak_coefficient: f32,
        resting_potential: f32,
        neuron_type: u8,
        refractory_period: u16,
        excitability: f32,
        consecutive_fire_limit: u16,
        snooze_length: u16,
        mp_charge_accumulation: bool,
    ) -> BduResult<u64> {
        self.add_neuron_with_area_stats(
            cortical_id,
            x,
            y,
            z,
            firing_threshold,
            firing_threshold_limit,
            leak_coefficient,
            resting_potential,
            neuron_type,
            refractory_period,
            excitability,
            consecutive_fire_limit,
            snooze_length,
            mp_charge_accumulation,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn add_neuron_with_area_stats(
        &mut self,
        cortical_id: &CorticalID,
        x: u32,
        y: u32,
        z: u32,
        firing_threshold: f32,
        firing_threshold_limit: f32,
        leak_coefficient: f32,
        resting_potential: f32,
        neuron_type: u8,
        refractory_period: u16,
        excitability: f32,
        consecutive_fire_limit: u16,
        snooze_length: u16,
        mp_charge_accumulation: bool,
        update_area_stats: bool,
    ) -> BduResult<u64> {
        // Validate cortical area exists
        if !self.cortical_areas.contains_key(cortical_id) {
            return Err(BduError::InvalidArea(format!(
                "Cortical area {} not found",
                cortical_id
            )));
        }

        let cortical_idx = *self
            .cortical_id_to_idx
            .get(cortical_id)
            .ok_or_else(|| BduError::InvalidArea(format!("No index for {}", cortical_id)))?;

        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        // The constant leak is an area parameter: a neuron takes its area's value.
        let constant_leak = {
            use crate::models::CorticalAreaExt;
            self.cortical_areas
                .get(cortical_id)
                .map(|area| area.constant_leak())
                .unwrap_or(0.0)
        };

        // Add neuron via NPU
        let neuron_id = npu_lock
            .add_neuron(
                firing_threshold,
                firing_threshold_limit,
                leak_coefficient,
                constant_leak,
                resting_potential,
                neuron_type as i32,
                refractory_period,
                excitability,
                consecutive_fire_limit,
                snooze_length,
                mp_charge_accumulation,
                cortical_idx,
                x,
                y,
                z,
            )
            .map_err(|e| BduError::Internal(format!("Failed to add neuron: {}", e)))?;

        trace!(
            target: "feagi-bdu",
            "Created neuron {} in area {} at ({}, {}, {})",
            neuron_id.0,
            cortical_id,
            x,
            y,
            z
        );

        // CRITICAL: Update StateManager neuron count (for health_check endpoint)
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        let core_state = state_manager.get_core_state();
        core_state.add_neuron_count(1);
        core_state.add_regular_neuron_count(1);
        if update_area_stats {
            state_manager.add_cortical_area_neuron_count(&cortical_id.as_base_64(), 1);
        }

        Ok(neuron_id.0 as u64)
    }

    /// Delete a neuron by ID
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Global neuron ID
    ///
    /// # Returns
    ///
    /// `true` if the neuron was deleted, `false` if it didn't exist
    ///
    pub fn delete_neuron(&mut self, neuron_id: u64) -> BduResult<bool> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        let cortical_idx = npu_lock.get_neuron_cortical_area(neuron_id as u32);
        let cortical_id = cortical_idx.and_then(|idx| self.cortical_idx_to_id.get(&idx).cloned());

        let deleted = npu_lock.delete_neuron(neuron_id as u32);

        if deleted {
            trace!(target: "feagi-bdu", "Deleted neuron {}", neuron_id);

            // CRITICAL: Update StateManager neuron count (for health_check endpoint)
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.subtract_neuron_count(1);
            core_state.subtract_regular_neuron_count(1);
            if let Some(cortical_id) = cortical_id {
                state_manager.subtract_cortical_area_neuron_count(&cortical_id.as_base_64(), 1);
            }

            // Trigger fatigue index recalculation after neuron deletion
            // NOTE: Disabled during genome loading to prevent blocking
            // let _ = self.update_fatigue_index();
        }

        Ok(deleted)
    }

    /// Apply cortical mapping rules (dstmap) to create synapses
    ///
    /// This parses the destination mapping rules from a source area and
    /// creates synapses using the NPU's synaptogenesis functions.
    ///
    /// # Arguments
    ///
    /// * `src_cortical_id` - Source cortical area ID
    ///
    /// # Returns
    ///
    /// Number of synapses created
    ///
    pub fn apply_cortical_mapping(&mut self, src_cortical_id: &CorticalID) -> BduResult<u32> {
        // Get source area
        let src_area = self
            .cortical_areas
            .get(src_cortical_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Source area {} not found", src_cortical_id))
            })?
            .clone();

        // Get dstmap from area properties
        let dstmap = match src_area.properties.get("cortical_mapping_dst") {
            Some(serde_json::Value::Object(map)) if !map.is_empty() => map,
            _ => return Ok(0), // No mappings
        };

        let src_cortical_idx = *self
            .cortical_id_to_idx
            .get(src_cortical_id)
            .ok_or_else(|| BduError::InvalidArea(format!("No index for {}", src_cortical_id)))?;

        let mut total_synapses = 0u32;
        let mut upstream_updates: Vec<(CorticalID, u32)> = Vec::new(); // Collect updates to apply later
                                                                       // One failing mapping must not take the source's other mappings down with it: every
                                                                       // destination is attempted, and the failures are reported together at the end.
        let mut failed_pairs: Vec<String> = Vec::new();

        // Process each destination area using the unified path
        for (dst_cortical_id_str, _rules) in dstmap {
            // Convert string to CorticalID
            let dst_cortical_id = match CorticalID::try_from_base_64(dst_cortical_id_str) {
                Ok(id) => id,
                Err(_) => {
                    warn!(target: "feagi-bdu","Invalid cortical ID format: {}, skipping", dst_cortical_id_str);
                    continue;
                }
            };

            // Verify destination area exists
            if !self.cortical_id_to_idx.contains_key(&dst_cortical_id) {
                warn!(target: "feagi-bdu","Destination area {} not found, skipping", dst_cortical_id);
                continue;
            }

            // Apply cortical mapping for this pair (handles STDP and all morphology rules)
            let synapse_count =
                match self.apply_cortical_mapping_for_pair(src_cortical_id, &dst_cortical_id) {
                    Ok(count) => count,
                    Err(error) => {
                        error!(
                            target: "feagi-bdu",
                            "Mapping {} -> {} was not applied: {}",
                            src_cortical_id,
                            dst_cortical_id,
                            error
                        );
                        failed_pairs.push(format!(
                            "{} -> {}: {}",
                            src_cortical_id, dst_cortical_id, error
                        ));
                        continue;
                    }
                };
            total_synapses += synapse_count as u32;

            // Queue upstream area update for ANY mapping (even if no synapses created)
            // This is critical for memory areas which have mappings but no physical synapses
            upstream_updates.push((dst_cortical_id, src_cortical_idx));
        }

        // Apply all upstream area updates now that NPU borrows are complete
        for (dst_id, src_idx) in upstream_updates {
            self.add_upstream_area(&dst_id, src_idx);
        }

        trace!(
            target: "feagi-bdu",
            "Created {} synapses for area {} via NPU",
            total_synapses,
            src_cortical_id
        );

        // CRITICAL: Update per-area synapse count cache (lock-free for readers)
        // This allows healthcheck endpoints to read counts without NPU lock
        if total_synapses > 0 {
            let mut cache = self.cached_synapse_counts_per_area.write();
            cache
                .entry(*src_cortical_id)
                .or_insert_with(|| AtomicUsize::new(0))
                .fetch_add(total_synapses as usize, Ordering::Relaxed);
        }

        // Update total synapse count cache
        self.cached_synapse_count
            .fetch_add(total_synapses as usize, Ordering::Relaxed);

        // CRITICAL: Update StateManager synapse count (for health_check endpoint)
        if total_synapses > 0 {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.add_synapse_count(total_synapses);
        }

        if !failed_pairs.is_empty() {
            return Err(BduError::Internal(format!(
                "{} of {} mappings from {} were not applied ({} synapses created for the rest): {}",
                failed_pairs.len(),
                dstmap.len(),
                src_cortical_id,
                total_synapses,
                failed_pairs.join("; ")
            )));
        }
        Ok(total_synapses)
    }

    // ======================================================================
    // Neuron Query Methods (Delegates to NPU)
    // ======================================================================

    /// Check if a neuron exists
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - The neuron ID to check
    ///
    /// # Returns
    ///
    /// `true` if the neuron exists in the NPU, `false` otherwise
    ///
    /// # Note
    ///
    /// Returns `false` if NPU is not connected
    ///
    pub fn has_neuron(&self, neuron_id: u64) -> bool {
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                // Check if neuron exists AND is valid (not deleted)
                npu_lock.is_neuron_valid(neuron_id as u32)
            } else {
                false
            }
        } else {
            false
        }
    }

    /// Get total number of active neurons (lock-free cached read with opportunistic update)
    ///
    /// # Returns
    ///
    /// The total number of neurons (from cache)
    ///
    /// # Performance
    ///
    /// This is a lock-free atomic read that never blocks, even during burst processing.
    /// Opportunistically updates cache if NPU is available (non-blocking try_lock).
    ///
    pub fn get_neuron_count(&self) -> usize {
        // Opportunistically update cache if NPU is available (non-blocking)
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.try_lock() {
                let fresh_count = npu_lock.get_neuron_count();
                self.cached_neuron_count
                    .store(fresh_count, Ordering::Relaxed);
            }
            // If NPU is busy, just use cached value
        }

        // Always return cached value (never blocks)
        self.cached_neuron_count.load(Ordering::Relaxed)
    }

    /// Update the cached neuron count (explicit update)
    ///
    /// Use this if you want to force a cache update. Most callers should just
    /// use get_neuron_count() which updates opportunistically.
    ///
    pub fn update_cached_neuron_count(&self) {
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.try_lock() {
                let count = npu_lock.get_neuron_count();
                self.cached_neuron_count.store(count, Ordering::Relaxed);
            }
        }
    }

    /// Record that `created` neurons were created directly on the NPU for an area that was just
    /// emptied (the localized rebuild after a resize bypasses `create_neurons_for_area`, the
    /// usual writer of these counts). Sets the per-area cache and StateManager count to
    /// `created` and adds the neurons to the StateManager totals (the deletion before it
    /// subtracted them).
    pub fn record_area_neurons_rebuilt(&self, cortical_id: &CorticalID, created: usize) {
        self.cached_neuron_counts_per_area
            .write()
            .entry(*cortical_id)
            .or_insert_with(|| AtomicUsize::new(0))
            .store(created, Ordering::Relaxed);
        {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            state_manager.set_cortical_area_neuron_count(&cortical_id.as_base_64(), created);
            let core_state = state_manager.get_core_state();
            core_state.add_neuron_count(created as u32);
            core_state.add_regular_neuron_count(created as u32);
        }
        self.update_cached_neuron_count();
    }

    /// Refresh cached neuron count for a single cortical area from the NPU.
    ///
    /// Returns the refreshed count if successful.
    pub fn refresh_neuron_count_for_area(&self, cortical_id: &CorticalID) -> Option<usize> {
        let npu = self.npu.as_ref()?;
        let cortical_idx = *self.cortical_id_to_idx.get(cortical_id)?;
        let npu_lock = npu.lock().ok()?;
        let count = npu_lock.get_neurons_in_cortical_area(cortical_idx).len();
        drop(npu_lock);

        let mut cache = self.cached_neuron_counts_per_area.write();
        cache
            .entry(*cortical_id)
            .or_insert_with(|| AtomicUsize::new(0))
            .store(count, Ordering::Relaxed);

        // @cursor:critical-path - Keep BV-facing stats in StateManager.
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        state_manager.set_cortical_area_neuron_count(&cortical_id.as_base_64(), count);

        self.update_cached_neuron_count();

        Some(count)
    }

    /// Get total number of synapses (lock-free cached read with opportunistic update)
    ///
    /// # Returns
    ///
    /// The total number of synapses (from cache)
    ///
    /// # Performance
    ///
    /// This is a lock-free atomic read that never blocks, even during burst processing.
    /// Opportunistically updates cache if NPU is available (non-blocking try_lock).
    ///
    pub fn get_synapse_count(&self) -> usize {
        // Opportunistically update cache if NPU is available (non-blocking)
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.try_lock() {
                let fresh_count = npu_lock.get_synapse_count();
                self.cached_synapse_count
                    .store(fresh_count, Ordering::Relaxed);
            }
            // If NPU is busy, just use cached value
        }

        // Always return cached value (never blocks)
        self.cached_synapse_count.load(Ordering::Relaxed)
    }

    /// Set the neuron and synapse totals from what the runtime actually holds.
    ///
    /// For callers that replace NPU contents directly (connectome snapshot import), after
    /// which the add/subtract bookkeeping of earlier builds no longer matches. Regular
    /// neurons and synapses come from the NPU; memory neurons live in the plasticity memory
    /// array, outside the NPU neuron storage, and are counted from its pool. The total
    /// neuron count is regular plus memory, as in the incremental bookkeeping.
    pub fn sync_totals_from_runtime(&self) -> BduResult<()> {
        let (regular, synapses) = match self.npu.as_ref() {
            Some(npu) => {
                let npu_lock = npu
                    .lock()
                    .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
                (npu_lock.get_neuron_count(), npu_lock.get_synapse_count())
            }
            None => (0, 0),
        };
        #[cfg(feature = "plasticity")]
        let memory = match self.plasticity_executor.as_ref() {
            Some(executor) => executor
                .lock()
                .map_err(|_| BduError::Internal("Failed to lock PlasticityExecutor".to_string()))?
                .memory_pool_snapshot()
                .map(|pool| pool.pool_in_use)
                .unwrap_or(0),
            None => 0,
        };
        #[cfg(not(feature = "plasticity"))]
        let memory = 0usize;

        self.cached_neuron_count.store(regular, Ordering::Relaxed);
        self.cached_synapse_count.store(synapses, Ordering::Relaxed);

        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        let core_state = state_manager.get_core_state();
        core_state.set_regular_neuron_count(regular as u32);
        core_state.set_memory_neuron_count(memory as u32);
        core_state.set_neuron_count((regular + memory) as u32);
        core_state.set_synapse_count(synapses as u32);
        Ok(())
    }

    /// Update the cached synapse count (explicit update)
    ///
    /// Use this if you want to force a cache update. Most callers should just
    /// use get_synapse_count() which updates opportunistically.
    ///
    pub fn update_cached_synapse_count(&self) {
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.try_lock() {
                let count = npu_lock.get_synapse_count();
                self.cached_synapse_count.store(count, Ordering::Relaxed);
            }
        }
    }

    /// Update all cached stats (neuron and synapse counts)
    ///
    /// This is called automatically when NPU is connected and can be called
    /// explicitly if you want to force a cache refresh.
    ///
    pub fn update_all_cached_stats(&self) {
        self.update_cached_neuron_count();
        self.update_cached_synapse_count();
    }

    /// Get neuron coordinates (x, y, z)
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - The neuron ID to query
    ///
    /// # Returns
    ///
    /// Coordinates as (x, y, z), or (0, 0, 0) if neuron doesn't exist or NPU not connected
    ///
    pub fn get_neuron_coordinates(&self, neuron_id: u64) -> (u32, u32, u32) {
        // Memory neurons live in the plasticity MemoryNeuronArray, not the NPU dense neuron array.
        // Do not take the NPU mutex here: synapse inspector paths (`peer_cortical_voxel_fields`)
        // resolve cortical idx via the plasticity lock first, then coordinates. The burst thread
        // holds NPU while notifying plasticity — taking NPU after plasticity would deadlock.
        #[cfg(feature = "plasticity")]
        {
            if feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(neuron_id as u32) {
                return (0, 0, 0);
            }
        }
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                npu_lock
                    .get_neuron_coordinates(neuron_id as u32)
                    .unwrap_or((0, 0, 0))
            } else {
                (0, 0, 0)
            }
        } else {
            (0, 0, 0)
        }
    }

    /// Get the cortical area index for a neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - The neuron ID to query
    ///
    /// # Returns
    ///
    /// Cortical area index, or 0 if neuron doesn't exist or NPU not connected
    ///
    pub fn get_neuron_cortical_idx(&self, neuron_id: u64) -> u32 {
        self.get_neuron_cortical_idx_opt(neuron_id).unwrap_or(0)
    }

    /// Cortical area index for a neuron, or `None` if the neuron slot is invalid / NPU unavailable.
    ///
    /// Memory neurons (global ids in `50_000_000..=99_999_999`) are not stored in the dense
    /// [`NeuronArray`] index space; their cortical membership is resolved via the plasticity
    /// [`MemoryNeuronArray`] when the plasticity feature is enabled.
    pub fn get_neuron_cortical_idx_opt(&self, neuron_id: u64) -> Option<u32> {
        #[cfg(feature = "plasticity")]
        {
            if feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(neuron_id as u32) {
                return self.memory_neuron_cortical_idx_opt(neuron_id as u32);
            }
        }
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                npu_lock.get_neuron_cortical_area(neuron_id as u32)
            } else {
                None
            }
        } else {
            None
        }
    }

    /// Resolve cortical index for a memory-neuron global id through the plasticity executor.
    #[cfg(feature = "plasticity")]
    fn memory_neuron_cortical_idx_opt(&self, neuron_id: u32) -> Option<u32> {
        let exec = self.get_plasticity_executor()?;
        let guard = exec.lock().ok()?;
        guard
            .memory_neuron_detail(neuron_id)
            .map(|d| d.cortical_area_idx)
    }

    /// Get all neuron IDs in a specific cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID (string)
    ///
    /// # Returns
    ///
    /// Vec of neuron IDs in the area, or empty vec if area doesn't exist or NPU not connected
    ///
    pub fn get_neurons_in_area(&self, cortical_id: &CorticalID) -> Vec<u64> {
        // Get cortical_idx from cortical_id
        let cortical_idx = match self.cortical_id_to_idx.get(cortical_id) {
            Some(idx) => *idx,
            None => return Vec::new(),
        };

        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                // Convert Vec<u32> to Vec<u64>
                npu_lock
                    .get_neurons_in_cortical_area(cortical_idx)
                    .into_iter()
                    .map(|id| id as u64)
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    }

    /// Get all outgoing synapses from a source neuron
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - The source neuron ID
    ///
    /// # Returns
    ///
    /// Vec of (target_neuron_id, weight, psp, synapse_type), or empty if NPU not connected
    ///
    pub fn get_outgoing_synapses(&self, source_neuron_id: u64) -> Vec<(u32, f32, f32, u8)> {
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                npu_lock.get_outgoing_synapses(source_neuron_id as u32)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    }

    /// Get all incoming synapses to a target neuron
    ///
    /// # Arguments
    ///
    /// * `target_neuron_id` - The target neuron ID
    ///
    /// # Returns
    ///
    /// Vec of (source_neuron_id, weight, psp, synapse_type), or empty if NPU not connected
    ///
    pub fn get_incoming_synapses(&self, target_neuron_id: u64) -> Vec<(u32, f32, f32, u8)> {
        if let Some(ref npu) = self.npu {
            if let Ok(npu_lock) = npu.lock() {
                npu_lock.get_incoming_synapses(target_neuron_id as u32)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    }

    /// Outgoing synapses with edge flags and modulation group:
    /// `(target, weight, psp, synapse_type, edge_flags, modulation_group)`.
    pub fn get_outgoing_synapses_detailed(
        &self,
        source_neuron_id: u64,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        match self.npu.as_ref().and_then(|n| n.lock().ok()) {
            Some(g) => g.get_outgoing_synapses_detailed(source_neuron_id as u32),
            None => Vec::new(),
        }
    }

    /// Incoming synapses with edge flags and modulation group:
    /// `(source, weight, psp, synapse_type, edge_flags, modulation_group)`.
    pub fn get_incoming_synapses_detailed(
        &self,
        target_neuron_id: u64,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        match self.npu.as_ref().and_then(|n| n.lock().ok()) {
            Some(g) => g.get_incoming_synapses_detailed(target_neuron_id as u32),
            None => Vec::new(),
        }
    }

    /// Batch form of [`Self::get_incoming_synapses_detailed`]: one synapse-store scan for the
    /// whole set of target ids. Returns `target -> [(source, weight, psp, type, flags, group)]`.
    pub fn get_incoming_synapses_detailed_batch(
        &self,
        target_neuron_ids: &[u32],
    ) -> feagi_npu_burst_engine::npu::IncomingSynapsesByTarget {
        match self.npu.as_ref().and_then(|n| n.lock().ok()) {
            Some(g) => g.get_incoming_synapses_detailed_batch(target_neuron_ids),
            None => std::collections::HashMap::new(),
        }
    }

    /// Get neuron count for a specific cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID (string)
    ///
    /// # Returns
    ///
    /// Number of neurons in the area, or 0 if area doesn't exist or NPU not connected
    ///
    /// Get neuron count for a specific cortical area (lock-free cached read)
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// The number of neurons in the area (from cache, never blocks on NPU lock)
    ///
    /// # Performance
    ///
    /// This is a lock-free atomic read that never blocks, even during burst processing.
    /// Count is maintained in ConnectomeManager and updated when neurons are created/deleted.
    ///
    pub fn get_neuron_count_in_area(&self, cortical_id: &CorticalID) -> usize {
        let is_memory_area = self
            .cortical_areas
            .get(cortical_id)
            .and_then(|area| feagi_evolutionary::extract_memory_properties(&area.properties))
            .is_some();

        if is_memory_area {
            // @cursor:critical-path - MemoryNeuronArray is the single source of truth for
            // per-area memory neuron counts (ST + LT). LTM bridge twins live in the NPU but are
            // auxiliary and must not inflate this count.
            #[cfg(feature = "plasticity")]
            if let Some(count) = self.active_memory_neuron_count_from_plasticity(cortical_id) {
                return count;
            }

            // Plasticity unavailable: use event-driven StateManager cache only.
            return StateManager::instance()
                .try_read()
                .and_then(|state_manager| {
                    state_manager
                        .get_cortical_area_stats(&cortical_id.as_base_64())
                        .map(|stats| stats.neuron_count)
                })
                .unwrap_or(0);
        }

        // CRITICAL: Read from cache (lock-free) - never query NPU for healthcheck endpoints
        let cache = self.cached_neuron_counts_per_area.read();
        cache
            .get(cortical_id)
            .map(|count| count.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// Active memory-neuron count for a memory cortical area from the plasticity layer.
    #[cfg(feature = "plasticity")]
    fn active_memory_neuron_count_from_plasticity(
        &self,
        cortical_id: &CorticalID,
    ) -> Option<usize> {
        let cortical_idx = self.cortical_id_to_idx.get(cortical_id)?;
        let exec = self.get_plasticity_executor()?;
        let guard = exec.lock().ok()?;
        let runtime = guard.memory_cortical_area_runtime_info(*cortical_idx)?;
        Some(runtime.active_memory_neuron_count())
    }

    /// Get all cortical areas that have neurons
    ///
    /// # Returns
    ///
    /// Vec of (cortical_id, neuron_count) for areas with at least one neuron
    ///
    pub fn get_populated_areas(&self) -> Vec<(String, usize)> {
        let mut result = Vec::new();

        for cortical_id in self.cortical_areas.keys() {
            let count = self.get_neuron_count_in_area(cortical_id);
            if count > 0 {
                result.push((cortical_id.to_string(), count));
            }
        }

        result
    }

    /// Check if a cortical area has any neurons
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// `true` if the area has at least one neuron, `false` otherwise
    ///
    pub fn is_area_populated(&self, cortical_id: &CorticalID) -> bool {
        self.get_neuron_count_in_area(cortical_id) > 0
    }

    /// Get total synapse count for a specific cortical area (outgoing only) - lock-free cached read
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// Total number of outgoing synapses from neurons in this area (from cache, never blocks on NPU lock)
    ///
    /// # Performance
    ///
    /// This is a lock-free atomic read that never blocks, even during burst processing.
    /// Count is maintained in ConnectomeManager and updated when synapses are created/deleted.
    ///
    pub fn get_synapse_count_in_area(&self, cortical_id: &CorticalID) -> usize {
        // CRITICAL: Read from cache (lock-free) - never query NPU for healthcheck endpoints
        let cache = self.cached_synapse_counts_per_area.read();
        cache
            .get(cortical_id)
            .map(|count| count.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// Get total incoming synapse count for a specific cortical area.
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// Total number of incoming synapses targeting neurons in this area.
    pub fn get_incoming_synapse_count_in_area(&self, cortical_id: &CorticalID) -> usize {
        self.area_synapse_counts(cortical_id)
            .map(|(incoming, _)| incoming)
            .unwrap_or(0)
    }

    /// `(incoming, outgoing)` synapse counts for an area, counted from the NPU's synapse
    /// storage so synapses that bypassed the stats counters (snapshot import,
    /// synaptogenesis, plasticity) are included. The StateManager stats cache is refreshed
    /// with the counted values; it is only used as a fallback when the NPU is unavailable.
    fn area_synapse_counts(&self, cortical_id: &CorticalID) -> Option<(usize, usize)> {
        let cortical_idx = *self.cortical_id_to_idx.get(cortical_id)?;
        let cortical_id_b64 = cortical_id.as_base_64();

        let counted = self.npu.as_ref().and_then(|npu| {
            npu.lock()
                .ok()
                .map(|npu| npu.get_cortical_area_synapse_counts(cortical_idx))
        });

        // `read()` rather than `try_read()`: nothing in the runtime holds the StateManager
        // write lock, and `try_read()` returns `None` whenever a writer is merely queued,
        // which would silently skip the cache refresh.
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        match counted {
            Some((incoming, outgoing)) => {
                state_manager.set_cortical_area_synapse_counts(
                    &cortical_id_b64,
                    incoming,
                    outgoing,
                );
                Some((incoming, outgoing))
            }
            None => state_manager
                .get_cortical_area_stats(&cortical_id_b64)
                .map(|stats| (stats.incoming_synapse_count, stats.outgoing_synapse_count)),
        }
    }

    /// `(incoming, outgoing)` synapse counts for one area, computed once (one synapse scan).
    /// Use this instead of calling both `get_incoming_synapse_count_in_area` and
    /// `get_outgoing_synapse_count_in_area`, which would scan twice. `(0, 0)` when unknown.
    pub fn get_synapse_counts_in_area(&self, cortical_id: &CorticalID) -> (usize, usize) {
        self.area_synapse_counts(cortical_id).unwrap_or((0, 0))
    }

    /// `(incoming, outgoing)` synapse counts for EVERY area, from one NPU lock and one scan
    /// of the synapse storage. Refreshes the StateManager stats cache for each area like the
    /// single-area path, and falls back to that cache when the NPU is unavailable. Areas
    /// without a count are absent from the map (callers treat them as `(0, 0)`).
    pub fn get_all_area_synapse_counts(&self) -> HashMap<CorticalID, (usize, usize)> {
        let counted = self.npu.as_ref().and_then(|npu| {
            npu.lock()
                .ok()
                .map(|npu| npu.get_all_cortical_area_synapse_counts())
        });

        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        let mut result = HashMap::with_capacity(self.cortical_id_to_idx.len());
        for (cortical_id, cortical_idx) in self.cortical_id_to_idx.iter() {
            let cortical_id_b64 = cortical_id.as_base_64();
            let entry = match &counted {
                Some(all) => {
                    let (incoming, outgoing) = all.get(cortical_idx).copied().unwrap_or((0, 0));
                    state_manager.set_cortical_area_synapse_counts(
                        &cortical_id_b64,
                        incoming,
                        outgoing,
                    );
                    Some((incoming, outgoing))
                }
                None => state_manager
                    .get_cortical_area_stats(&cortical_id_b64)
                    .map(|stats| (stats.incoming_synapse_count, stats.outgoing_synapse_count)),
            };
            if let Some(entry) = entry {
                result.insert(*cortical_id, entry);
            }
        }
        result
    }

    /// Genome-expressed synapses among the given cortical areas, counted from the NPU's
    /// synapse storage in one pass under one NPU lock (not the cached total, which can be
    /// stale). A synapse counts only when its source and target are both regular neurons in
    /// the set; synapses touching memory neurons and synapses leaving the set are excluded.
    /// Areas without a cortical index are skipped. Returns `None` when no NPU is attached or
    /// its lock is poisoned.
    pub fn count_genome_synapses_within(&self, cortical_ids: &[CorticalID]) -> Option<usize> {
        let indices: Vec<u32> = cortical_ids
            .iter()
            .filter_map(|id| self.cortical_id_to_idx.get(id).copied())
            .collect();
        let npu = self.npu.as_ref()?;
        let npu = npu.lock().ok()?;
        Some(npu.count_genome_synapses_within_areas(&indices))
    }

    /// Get total outgoing synapse count for a specific cortical area.
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// Total number of outgoing synapses originating from neurons in this area.
    pub fn get_outgoing_synapse_count_in_area(&self, cortical_id: &CorticalID) -> usize {
        self.area_synapse_counts(cortical_id)
            .map(|(_, outgoing)| outgoing)
            .unwrap_or(0)
    }

    /// Check if two neurons are connected (source → target)
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - The source neuron ID
    /// * `target_neuron_id` - The target neuron ID
    ///
    /// # Returns
    ///
    /// `true` if there is a synapse from source to target, `false` otherwise
    ///
    pub fn are_neurons_connected(&self, source_neuron_id: u64, target_neuron_id: u64) -> bool {
        let synapses = self.get_outgoing_synapses(source_neuron_id);
        synapses
            .iter()
            .any(|(target, _, _, _)| *target == target_neuron_id as u32)
    }

    /// Get connection strength (weight) between two neurons
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - The source neuron ID
    /// * `target_neuron_id` - The target neuron ID
    ///
    /// # Returns
    ///
    /// Synapse weight (`f32`), or None if no connection exists
    ///
    pub fn get_connection_weight(
        &self,
        source_neuron_id: u64,
        target_neuron_id: u64,
    ) -> Option<f32> {
        let synapses = self.get_outgoing_synapses(source_neuron_id);
        synapses
            .iter()
            .find(|(target, _, _, _)| *target == target_neuron_id as u32)
            .map(|(_, weight, _, _)| *weight)
    }

    /// Get connectivity statistics for a cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// (neuron_count, total_synapses, avg_synapses_per_neuron)
    ///
    pub fn get_area_connectivity_stats(&self, cortical_id: &CorticalID) -> (usize, usize, f32) {
        let neurons = self.get_neurons_in_area(cortical_id);
        let neuron_count = neurons.len();

        if neuron_count == 0 {
            return (0, 0, 0.0);
        }

        let mut total_synapses = 0;
        for neuron_id in neurons {
            total_synapses += self.get_outgoing_synapses(neuron_id).len();
        }

        let avg_synapses = total_synapses as f32 / neuron_count as f32;

        (neuron_count, total_synapses, avg_synapses)
    }

    /// Get the cortical area ID (string) for a neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - The neuron ID
    ///
    /// # Returns
    ///
    /// The cortical area ID, or None if neuron doesn't exist
    ///
    pub fn get_neuron_cortical_id(&self, neuron_id: u64) -> Option<CorticalID> {
        let cortical_idx = self.get_neuron_cortical_idx_opt(neuron_id)?;
        self.cortical_idx_to_id.get(&cortical_idx).copied()
    }

    /// Get neuron density (neurons per voxel) for a cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - The cortical area ID
    ///
    /// # Returns
    ///
    /// Neuron density (neurons per voxel), or 0.0 if area doesn't exist
    ///
    pub fn get_neuron_density(&self, cortical_id: &CorticalID) -> f32 {
        let area = match self.cortical_areas.get(cortical_id) {
            Some(a) => a,
            None => return 0.0,
        };

        let neuron_count = self.get_neuron_count_in_area(cortical_id);
        let volume = area.dimensions.width * area.dimensions.height * area.dimensions.depth;

        if volume == 0 {
            return 0.0;
        }

        neuron_count as f32 / volume as f32
    }

    /// Get all cortical areas with connectivity statistics
    ///
    /// # Returns
    ///
    /// Vec of (cortical_id, neuron_count, synapse_count, density)
    ///
    pub fn get_all_area_stats(&self) -> Vec<(String, usize, usize, f32)> {
        let mut stats = Vec::new();

        for cortical_id in self.cortical_areas.keys() {
            let neuron_count = self.get_neuron_count_in_area(cortical_id);
            let synapse_count = self.get_synapse_count_in_area(cortical_id);
            let density = self.get_neuron_density(cortical_id);

            stats.push((
                cortical_id.to_string(),
                neuron_count,
                synapse_count,
                density,
            ));
        }

        stats
    }

    // ======================================================================
    // Configuration
    // ======================================================================

    /// Get the configuration
    pub fn get_config(&self) -> &ConnectomeConfig {
        &self.config
    }

    /// Update configuration
    pub fn set_config(&mut self, config: ConnectomeConfig) {
        self.config = config;
    }

    // ======================================================================
    // Genome I/O
    // ======================================================================

    /// Ensure core cortical areas (_death, _power, _fatigue, _pain, _pleasure, _fear, _hope) exist
    ///
    /// Core areas are required for brain operation:
    /// - `_death` (cortical_idx=0): Manages neuron death and cleanup
    /// - `_power` (cortical_idx=1): Provides power injection for burst engine
    /// - `_fatigue` (cortical_idx=2): Monitors brain fatigue and triggers sleep mode
    /// - `_pain` (cortical_idx=3): Pain signal processing
    /// - `_pleasure` (cortical_idx=4): Pleasure signal processing
    /// - `_fear` (cortical_idx=5): Fear signal processing
    /// - `_hope` (cortical_idx=6): Hope signal processing
    ///
    /// If any core area is missing from the genome, it will be automatically created
    /// with default properties (1x1x1 dimensions, minimal configuration).
    ///
    /// # Returns
    ///
    /// * `Ok(())` if all core areas exist or were successfully created
    /// * `Err(BduError)` if creation fails
    pub fn ensure_core_cortical_areas(&mut self) -> BduResult<()> {
        info!(target: "feagi-bdu", "🔧 [CORE-AREA] Ensuring core cortical areas exist...");

        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalArea, CorticalAreaDimensions, CorticalAreaType,
        };

        // Core areas are always 1x1x1 as per requirements
        let core_dimensions = CorticalAreaDimensions::new(1, 1, 1).map_err(|e| {
            BduError::Internal(format!("Failed to create core area dimensions: {}", e))
        })?;

        // Default position for core areas (origin)
        let core_position = (0, 0, 0).into();

        // Check and create _death (cortical_idx=0)
        let death_id = CoreCorticalType::Death.to_cortical_id();
        if !self.cortical_areas.contains_key(&death_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _death area (cortical_idx=0)");
            let death_area = CorticalArea::new(
                death_id,
                0, // Will be overridden by add_cortical_area to 0
                "_death".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Death),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _death area: {}", e)))?;
            match self.add_cortical_area(death_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _death area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _death area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _death area already exists");
        }

        // Check and create _power (cortical_idx=1)
        let power_id = CoreCorticalType::Power.to_cortical_id();
        if !self.cortical_areas.contains_key(&power_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _power area (cortical_idx=1)");
            let power_area = CorticalArea::new(
                power_id,
                1, // Will be overridden by add_cortical_area to 1
                "_power".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Power),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _power area: {}", e)))?;
            match self.add_cortical_area(power_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _power area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _power area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _power area already exists");
        }

        // Check and create _fatigue (cortical_idx=2)
        let fatigue_id = CoreCorticalType::Fatigue.to_cortical_id();
        let pain_id = CoreCorticalType::Pain.to_cortical_id();
        let pleasure_id = CoreCorticalType::Pleasure.to_cortical_id();
        let fear_id = CoreCorticalType::Fear.to_cortical_id();
        let hope_id = CoreCorticalType::Hope.to_cortical_id();
        if !self.cortical_areas.contains_key(&fatigue_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _fatigue area (cortical_idx=2)");
            let fatigue_area = CorticalArea::new(
                fatigue_id,
                2, // Will be overridden by add_cortical_area to 2
                "_fatigue".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Fatigue),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _fatigue area: {}", e)))?;
            match self.add_cortical_area(fatigue_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _fatigue area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _fatigue area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _fatigue area already exists");
        }

        // Check and create _pain (cortical_idx=3)
        if !self.cortical_areas.contains_key(&pain_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _pain area (cortical_idx=3)");
            let pain_area = CorticalArea::new(
                pain_id,
                3, // Will be overridden by add_cortical_area to 3
                "_pain".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Pain),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _pain area: {}", e)))?;
            match self.add_cortical_area(pain_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _pain area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _pain area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _pain area already exists");
        }

        // Check and create _pleasure (cortical_idx=4)
        if !self.cortical_areas.contains_key(&pleasure_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _pleasure area (cortical_idx=4)");
            let pleasure_area = CorticalArea::new(
                pleasure_id,
                4, // Will be overridden by add_cortical_area to 4
                "_pleasure".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Pleasure),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _pleasure area: {}", e)))?;
            match self.add_cortical_area(pleasure_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _pleasure area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _pleasure area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _pleasure area already exists");
        }

        // Check and create _fear (cortical_idx=5)
        if !self.cortical_areas.contains_key(&fear_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _fear area (cortical_idx=5)");
            let fear_area = CorticalArea::new(
                fear_id,
                5, // Will be overridden by add_cortical_area to 5
                "_fear".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Fear),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _fear area: {}", e)))?;
            match self.add_cortical_area(fear_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _fear area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _fear area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _fear area already exists");
        }

        // Check and create _hope (cortical_idx=6)
        if !self.cortical_areas.contains_key(&hope_id) {
            info!(target: "feagi-bdu", "🔧 [CORE-AREA] Creating missing _hope area (cortical_idx=6)");
            let hope_area = CorticalArea::new(
                hope_id,
                6, // Will be overridden by add_cortical_area to 6
                "_hope".to_string(),
                core_dimensions,
                core_position,
                CorticalAreaType::Core(CoreCorticalType::Hope),
            )
            .map_err(|e| BduError::Internal(format!("Failed to create _hope area: {}", e)))?;
            match self.add_cortical_area(hope_area) {
                Ok(idx) => {
                    info!(target: "feagi-bdu", "  ✅ Created _hope area with cortical_idx={}", idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ Failed to add _hope area: {}", e);
                    return Err(e);
                }
            }
        } else {
            info!(target: "feagi-bdu", "  ✓ _hope area already exists");
        }

        info!(target: "feagi-bdu", "🔧 [CORE-AREA] Core area check complete");
        Ok(())
    }

    /// Save the connectome as a genome JSON
    ///
    /// **DEPRECATED**: This method produces incomplete hierarchical format v2.1 without morphologies/physiology.
    /// Use `GenomeService::save_genome()` instead, which produces complete flat format v3.0.
    ///
    /// This method is kept only for legacy tests. Production code MUST use GenomeService.
    ///
    /// # Arguments
    ///
    /// * `genome_id` - Optional custom genome ID (generates timestamp-based ID if None)
    /// * `genome_title` - Optional custom genome title
    ///
    /// # Returns
    ///
    /// JSON string representation of the genome (hierarchical v2.1, incomplete)
    ///
    #[deprecated(
        note = "Use GenomeService::save_genome() instead. This produces incomplete v2.1 format without morphologies/physiology."
    )]
    #[allow(deprecated)]
    pub fn save_genome_to_json(
        &self,
        genome_id: Option<String>,
        genome_title: Option<String>,
    ) -> BduResult<String> {
        // Build parent map from brain region hierarchy
        let mut brain_regions_with_parents = std::collections::HashMap::new();

        for region_id in self.brain_regions.get_all_region_ids() {
            if let Some(region) = self.brain_regions.get_region(region_id) {
                let parent_id = self
                    .brain_regions
                    .get_parent(region_id)
                    .map(|s| s.to_string());
                brain_regions_with_parents
                    .insert(region_id.to_string(), (region.clone(), parent_id));
            }
        }

        // Generate and return JSON
        Ok(feagi_evolutionary::GenomeSaver::save_to_json(
            &self.cortical_areas,
            &brain_regions_with_parents,
            genome_id,
            genome_title,
        )?)
    }

    // Load genome from file and develop brain
    //
    // This was a high-level convenience method that:
    // 1. Loads genome from JSON file
    // 2. Prepares for new genome (clears existing state)
    // 3. Runs neuroembryogenesis to develop the brain
    //
    // # Arguments
    //
    // * `genome_path` - Path to genome JSON file
    //
    // # Returns
    //
    // Development progress information
    //
    // NOTE: load_from_genome_file() and load_from_genome() have been REMOVED.
    // All genome loading must now go through GenomeService::load_genome() which:
    // - Stores RuntimeGenome for persistence
    // - Updates genome metadata
    // - Provides async/await support
    // - Includes timeout protection
    // - Ensures core cortical areas exist
    //
    // See: feagi-services/src/impls/genome_service_impl.rs::load_genome()

    /// Prepare for loading a new genome
    ///
    /// Clears all existing cortical areas, brain regions, and resets state.
    /// This is typically called before loading a new genome.
    ///
    pub fn prepare_for_new_genome(&mut self) -> BduResult<()> {
        info!(target: "feagi-bdu","Preparing for new genome (clearing existing state)");

        // Clear cortical areas
        self.cortical_areas.clear();
        self.cortical_id_to_idx.clear();
        self.cortical_idx_to_id.clear();
        // CRITICAL: Reserve 0..=6 for invariant core areas.
        self.next_cortical_idx = 7;
        info!("🔧 [BRAIN-RESET] Cortical mapping cleared, next_cortical_idx reset to 7 (reserves 0=_death, 1=_power, 2=_fatigue, 3=_pain, 4=_pleasure, 5=_fear, 6=_hope)");

        // Clear brain regions
        self.brain_regions = BrainRegionHierarchy::new();

        // Drop memory neurons and memory-area registrations. Their cortical indexes belong
        // to the previous index map, which the reset above invalidates.
        #[cfg(feature = "plasticity")]
        if let Some(executor) = self.plasticity_executor.as_ref() {
            executor
                .lock()
                .map_err(|_| {
                    BduError::Internal(
                        "Failed to lock PlasticityExecutor for memory state reset".to_string(),
                    )
                })?
                .reset_all_memory_state()
                .map_err(BduError::Internal)?;
        }

        // Reset NPU runtime state to prevent old neurons/synapses from leaking into the next genome.
        if let Some(ref npu) = self.npu {
            let mut npu_lock = npu
                .lock()
                .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
            npu_lock
                .reset_for_new_genome()
                .map_err(|e| BduError::Internal(format!("Failed to reset NPU: {}", e)))?;
        }

        // Zero the neuron/synapse totals. Build paths only add and subtract, so without
        // this the totals of the previous genome would be added to those of the next one.
        // This must run after the memory reset above, which subtracts from the same counters.
        {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.set_neuron_count(0);
            core_state.set_regular_neuron_count(0);
            core_state.set_memory_neuron_count(0);
            core_state.set_synapse_count(0);
            state_manager.clear_cortical_area_stats();
        }
        self.cached_neuron_count.store(0, Ordering::Relaxed);
        self.cached_synapse_count.store(0, Ordering::Relaxed);
        self.cached_neuron_counts_per_area.write().clear();
        self.cached_synapse_counts_per_area.write().clear();

        info!(target: "feagi-bdu","✅ Connectome cleared and ready for new genome");
        Ok(())
    }

    /// Calculate and resize memory for a genome
    ///
    /// Analyzes the genome to determine memory requirements and
    /// prepares the NPU for the expected neuron/synapse counts.
    ///
    /// # Arguments
    ///
    /// * `genome` - Genome to analyze for memory requirements
    ///
    pub fn resize_for_genome(
        &mut self,
        genome: &feagi_evolutionary::RuntimeGenome,
    ) -> BduResult<()> {
        // Store morphologies from genome
        self.morphology_registry = genome.morphologies.clone();
        info!(target: "feagi-bdu", "Stored {} morphologies from genome", self.morphology_registry.count());

        // Calculate required capacity from genome stats
        let required_neurons = genome.stats.innate_neuron_count;
        let required_synapses = genome.stats.innate_synapse_count;

        info!(target: "feagi-bdu",
            "Genome requires: {} neurons, {} synapses",
            required_neurons,
            required_synapses
        );

        // Calculate total voxels from all cortical areas
        let mut total_voxels = 0;
        for area in genome.cortical_areas.values() {
            total_voxels += area.dimensions.width * area.dimensions.height * area.dimensions.depth;
        }

        info!(target: "feagi-bdu",
            "Genome has {} cortical areas with {} total voxels",
            genome.cortical_areas.len(),
            total_voxels
        );

        // TODO: Resize NPU if needed
        // For now, we assume NPU has sufficient capacity
        // In the future, we may want to dynamically resize the NPU based on genome requirements

        Ok(())
    }

    // ========================================================================
    // SYNAPSE OPERATIONS
    // ========================================================================

    /// Create a synapse between two neurons
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - Source neuron ID
    /// * `target_neuron_id` - Target neuron ID
    /// * `weight` - Synapse weight (`f32`)
    /// * `psp` - Synapse PSP (`f32`)
    /// * `synapse_type` - Synapse type (0=excitatory, 1=inhibitory)
    ///
    /// # Returns
    ///
    /// `Ok(())` if synapse created successfully
    ///
    pub fn create_synapse(
        &mut self,
        source_neuron_id: u64,
        target_neuron_id: u64,
        weight: f32,
        psp: f32,
        synapse_type: u8,
    ) -> BduResult<()> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        // Verify both neurons exist
        let source_exists = (source_neuron_id as u32) < npu_lock.get_neuron_count() as u32;
        let target_exists = (target_neuron_id as u32) < npu_lock.get_neuron_count() as u32;

        if !source_exists {
            return Err(BduError::InvalidNeuron(format!(
                "Source neuron {} not found",
                source_neuron_id
            )));
        }
        if !target_exists {
            return Err(BduError::InvalidNeuron(format!(
                "Target neuron {} not found",
                target_neuron_id
            )));
        }

        // Create synapse via NPU
        let syn_type = if synapse_type == 0 {
            feagi_npu_neural::synapse::SynapseType::Excitatory
        } else {
            feagi_npu_neural::synapse::SynapseType::Inhibitory
        };

        let synapse_idx = npu_lock
            .add_synapse(
                NeuronId(source_neuron_id as u32),
                NeuronId(target_neuron_id as u32),
                feagi_npu_neural::types::SynapticWeight(weight),
                feagi_npu_neural::types::SynapticPsp(psp),
                syn_type,
                0,
                1,
            )
            .map_err(|e| BduError::Internal(format!("Failed to create synapse: {}", e)))?;

        debug!(target: "feagi-bdu", "Created synapse: {} -> {} (weight: {}, psp: {}, type: {}, idx: {})",
            source_neuron_id, target_neuron_id, weight, psp, synapse_type, synapse_idx);

        let source_cortical_idx = npu_lock.get_neuron_cortical_area(source_neuron_id as u32);
        let target_cortical_idx = npu_lock.get_neuron_cortical_area(target_neuron_id as u32);
        let source_cortical_id =
            source_cortical_idx.and_then(|idx| self.cortical_idx_to_id.get(&idx).cloned());
        let target_cortical_id =
            target_cortical_idx.and_then(|idx| self.cortical_idx_to_id.get(&idx).cloned());

        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        let core_state = state_manager.get_core_state();
        core_state.add_synapse_count(1);
        if let Some(cortical_id) = source_cortical_id {
            state_manager.add_cortical_area_outgoing_synapses(&cortical_id.as_base_64(), 1);
        }
        if let Some(cortical_id) = target_cortical_id {
            state_manager.add_cortical_area_incoming_synapses(&cortical_id.as_base_64(), 1);
        }

        // Trigger fatigue index recalculation after synapse creation
        // NOTE: Disabled during genome loading to prevent blocking
        // let _ = self.update_fatigue_index();

        Ok(())
    }

    /// Synchronize cortical area flags with NPU
    /// This should be called after adding/updating cortical areas, and after anything that
    /// replaces the NPU's propagation engine (a connectome snapshot apply or a genome reset),
    /// because the per-area flags (PSP uniformity, MP-driven PSP, baseline PSC, degeneration)
    /// live in that engine and are rebuilt only from here.
    pub fn sync_cortical_area_flags_to_npu(&self) -> BduResult<()> {
        if let Some(ref npu) = self.npu {
            if let Ok(mut npu_lock) = npu.lock() {
                // Build psp_uniform_distribution flags map
                let mut psp_uniform_flags = ahash::AHashMap::new();
                let mut mp_driven_psp_flags = ahash::AHashMap::new();
                let mut postsynaptic_current_flags = ahash::AHashMap::new();
                let mut degeneration_flags = ahash::AHashMap::new();

                for (cortical_id, area) in &self.cortical_areas {
                    // An absent property means the area type's default (see
                    // `default_psp_uniform_distribution`).
                    let psp_uniform = area
                        .get_property(PSP_UNIFORM_DISTRIBUTION_KEY)
                        .and_then(|v| v.as_bool())
                        .unwrap_or_else(|| default_psp_uniform_distribution(&area.cortical_type));
                    psp_uniform_flags.insert(*cortical_id, psp_uniform);

                    // Get mp_driven_psp flag (default to false)
                    let mp_driven_psp = area
                        .get_property("mp_driven_psp")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    mp_driven_psp_flags.insert(*cortical_id, mp_driven_psp);

                    // Store configured baseline PSP for reset-time restoration.
                    let postsynaptic_current = area
                        .get_property("postsynaptic_current")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0) as f32;
                    postsynaptic_current_flags.insert(*cortical_id, postsynaptic_current);

                    // Get degeneration coefficient (default 0.0 = disabled)
                    let degeneration = area
                        .get_property("degeneration")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32;
                    if degeneration > 0.0 {
                        degeneration_flags.insert(*cortical_id, degeneration);
                    }
                }

                // Update NPU with flags
                npu_lock.set_psp_uniform_distribution_flags(psp_uniform_flags);
                npu_lock.set_mp_driven_psp_flags(mp_driven_psp_flags);
                npu_lock.set_postsynaptic_current_flags(postsynaptic_current_flags);
                npu_lock.set_degeneration_flags(degeneration_flags);

                trace!(
                    target: "feagi-bdu",
                    "Synchronized cortical area flags to NPU ({} areas)",
                    self.cortical_areas.len()
                );
            }
        }

        Ok(())
    }

    /// Get synapse information between two neurons
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - Source neuron ID
    /// * `target_neuron_id` - Target neuron ID
    ///
    /// # Returns
    ///
    /// `Some((weight, psp, type))` if synapse exists, `None` otherwise
    ///
    pub fn get_synapse(
        &self,
        source_neuron_id: u64,
        target_neuron_id: u64,
    ) -> Option<(f32, f32, u8)> {
        // Get NPU
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;

        // Use get_incoming_synapses and filter by source
        // (This does O(n) scan of synapse_array, but works even when propagation engine isn't updated)
        let incoming = npu_lock.get_incoming_synapses(target_neuron_id as u32);

        // Find the synapse from our specific source
        for (source_id, weight, psp, synapse_type) in incoming {
            if source_id == source_neuron_id as u32 {
                return Some((weight, psp, synapse_type));
            }
        }

        None
    }

    /// Update the weight of an existing synapse
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - Source neuron ID
    /// * `target_neuron_id` - Target neuron ID
    /// * `new_weight` - New synapse weight (0-255)
    ///
    /// # Returns
    ///
    /// `Ok(())` if synapse updated, `Err` if synapse not found
    ///
    pub fn update_synapse_weight(
        &mut self,
        source_neuron_id: u64,
        target_neuron_id: u64,
        new_weight: f32,
    ) -> BduResult<()> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        // Update synapse weight via NPU
        let updated = npu_lock.update_synapse_weight(
            NeuronId(source_neuron_id as u32),
            NeuronId(target_neuron_id as u32),
            feagi_npu_neural::types::SynapticWeight(new_weight),
        );

        if updated {
            debug!(target: "feagi-bdu","Updated synapse weight: {} -> {} = {}", source_neuron_id, target_neuron_id, new_weight);
            Ok(())
        } else {
            Err(BduError::InvalidSynapse(format!(
                "Synapse {} -> {} not found",
                source_neuron_id, target_neuron_id
            )))
        }
    }

    /// Remove a synapse between two neurons
    ///
    /// # Arguments
    ///
    /// * `source_neuron_id` - Source neuron ID
    /// * `target_neuron_id` - Target neuron ID
    ///
    /// # Returns
    ///
    /// `Ok(true)` if synapse removed, `Ok(false)` if synapse didn't exist
    ///
    pub fn remove_synapse(
        &mut self,
        source_neuron_id: u64,
        target_neuron_id: u64,
    ) -> BduResult<bool> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        let source_cortical_idx = npu_lock.get_neuron_cortical_area(source_neuron_id as u32);
        let target_cortical_idx = npu_lock.get_neuron_cortical_area(target_neuron_id as u32);
        let source_cortical_id =
            source_cortical_idx.and_then(|idx| self.cortical_idx_to_id.get(&idx).cloned());
        let target_cortical_id =
            target_cortical_idx.and_then(|idx| self.cortical_idx_to_id.get(&idx).cloned());

        // Remove synapse via NPU
        let removed = npu_lock.remove_synapse(
            NeuronId(source_neuron_id as u32),
            NeuronId(target_neuron_id as u32),
        );

        if removed {
            debug!(target: "feagi-bdu","Removed synapse: {} -> {}", source_neuron_id, target_neuron_id);

            // CRITICAL: Update StateManager synapse count (for health_check endpoint)
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.subtract_synapse_count(1);
            if let Some(cortical_id) = source_cortical_id {
                state_manager
                    .subtract_cortical_area_outgoing_synapses(&cortical_id.as_base_64(), 1);
            }
            if let Some(cortical_id) = target_cortical_id {
                state_manager
                    .subtract_cortical_area_incoming_synapses(&cortical_id.as_base_64(), 1);
            }
        }

        Ok(removed)
    }

    // ========================================================================
    // BATCH OPERATIONS
    // ========================================================================

    /// Batch create multiple neurons at once (SIMD-optimized)
    ///
    /// This is significantly faster than calling `add_neuron()` in a loop
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Target cortical area
    /// * `neurons` - Vector of neuron parameters (x, y, z, firing_threshold, leak, resting_potential, etc.)
    ///
    /// # Returns
    ///
    /// Vector of created neuron IDs
    ///
    pub fn batch_create_neurons(
        &mut self,
        cortical_id: &CorticalID,
        neurons: Vec<NeuronData>,
    ) -> BduResult<Vec<u64>> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        // Get cortical area to verify it exists and get its index
        let area = self.get_cortical_area(cortical_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Cortical area {} not found", cortical_id))
        })?;
        let cortical_idx = area.cortical_idx;

        let count = neurons.len();
        let area_constant_leak = {
            use crate::models::CorticalAreaExt;
            area.constant_leak()
        };

        // Extract parameters into separate vectors for batch operation
        let mut x_coords = Vec::with_capacity(count);
        let mut y_coords = Vec::with_capacity(count);
        let mut z_coords = Vec::with_capacity(count);
        let mut firing_thresholds = Vec::with_capacity(count);
        let mut threshold_limits = Vec::with_capacity(count);
        let mut leak_coeffs = Vec::with_capacity(count);
        let mut resting_potentials = Vec::with_capacity(count);
        let mut neuron_types = Vec::with_capacity(count);
        let mut refractory_periods = Vec::with_capacity(count);
        let mut excitabilities = Vec::with_capacity(count);
        let mut consec_fire_limits = Vec::with_capacity(count);
        let mut snooze_lengths = Vec::with_capacity(count);
        let mut mp_accums = Vec::with_capacity(count);
        let mut cortical_areas = Vec::with_capacity(count);

        for (
            x,
            y,
            z,
            threshold,
            threshold_limit,
            leak,
            resting,
            ntype,
            refract,
            excit,
            consec_limit,
            snooze,
            mp_accum,
        ) in neurons
        {
            x_coords.push(x);
            y_coords.push(y);
            z_coords.push(z);
            firing_thresholds.push(threshold);
            threshold_limits.push(threshold_limit);
            leak_coeffs.push(leak);
            resting_potentials.push(resting);
            neuron_types.push(ntype);
            refractory_periods.push(refract);
            excitabilities.push(excit);
            consec_fire_limits.push(consec_limit);
            snooze_lengths.push(snooze);
            mp_accums.push(mp_accum);
            cortical_areas.push(cortical_idx);
        }

        // Get the current neuron count - this will be the first ID of our batch
        let first_neuron_id = npu_lock.get_neuron_count() as u32;

        // Call NPU batch creation (SIMD-optimized)
        // Signature: (thresholds, threshold_limits, leak_coeffs, resting_pots, neuron_types, refract, excit, consec_limits, snooze, mp_accums, cortical_areas, x, y, z)
        // Convert f32 vectors to T
        // DynamicNPU will handle f32 inputs and convert internally based on its precision
        let firing_thresholds_t = firing_thresholds;
        let threshold_limits_t = threshold_limits;
        let resting_potentials_t = resting_potentials;
        let (neurons_created, _indices) = npu_lock.add_neurons_batch(
            firing_thresholds_t,
            threshold_limits_t,
            leak_coeffs,
            vec![area_constant_leak; count],
            resting_potentials_t,
            neuron_types,
            refractory_periods,
            excitabilities,
            consec_fire_limits,
            snooze_lengths,
            mp_accums,
            cortical_areas,
            x_coords,
            y_coords,
            z_coords,
        );

        // Generate neuron IDs (they are sequential starting from first_neuron_id)
        let mut neuron_ids = Vec::with_capacity(count);
        for i in 0..neurons_created {
            neuron_ids.push((first_neuron_id + i) as u64);
        }

        info!(target: "feagi-bdu","Batch created {} neurons in cortical area {}", count, cortical_id);

        // CRITICAL: Update StateManager neuron count (for health_check endpoint)
        let state_manager = StateManager::instance();
        let state_manager = state_manager.read();
        let core_state = state_manager.get_core_state();
        core_state.add_neuron_count(neurons_created);
        core_state.add_regular_neuron_count(neurons_created);
        state_manager.add_cortical_area_neuron_count(&cortical_id.as_base_64(), count);

        // Best-effort: keep per-area cache in sync for lock-free reads.
        {
            let mut cache = self.cached_neuron_counts_per_area.write();
            cache
                .entry(*cortical_id)
                .or_insert_with(|| AtomicUsize::new(0))
                .fetch_add(count, Ordering::Relaxed);
        }

        Ok(neuron_ids)
    }

    /// Delete multiple neurons at once (batch operation).
    ///
    /// Shared access is enough: neuron storage lives in the NPU mutex, and
    /// counts are updated through `StateManager`. Callers must not hold the
    /// connectome write lock across this call. `health_check` only needs a
    /// shared connectome lock, and an exclusive lock here stalls it for the
    /// whole deletion.
    ///
    /// # Arguments
    ///
    /// * `neuron_ids` - Vector of neuron IDs to delete
    ///
    /// # Returns
    ///
    /// Number of neurons actually deleted
    ///
    pub fn delete_neurons_batch(&self, neuron_ids: Vec<u64>) -> BduResult<usize> {
        self.delete_neurons_batch_logged(neuron_ids, true)
    }

    /// Same as [`Self::delete_neurons_batch`] but logs the result at debug level. For callers
    /// that delete a few neurons on many bursts, such as LTM twin cleanup after eviction.
    pub fn delete_neurons_batch_quiet(&self, neuron_ids: Vec<u64>) -> BduResult<usize> {
        self.delete_neurons_batch_logged(neuron_ids, false)
    }

    fn delete_neurons_batch_logged(
        &self,
        neuron_ids: Vec<u64>,
        log_at_info: bool,
    ) -> BduResult<usize> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        let neuron_ids_u32: Vec<u32> = neuron_ids
            .iter()
            .map(|neuron_id| *neuron_id as u32)
            .collect();
        let cortical_indices = npu_lock.cortical_area_indices_for(&neuron_ids_u32);
        let deleted_count = npu_lock.delete_neurons(&neuron_ids_u32);

        let mut per_area_deleted: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for cortical_idx in cortical_indices.into_iter().flatten() {
            if let Some(cortical_id) = self.cortical_idx_to_id.get(&cortical_idx) {
                let key = cortical_id.as_base_64();
                *per_area_deleted.entry(key).or_insert(0) += 1;
            }
        }

        if log_at_info {
            info!(target: "feagi-bdu","Batch deleted {} neurons", deleted_count);
        } else {
            debug!(target: "feagi-bdu","Batch deleted {} neurons", deleted_count);
        }

        // CRITICAL: Update StateManager neuron count (for health_check endpoint)
        if deleted_count > 0 {
            let state_manager = StateManager::instance();
            let state_manager = state_manager.read();
            let core_state = state_manager.get_core_state();
            core_state.subtract_neuron_count(deleted_count as u32);
            core_state.subtract_regular_neuron_count(deleted_count as u32);
            for (cortical_id, count) in per_area_deleted {
                state_manager.subtract_cortical_area_neuron_count(&cortical_id, count);
                // Keep the lock-free per-area cache (read by `get_neuron_count_in_area`) in step.
                if let Ok(id) = CorticalID::try_from_base_64(&cortical_id) {
                    if let Some(cached) = self.cached_neuron_counts_per_area.read().get(&id) {
                        let current = cached.load(Ordering::Relaxed);
                        cached.store(current.saturating_sub(count), Ordering::Relaxed);
                    }
                }
            }
        }

        // Trigger fatigue index recalculation after batch neuron deletion
        // NOTE: Disabled during genome loading to prevent blocking
        // if deleted_count > 0 {
        //     let _ = self.update_fatigue_index();
        // }

        Ok(deleted_count)
    }

    // ========================================================================
    // NEURON UPDATE OPERATIONS
    // ========================================================================

    /// Update properties of an existing neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Target neuron ID
    /// * `firing_threshold` - Optional new firing threshold
    /// * `leak_coefficient` - Optional new leak coefficient. Per-burst fraction of V lost (0..1): V_t = V_{t-1}*(1-g) + I_t, applied lazily as V*(1-g)^(t - t_last) when the neuron next gets input
    /// * `resting_potential` - Optional new resting potential
    /// * `excitability` - Optional new excitability
    ///
    /// # Returns
    ///
    /// `Ok(())` if neuron updated successfully
    ///
    pub fn update_neuron_properties(
        &mut self,
        neuron_id: u64,
        firing_threshold: Option<f32>,
        leak_coefficient: Option<f32>,
        resting_potential: Option<f32>,
        excitability: Option<f32>,
    ) -> BduResult<()> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        let neuron_id_u32 = neuron_id as u32;

        // Verify neuron exists by trying to update at least one property
        let mut updated = false;

        // Update properties if provided
        if let Some(threshold) = firing_threshold {
            if npu_lock.update_neuron_threshold(neuron_id_u32, threshold) {
                updated = true;
                debug!(target: "feagi-bdu","Updated neuron {} firing_threshold = {}", neuron_id, threshold);
            } else if !updated {
                return Err(BduError::InvalidNeuron(format!(
                    "Neuron {} not found",
                    neuron_id
                )));
            }
        }

        if let Some(leak) = leak_coefficient {
            if npu_lock.update_neuron_leak(neuron_id_u32, leak) {
                updated = true;
                debug!(target: "feagi-bdu","Updated neuron {} leak_coefficient = {}", neuron_id, leak);
            } else if !updated {
                return Err(BduError::InvalidNeuron(format!(
                    "Neuron {} not found",
                    neuron_id
                )));
            }
        }

        if let Some(resting) = resting_potential {
            if npu_lock.update_neuron_resting_potential(neuron_id_u32, resting) {
                updated = true;
                debug!(target: "feagi-bdu","Updated neuron {} resting_potential = {}", neuron_id, resting);
            } else if !updated {
                return Err(BduError::InvalidNeuron(format!(
                    "Neuron {} not found",
                    neuron_id
                )));
            }
        }

        if let Some(excit) = excitability {
            if npu_lock.update_neuron_excitability(neuron_id_u32, excit) {
                updated = true;
                debug!(target: "feagi-bdu","Updated neuron {} excitability = {}", neuron_id, excit);
            } else if !updated {
                return Err(BduError::InvalidNeuron(format!(
                    "Neuron {} not found",
                    neuron_id
                )));
            }
        }

        if !updated {
            return Err(BduError::Internal(
                "No properties provided for update".to_string(),
            ));
        }

        info!(target: "feagi-bdu","Updated properties for neuron {}", neuron_id);

        Ok(())
    }

    /// Update the firing threshold of a specific neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Target neuron ID
    /// * `new_threshold` - New firing threshold value
    ///
    /// # Returns
    ///
    /// `Ok(())` if threshold updated successfully
    ///
    pub fn set_neuron_firing_threshold(
        &mut self,
        neuron_id: u64,
        new_threshold: f32,
    ) -> BduResult<()> {
        // Get NPU
        let npu = self
            .npu
            .as_ref()
            .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?;

        let mut npu_lock = npu
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        // Update threshold via NPU
        if npu_lock.update_neuron_threshold(neuron_id as u32, new_threshold) {
            debug!(target: "feagi-bdu","Set neuron {} firing threshold = {}", neuron_id, new_threshold);
            Ok(())
        } else {
            Err(BduError::InvalidNeuron(format!(
                "Neuron {} not found",
                neuron_id
            )))
        }
    }

    // ========================================================================
    // AREA MANAGEMENT & QUERIES
    // ========================================================================

    /// Get cortical area by name (alternative to ID lookup)
    ///
    /// # Arguments
    ///
    /// * `name` - Human-readable area name
    ///
    /// # Returns
    ///
    /// `Some(CorticalArea)` if found, `None` otherwise
    ///
    pub fn get_cortical_area_by_name(&self, name: &str) -> Option<CorticalArea> {
        self.cortical_areas
            .values()
            .find(|area| area.name == name)
            .cloned()
    }

    /// Resize a cortical area (changes dimensions, may require neuron reallocation)
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Target cortical area ID
    /// * `new_dimensions` - New dimensions (width, height, depth)
    ///
    /// # Returns
    ///
    /// `Ok(())` if resized successfully
    ///
    /// # Note
    ///
    /// This does NOT automatically create/delete neurons. It only updates metadata.
    /// Caller must handle neuron population separately.
    ///
    pub fn resize_cortical_area(
        &mut self,
        cortical_id: &CorticalID,
        new_dimensions: CorticalAreaDimensions,
    ) -> BduResult<()> {
        // Validate dimensions
        if new_dimensions.width == 0 || new_dimensions.height == 0 || new_dimensions.depth == 0 {
            return Err(BduError::InvalidArea(format!(
                "Invalid dimensions: {:?} (all must be > 0)",
                new_dimensions
            )));
        }

        // Get and update area
        let area = self.cortical_areas.get_mut(cortical_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Cortical area {} not found", cortical_id))
        })?;

        let old_dimensions = area.dimensions;
        area.dimensions = new_dimensions;

        // Note: Visualization voxel granularity is user-driven, not recalculated on resize
        // If user had set a custom value, it remains; otherwise defaults to 1x1x1

        info!(target: "feagi-bdu",
            "Resized cortical area {} from {:?} to {:?}",
            cortical_id,
            old_dimensions,
            new_dimensions
        );

        self.refresh_cortical_area_hashes(false, true);

        Ok(())
    }

    /// Get all cortical areas in a brain region
    ///
    /// # Arguments
    ///
    /// * `region_id` - Brain region ID
    ///
    /// # Returns
    ///
    /// Vector of cortical area IDs in the region
    ///
    pub fn get_areas_in_region(&self, region_id: &str) -> BduResult<Vec<String>> {
        let region = self.brain_regions.get_region(region_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Brain region {} not found", region_id))
        })?;

        // Convert CorticalID to base64 strings
        Ok(region
            .cortical_areas
            .iter()
            .map(|id| id.as_base_64())
            .collect())
    }

    /// Update brain region properties
    ///
    /// # Arguments
    ///
    /// * `region_id` - Target region ID
    /// * `new_name` - Optional new name
    /// * `new_description` - Optional new description
    ///
    /// # Returns
    ///
    /// `Ok(())` if updated successfully
    ///
    pub fn update_brain_region(
        &mut self,
        region_id: &str,
        new_name: Option<String>,
        new_description: Option<String>,
    ) -> BduResult<()> {
        let region = self
            .brain_regions
            .get_region_mut(region_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Brain region {} not found", region_id))
            })?;

        if let Some(name) = new_name {
            region.name = name;
            debug!(target: "feagi-bdu","Updated brain region {} name", region_id);
        }

        if let Some(desc) = new_description {
            // BrainRegion doesn't have a description field in the struct, so we'll store it in properties
            region
                .properties
                .insert("description".to_string(), serde_json::json!(desc));
            debug!(target: "feagi-bdu","Updated brain region {} description", region_id);
        }

        info!(target: "feagi-bdu","Updated brain region {}", region_id);

        self.refresh_brain_regions_hash();

        Ok(())
    }

    /// Import stored `port_encoding` entries onto a region, keeping each entry's `source`.
    ///
    /// Internal path for region import (amalgamation); the public region update only stores
    /// `author` entries. Every key must be a designated port of the region, else
    /// `RegionIoPolicyViolation`. Imported entries replace the region's entry for the same area.
    /// The recompute that follows re-derives `wiring` entries from the current wiring and leaves
    /// `author` entries alone.
    pub fn import_brain_region_port_encoding(
        &mut self,
        region_id: &str,
        entries: &serde_json::Map<String, serde_json::Value>,
    ) -> BduResult<BrainRegionIoRegistry> {
        let imported = crate::region_io_designation::parse_stored_port_encoding(entries)?;
        let region = self.brain_regions.get_region(region_id).ok_or_else(|| {
            BduError::InvalidArea(format!("Brain region {} not found", region_id))
        })?;
        let (inputs, outputs) = crate::region_io_designation::merged_designated_lists(
            region,
            &std::collections::HashMap::new(),
        )?;
        for area_id in imported.keys() {
            let id = CorticalID::try_from_base_64(area_id)?;
            if !inputs.iter().chain(outputs.iter()).any(|d| *d == id) {
                let area_name = crate::region_io_designation::area_label(self, &id);
                let region_name = self
                    .brain_regions
                    .get_region(region_id)
                    .map(|r| r.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| region_id.to_string());
                return Err(BduError::RegionIoPolicyViolation(format!(
                    "Cannot import port_encoding for area {area_name}: it is not a designated input or output of brain region {region_name}"
                )));
            }
        }
        let region = self
            .brain_regions
            .get_region_mut(region_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Brain region {} not found", region_id))
            })?;
        let mut stored = region_port_encoding(region)
            .map_err(|e| BduError::InvalidArea(format!("Stored port_encoding is invalid: {e}")))?;
        stored.extend(imported);
        set_region_port_encoding(region, &stored);
        self.recompute_brain_region_io_registry()
    }

    /// Update brain region properties with generic property map
    ///
    /// Supports updating any brain region property including coordinates, title, description, etc.
    ///
    /// # Arguments
    ///
    /// * `region_id` - Target region ID
    /// * `properties` - Map of property names to new values
    ///
    /// # Returns
    ///
    /// `Ok(())` if updated successfully
    ///
    pub fn update_brain_region_properties(
        &mut self,
        region_id: &str,
        properties: std::collections::HashMap<String, serde_json::Value>,
    ) -> BduResult<Option<BrainRegionIoRegistry>> {
        use tracing::{debug, info};

        let port_encoding_changes =
            crate::region_io_designation::parse_port_encoding_patch(&properties)?;
        let should_recompute_io = properties
            .contains_key(crate::region_io_designation::DESIGNATED_INPUTS_KEY)
            || properties.contains_key(crate::region_io_designation::DESIGNATED_OUTPUTS_KEY)
            || properties.contains_key(PORT_ENCODING_KEY);

        if should_recompute_io {
            let region_snapshot = self
                .brain_regions
                .get_region(region_id)
                .ok_or_else(|| {
                    BduError::InvalidArea(format!("Brain region {} not found", region_id))
                })?
                .clone();
            let (merged_in, merged_out) = crate::region_io_designation::merged_designated_lists(
                &region_snapshot,
                &properties,
            )?;
            crate::region_io_designation::validate_merged_designations_against_connectivity(
                self,
                &region_snapshot,
                &merged_in,
                &merged_out,
            )?;
            crate::region_io_designation::validate_port_encoding_changes(
                self,
                &region_snapshot,
                &port_encoding_changes,
                &merged_in,
                &merged_out,
            )?;
        }

        let region = self
            .brain_regions
            .get_region_mut(region_id)
            .ok_or_else(|| {
                BduError::InvalidArea(format!("Brain region {} not found", region_id))
            })?;

        crate::region_io_designation::apply_port_encoding_changes(region, &port_encoding_changes)?;

        for (key, value) in properties {
            match key.as_str() {
                // Author changes to `port_encoding` were applied above as a delta.
                PORT_ENCODING_KEY => {}
                // BV (FEAGIRequests.edit_region_object) sends `region_title`; other clients use `title` / `name`.
                "title" | "name" | "region_title" => {
                    if let Some(name) = value.as_str() {
                        region.name = name.to_string();
                        debug!(target: "feagi-bdu", "Updated brain region {} name = {}", region_id, name);
                    }
                }
                "coordinate_3d" | "coordinates_3d" => {
                    region
                        .properties
                        .insert("coordinate_3d".to_string(), value.clone());
                    debug!(target: "feagi-bdu", "Updated brain region {} coordinate_3d = {:?}", region_id, value);
                }
                "coordinate_2d" | "coordinates_2d" => {
                    region
                        .properties
                        .insert("coordinate_2d".to_string(), value.clone());
                    debug!(target: "feagi-bdu", "Updated brain region {} coordinate_2d = {:?}", region_id, value);
                }
                "description" => {
                    region
                        .properties
                        .insert("description".to_string(), value.clone());
                    debug!(target: "feagi-bdu", "Updated brain region {} description", region_id);
                }
                "region_type" => {
                    if let Some(type_str) = value.as_str() {
                        // Note: RegionType is currently a placeholder (Undefined only)
                        // Specific region types will be added in the future
                        region.region_type = feagi_structures::genomic::RegionType::Undefined;
                        debug!(target: "feagi-bdu", "Updated brain region {} type = {}", region_id, type_str);
                    }
                }
                // Store any other properties in the properties map
                _ => {
                    region.properties.insert(key.clone(), value.clone());
                    debug!(target: "feagi-bdu", "Updated brain region {} property {} = {:?}", region_id, key, value);
                }
            }
        }

        info!(target: "feagi-bdu", "Updated brain region {} properties", region_id);

        // Designated IO affects merged inputs/outputs used by regions_members and BV plates; recompute
        // so connectivity-derived and declared lists stay merged in region.properties.
        if should_recompute_io {
            let registry = self.recompute_brain_region_io_registry()?;
            return Ok(Some(registry));
        }

        // Keep StateManager health hashes in sync so clients (e.g. Brain Visualizer) detect changes via
        // brain_regions_hash on the next health poll. Without this, PUT /v1/region/region updates
        // (coordinates, title, etc.) do not bump the hash — same as update_brain_region for name/description.
        self.refresh_brain_regions_hash();

        Ok(None)
    }

    // ========================================================================
    // NEURON QUERY METHODS (P6)
    // ========================================================================

    /// Get neuron by 3D coordinates within a cortical area
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID
    /// * `x` - X coordinate
    /// * `y` - Y coordinate
    /// * `z` - Z coordinate
    ///
    /// # Returns
    ///
    /// `Some(neuron_id)` if found, `None` otherwise
    ///
    pub fn get_neuron_by_coordinates(
        &self,
        cortical_id: &CorticalID,
        x: u32,
        y: u32,
        z: u32,
    ) -> Option<u64> {
        // Get cortical area to get its index
        let area = self.get_cortical_area(cortical_id)?;
        let cortical_idx = area.cortical_idx;

        // Query NPU via public method
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;

        npu_lock
            .get_neuron_id_at_coordinate(cortical_idx, x, y, z)
            .map(|id| id as u64)
    }

    /// Get the position (coordinates) of a neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Neuron ID
    ///
    /// # Returns
    ///
    /// `Some((x, y, z))` if found, `None` otherwise
    ///
    pub fn get_neuron_position(&self, neuron_id: u64) -> Option<(u32, u32, u32)> {
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;

        // Verify neuron exists and get coordinates
        let neuron_count = npu_lock.get_neuron_count();
        if (neuron_id as usize) >= neuron_count {
            return None;
        }

        Some(
            npu_lock
                .get_neuron_coordinates(neuron_id as u32)
                .unwrap_or((0, 0, 0)),
        )
    }

    /// Get which cortical area contains a specific neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Neuron ID
    ///
    /// # Returns
    ///
    /// `Some(cortical_id)` if found, `None` otherwise
    ///
    pub fn get_cortical_area_for_neuron(&self, neuron_id: u64) -> Option<CorticalID> {
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;

        // Verify neuron exists
        let neuron_count = npu_lock.get_neuron_count();
        if (neuron_id as usize) >= neuron_count {
            return None;
        }

        let cortical_idx = npu_lock.get_neuron_cortical_area(neuron_id as u32)?;

        // Look up cortical_id from index
        self.cortical_areas
            .values()
            .find(|area| area.cortical_idx == cortical_idx)
            .map(|area| area.cortical_id)
    }

    /// Get all properties of a neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Neuron ID
    ///
    /// # Returns
    ///
    /// `Some(properties)` if found, `None` otherwise
    ///
    pub fn get_neuron_properties(
        &self,
        neuron_id: u64,
    ) -> Option<std::collections::HashMap<String, serde_json::Value>> {
        let npu = self.npu.as_ref()?;
        let npu_lock = npu.lock().ok()?;

        let neuron_id_u32 = neuron_id as u32;
        let idx = neuron_id as usize;

        // Verify neuron exists
        let neuron_count = npu_lock.get_neuron_count();
        if idx >= neuron_count {
            return None;
        }

        let mut properties = std::collections::HashMap::new();

        // Basic info
        properties.insert("neuron_id".to_string(), serde_json::json!(neuron_id));

        // Get coordinates
        let (x, y, z) = npu_lock.get_neuron_coordinates(neuron_id_u32)?;
        properties.insert("x".to_string(), serde_json::json!(x));
        properties.insert("y".to_string(), serde_json::json!(y));
        properties.insert("z".to_string(), serde_json::json!(z));

        // Get cortical area
        let cortical_idx = npu_lock.get_neuron_cortical_area(neuron_id_u32)?;
        properties.insert("cortical_area".to_string(), serde_json::json!(cortical_idx));

        // Per-neuron dynamics flags + cortical-level propagation flags (synaptic engine).
        properties.insert(
            "mp_charge_accumulation".to_string(),
            serde_json::json!(npu_lock.get_mp_charge_accumulation_at(idx).unwrap_or(false)),
        );
        properties.insert(
            "neuron_type".to_string(),
            serde_json::json!(npu_lock.get_neuron_type_at(idx).unwrap_or(0)),
        );
        let (mp_drv, psp_uni) = self
            .cortical_idx_to_id
            .get(&cortical_idx)
            .map(|cid| {
                (
                    npu_lock.get_mp_driven_psp_for_cortical(cid),
                    npu_lock.get_psp_uniform_distribution_for_cortical(cid),
                )
            })
            .unwrap_or((false, false));
        properties.insert("mp_driven_psp".to_string(), serde_json::json!(mp_drv));
        properties.insert(
            "psp_uniform_distribution".to_string(),
            serde_json::json!(psp_uni),
        );

        // Neuron state: always expose the same keys (stable JSON for clients) even when
        // `get_neuron_state` is unavailable (e.g. invalid mask / edge indexing).
        let (consec_count, consec_limit, snooze, mp, threshold, refract_countdown) = npu_lock
            .get_neuron_state(NeuronId(neuron_id_u32))
            .unwrap_or((0u16, 0u16, 0u16, 0.0f32, 0.0f32, 0u16));
        properties.insert(
            "consecutive_fire_count".to_string(),
            serde_json::json!(consec_count),
        );
        properties.insert(
            "consecutive_fire_limit".to_string(),
            serde_json::json!(consec_limit),
        );
        properties.insert("snooze_period".to_string(), serde_json::json!(snooze));
        properties.insert("membrane_potential".to_string(), serde_json::json!(mp));
        properties.insert("threshold".to_string(), serde_json::json!(threshold));
        properties.insert(
            "refractory_countdown".to_string(),
            serde_json::json!(refract_countdown),
        );

        // Scalar neuron parameters (stable keys; default when storage omits a value).
        properties.insert(
            "leak_coefficient".to_string(),
            serde_json::json!(npu_lock
                .get_neuron_property_by_index(idx, "leak_coefficient")
                .unwrap_or(0.0)),
        );
        properties.insert(
            "resting_potential".to_string(),
            serde_json::json!(npu_lock
                .get_neuron_property_by_index(idx, "resting_potential")
                .unwrap_or(0.0)),
        );
        properties.insert(
            "excitability".to_string(),
            serde_json::json!(npu_lock
                .get_neuron_property_by_index(idx, "excitability")
                .unwrap_or(0.0)),
        );
        properties.insert(
            "threshold_limit".to_string(),
            serde_json::json!(npu_lock
                .get_neuron_property_by_index(idx, "threshold_limit")
                .unwrap_or(0.0)),
        );
        properties.insert(
            "refractory_period".to_string(),
            serde_json::json!(npu_lock
                .get_neuron_property_u16_by_index(idx, "refractory_period")
                .unwrap_or(0)),
        );

        Some(properties)
    }

    /// Get a specific property of a neuron
    ///
    /// # Arguments
    ///
    /// * `neuron_id` - Neuron ID
    /// * `property_name` - Name of the property to retrieve
    ///
    /// # Returns
    ///
    /// `Some(value)` if found, `None` otherwise
    ///
    pub fn get_neuron_property(
        &self,
        neuron_id: u64,
        property_name: &str,
    ) -> Option<serde_json::Value> {
        self.get_neuron_properties(neuron_id)?
            .get(property_name)
            .cloned()
    }

    // ========================================================================
    // CORTICAL AREA LIST/QUERY METHODS (P6)
    // ========================================================================

    /// Get all cortical area IDs
    ///
    /// # Returns
    ///
    /// Vector of all cortical area IDs
    ///
    pub fn get_all_cortical_ids(&self) -> Vec<CorticalID> {
        self.cortical_areas.keys().copied().collect()
    }

    /// Get all cortical area indices
    ///
    /// # Returns
    ///
    /// Vector of all cortical area indices
    ///
    pub fn get_all_cortical_indices(&self) -> Vec<u32> {
        self.cortical_areas
            .values()
            .map(|area| area.cortical_idx)
            .collect()
    }

    /// Get all cortical area names
    ///
    /// # Returns
    ///
    /// Vector of all cortical area names
    ///
    pub fn get_cortical_area_names(&self) -> Vec<String> {
        self.cortical_areas
            .values()
            .map(|area| area.name.clone())
            .collect()
    }

    /// List all input (IPU/sensory) cortical areas
    ///
    /// # Returns
    ///
    /// Vector of IPU/sensory area IDs
    ///
    pub fn list_ipu_areas(&self) -> Vec<CorticalID> {
        use crate::models::CorticalAreaExt;
        self.cortical_areas
            .values()
            .filter(|area| area.is_input_area())
            .map(|area| area.cortical_id)
            .collect()
    }

    /// List all output (OPU/motor) cortical areas
    ///
    /// # Returns
    ///
    /// Vector of OPU/motor area IDs
    ///
    pub fn list_opu_areas(&self) -> Vec<CorticalID> {
        use crate::models::CorticalAreaExt;
        self.cortical_areas
            .values()
            .filter(|area| area.is_output_area())
            .map(|area| area.cortical_id)
            .collect()
    }

    /// Get maximum dimensions across all cortical areas
    ///
    /// # Returns
    ///
    /// (max_width, max_height, max_depth)
    ///
    pub fn get_max_cortical_area_dimensions(&self) -> (usize, usize, usize) {
        self.cortical_areas
            .values()
            .fold((0, 0, 0), |(max_w, max_h, max_d), area| {
                (
                    max_w.max(area.dimensions.width as usize),
                    max_h.max(area.dimensions.height as usize),
                    max_d.max(area.dimensions.depth as usize),
                )
            })
    }

    /// Get all properties of a cortical area as a JSON-serializable map
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID
    ///
    /// # Returns
    ///
    /// `Some(properties)` if found, `None` otherwise
    ///
    pub fn get_cortical_area_properties(
        &self,
        cortical_id: &CorticalID,
    ) -> Option<std::collections::HashMap<String, serde_json::Value>> {
        let area = self.get_cortical_area(cortical_id)?;

        let mut properties = std::collections::HashMap::new();
        properties.insert(
            "cortical_id".to_string(),
            serde_json::json!(area.cortical_id),
        );
        properties.insert(
            "cortical_id_s".to_string(),
            serde_json::json!(area.cortical_id.to_string()),
        );
        properties.insert(
            "cortical_idx".to_string(),
            serde_json::json!(area.cortical_idx),
        );
        properties.insert("name".to_string(), serde_json::json!(area.name));
        use crate::models::CorticalAreaExt;
        properties.insert(
            "area_type".to_string(),
            serde_json::json!(area.get_cortical_group()),
        );
        properties.insert(
            "dimensions".to_string(),
            serde_json::json!({
                "width": area.dimensions.width,
                "height": area.dimensions.height,
                "depth": area.dimensions.depth,
            }),
        );
        properties.insert("position".to_string(), serde_json::json!(area.position));

        // Copy all properties from area.properties to the response
        for (key, value) in &area.properties {
            properties.insert(key.clone(), value.clone());
        }

        // Add custom properties
        properties.extend(area.properties.clone());

        Some(properties)
    }

    /// Get properties of all cortical areas
    ///
    /// # Returns
    ///
    /// Vector of property maps for all areas
    ///
    pub fn get_all_cortical_area_properties(
        &self,
    ) -> Vec<std::collections::HashMap<String, serde_json::Value>> {
        self.cortical_areas
            .keys()
            .filter_map(|id| self.get_cortical_area_properties(id))
            .collect()
    }

    // ========================================================================
    // BRAIN REGION QUERY METHODS (P6)
    // ========================================================================

    /// Get all brain region IDs
    ///
    /// # Returns
    ///
    /// Vector of all brain region IDs
    ///
    pub fn get_all_brain_region_ids(&self) -> Vec<String> {
        self.brain_regions
            .get_all_region_ids()
            .into_iter()
            .cloned()
            .collect()
    }

    /// Get all brain region names
    ///
    /// # Returns
    ///
    /// Vector of all brain region names
    ///
    pub fn get_brain_region_names(&self) -> Vec<String> {
        self.brain_regions
            .get_all_region_ids()
            .iter()
            .filter_map(|id| {
                self.brain_regions
                    .get_region(id)
                    .map(|region| region.name.clone())
            })
            .collect()
    }

    /// Get properties of a brain region
    ///
    /// # Arguments
    ///
    /// * `region_id` - Brain region ID
    ///
    /// # Returns
    ///
    /// `Some(properties)` if found, `None` otherwise
    ///
    pub fn get_brain_region_properties(
        &self,
        region_id: &str,
    ) -> Option<std::collections::HashMap<String, serde_json::Value>> {
        let region = self.brain_regions.get_region(region_id)?;

        let mut properties = std::collections::HashMap::new();
        properties.insert("region_id".to_string(), serde_json::json!(region.region_id));
        properties.insert("name".to_string(), serde_json::json!(region.name));
        properties.insert(
            "region_type".to_string(),
            serde_json::json!(format!("{:?}", region.region_type)),
        );
        properties.insert(
            "cortical_areas".to_string(),
            serde_json::json!(region.cortical_areas.iter().collect::<Vec<_>>()),
        );

        // Add custom properties
        properties.extend(region.properties.clone());

        Some(properties)
    }

    /// Check if a cortical area exists
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID to check
    ///
    /// # Returns
    ///
    /// `true` if area exists, `false` otherwise
    ///
    pub fn cortical_area_exists(&self, cortical_id: &CorticalID) -> bool {
        self.cortical_areas.contains_key(cortical_id)
    }

    /// Check if a brain region exists
    ///
    /// # Arguments
    ///
    /// * `region_id` - Brain region ID to check
    ///
    /// # Returns
    ///
    /// `true` if region exists, `false` otherwise
    ///
    pub fn brain_region_exists(&self, region_id: &str) -> bool {
        self.brain_regions.get_region(region_id).is_some()
    }

    /// Get the total number of brain regions
    ///
    /// # Returns
    ///
    /// Number of brain regions
    ///
    pub fn get_brain_region_count(&self) -> usize {
        self.brain_regions.region_count()
    }

    /// Get neurons by cortical area (alias for get_neurons_in_area for API compatibility)
    ///
    /// # Arguments
    ///
    /// * `cortical_id` - Cortical area ID
    ///
    /// # Returns
    ///
    /// Vector of neuron IDs in the area
    ///
    pub fn get_neurons_by_cortical_area(&self, cortical_id: &CorticalID) -> Vec<u64> {
        // This is an alias for get_neurons_in_area, which already exists
        // Keeping it for Python API compatibility
        // Note: The signature says Vec<NeuronId> but implementation returns Vec<u64>
        self.get_neurons_in_area(cortical_id)
    }
}

// Manual Debug implementation (RustNPU doesn't implement Debug)
impl std::fmt::Debug for ConnectomeManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectomeManager")
            .field("cortical_areas", &self.cortical_areas.len())
            .field("next_cortical_idx", &self.next_cortical_idx)
            .field("brain_regions", &self.brain_regions)
            .field(
                "npu",
                &if self.npu.is_some() {
                    "Connected"
                } else {
                    "Not connected"
                },
            )
            .field("initialized", &self.initialized)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `prepare_for_new_genome` zeroes process-wide `StateManager` totals and stats, so
    /// every test in this binary that calls it holds this lock. Tests that develop a genome
    /// also move those totals, so they hold it too.
    pub(crate) static PREPARE_FOR_NEW_GENOME_TEST_LOCK: std::sync::Mutex<()> =
        std::sync::Mutex::new(());
    use feagi_structures::genomic::cortical_area::CoreCorticalType;

    /// Genome load renumbers every non-core cortical index, so any memory neuron left
    /// behind by the previous brain would keep an index that now resolves to an unrelated
    /// cortical area and would be written into the next exported connectome.
    #[cfg(feature = "plasticity")]
    #[test]
    fn prepare_for_new_genome_discards_memory_neurons_from_previous_brain() {
        let _guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::{DynamicNPU, TracingMutex};
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{
            create_memory_stats_cache, AsyncPlasticityExecutor, MemoryNeuronDetail,
            PlasticityConfig,
        };
        use feagi_npu_runtime::StdRuntime;

        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(
                StdRuntime::new(),
                feagi_npu_burst_engine::backend::CPUBackend::new(),
                16,
                16,
                8,
            )
            .unwrap(),
            "prepare-for-new-genome-test-npu",
        ));
        let executor = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            npu.clone(),
        )));

        let mut manager = ConnectomeManager::new_for_testing();
        manager.set_npu(npu);
        manager.set_plasticity_executor(executor.clone());

        let previous_brain_memory_idx = 8;
        {
            let exec = executor.lock().expect("plasticity executor");
            PlasticityExecutor::register_memory_area(
                &*exec,
                previous_brain_memory_idx,
                "previous_brain_memory".to_string(),
                1,
                vec![7],
                None,
                feagi_npu_plasticity::MemoryMpMode::PatternOnly,
            );
            exec.restore_long_term_memory_neurons(&[MemoryNeuronDetail {
                neuron_id: 50_000_003,
                cortical_area_idx: previous_brain_memory_idx,
                pattern_hash: Some(9_631_261_403_772_054_764),
                is_longterm_memory: true,
                is_active: true,
                lifespan_current: 120,
                lifespan_initial: 20,
                lifespan_growth_rate: 3.0,
                creation_burst: 0,
                last_activation_burst: 0,
                activation_count: 5,
                spatial_signature: None,
                class_channels: Vec::new(),
                class_channel_weights: Vec::new(),
                change_record: None,
                episode_members: Vec::new(),
            }])
            .expect("seeded long-term memory neuron");
            assert_eq!(
                exec.export_long_term_memory_neurons()
                    .expect("plasticity service is initialized")
                    .len(),
                1
            );
        }

        manager
            .prepare_for_new_genome()
            .expect("genome preparation must succeed");

        let exec = executor.lock().expect("plasticity executor");
        assert!(
            exec.export_long_term_memory_neurons()
                .expect("plasticity service is initialized")
                .is_empty(),
            "memory neurons from the previous brain must not survive a genome load"
        );
        assert_eq!(
            exec.paginated_memory_neuron_ids_in_area(previous_brain_memory_idx, 0, 10),
            Some((Vec::new(), 0)),
            "the previous brain's memory area must no longer report any memory neurons"
        );
    }

    /// Neuron and synapse totals feed the health check. They are only moved by add and
    /// subtract during builds, so a genome load must zero them or the next genome's
    /// totals would be added to the previous genome's.
    ///
    /// `StateManager` is a process-wide singleton shared with parallel tests, so the
    /// shared totals are compared against their pre-reset values instead of against
    /// zero; the manager's own caches and the per-area stats of this test's areas are
    /// exact.
    #[test]
    fn prepare_for_new_genome_resets_neuron_and_synapse_totals() {
        let _guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).expect("npu");
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "prepare-totals-test-npu",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(npu);

        let area_id = CorticalID::try_from_bytes(b"cst_tot_").unwrap();
        let area = CorticalArea::new(
            area_id,
            0,
            "totals area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        manager.add_cortical_area(area).unwrap();
        let n0 = manager
            .add_neuron(
                &area_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        let n1 = manager
            .add_neuron(
                &area_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        manager.create_synapse(n0, n1, 128.0, 64.0, 0).unwrap();
        manager.update_cached_neuron_count();
        manager.update_cached_synapse_count();

        let area_key = area_id.as_base_64();
        let (neurons_before, synapses_before) = {
            let sm = StateManager::instance();
            let sm = sm.read();
            let cs = sm.get_core_state();
            (cs.get_neuron_count(), cs.get_synapse_count())
        };
        assert!(neurons_before >= 2 && synapses_before >= 1);
        assert!(manager.cached_neuron_count.load(Ordering::Relaxed) >= 2);
        assert!(manager.cached_synapse_count.load(Ordering::Relaxed) >= 1);
        assert!(StateManager::instance()
            .read()
            .get_cortical_area_stats(&area_key)
            .is_some());

        manager
            .prepare_for_new_genome()
            .expect("genome preparation must succeed");

        assert_eq!(manager.cached_neuron_count.load(Ordering::Relaxed), 0);
        assert_eq!(manager.cached_synapse_count.load(Ordering::Relaxed), 0);
        assert!(manager.cached_neuron_counts_per_area.read().is_empty());
        assert!(manager.cached_synapse_counts_per_area.read().is_empty());
        let sm = StateManager::instance();
        let sm = sm.read();
        let cs = sm.get_core_state();
        assert!(
            cs.get_neuron_count() < neurons_before,
            "neuron total must not carry over from the previous genome"
        );
        assert!(
            cs.get_synapse_count() < synapses_before,
            "synapse total must not carry over from the previous genome"
        );
        assert!(
            sm.get_cortical_area_stats(&area_key).is_none(),
            "per-area stats of the previous genome must be dropped"
        );
    }

    /// Load a genome through the real development path and compare the StateManager neuron
    /// totals that health reads with what the NPU holds. Core neurons are created by the NPU
    /// itself when the area is registered, so they must be counted there.
    fn load_and_compare_totals(extra_area: bool) {
        let _guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::neuroembryogenesis::Neuroembryogenesis;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalAreaDimensions, CorticalAreaType,
            IOCorticalAreaConfigurationFlag,
        };

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 1_000, 1_000, 10).expect("npu");
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "load-totals-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));

        let mut genome = feagi_evolutionary::create_genome_with_core_morphologies(
            "totals_genome".to_string(),
            "Totals Genome".to_string(),
        );
        let one = CorticalAreaDimensions::new(1, 1, 1).unwrap();
        let mut expected = 0usize;
        for core in [
            CoreCorticalType::Death,
            CoreCorticalType::Power,
            CoreCorticalType::Fatigue,
            CoreCorticalType::Pain,
            CoreCorticalType::Pleasure,
            CoreCorticalType::Fear,
            CoreCorticalType::Hope,
        ] {
            let id = core.to_cortical_id();
            let area = CorticalArea::new(
                id,
                0,
                format!("core {:?}", core),
                one,
                (0, 0, 0).into(),
                CorticalAreaType::Core(core),
            )
            .unwrap();
            genome.cortical_areas.insert(id, area);
            expected += 1;
        }
        if extra_area {
            let id = CorticalID::try_from_bytes(b"cst_tot2").unwrap();
            let area = CorticalArea::new(
                id,
                0,
                "extra area".to_string(),
                CorticalAreaDimensions::new(2, 2, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
            )
            .unwrap();
            genome.cortical_areas.insert(id, area);
            expected += 4;
        }

        manager.write().prepare_for_new_genome().unwrap();
        let before = {
            let sm = StateManager::instance();
            let sm = sm.read();
            let cs = sm.get_core_state();
            (cs.get_neuron_count(), cs.get_regular_neuron_count())
        };
        Neuroembryogenesis::new(manager.clone())
            .develop_from_genome(&genome)
            .expect("development must succeed");

        let npu_count = npu.lock().unwrap().get_neuron_count();
        assert_eq!(npu_count, expected, "NPU holds the genome's neurons");
        let sm = StateManager::instance();
        let sm = sm.read();
        let cs = sm.get_core_state();
        assert_eq!(
            cs.get_neuron_count() - before.0,
            npu_count as u32,
            "StateManager neuron total must equal the NPU's neurons"
        );
        assert_eq!(
            cs.get_regular_neuron_count() - before.1,
            npu_count as u32,
            "StateManager regular neuron total must equal the NPU's neurons"
        );
        assert_eq!(manager.read().get_neuron_count(), npu_count);
    }

    #[test]
    fn genome_load_counts_core_neurons_in_totals_core_areas_only() {
        load_and_compare_totals(false);
    }

    #[test]
    fn genome_load_counts_core_neurons_in_totals_with_extra_area() {
        load_and_compare_totals(true);
    }

    /// Deleting a memory area must drop its plasticity registration. Otherwise the
    /// burst loop keeps injecting into an index that no longer has a cortical id.
    #[cfg(feature = "plasticity")]
    #[test]
    fn remove_cortical_area_unregisters_its_memory() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::{DynamicNPU, TracingMutex};
        use feagi_npu_plasticity::executor::PlasticityExecutor;
        use feagi_npu_plasticity::{
            create_memory_stats_cache, AsyncPlasticityExecutor, PlasticityConfig,
        };
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };

        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(
                StdRuntime::new(),
                feagi_npu_burst_engine::backend::CPUBackend::new(),
                16,
                16,
                8,
            )
            .unwrap(),
            "remove-memory-area-test-npu",
        ));
        let executor = Arc::new(std::sync::Mutex::new(AsyncPlasticityExecutor::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            npu.clone(),
        )));
        let mut manager = ConnectomeManager::new_for_testing();
        manager.set_npu(npu);
        manager.set_plasticity_executor(executor.clone());

        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let mut area = CorticalArea::new(
            mem_id,
            0,
            "kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        area.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        let idx = manager.add_cortical_area(area).unwrap();
        {
            let exec = executor.lock().expect("plasticity executor");
            PlasticityExecutor::register_memory_area(
                &*exec,
                idx,
                mem_id.as_base_64(),
                1,
                vec![7],
                None,
                feagi_npu_plasticity::MemoryMpMode::PatternOnly,
            );
        }

        manager
            .remove_cortical_area(&mem_id)
            .expect("memory area removal");

        assert!(manager.get_cortical_id(idx).is_none());
        let exec = executor.lock().expect("plasticity executor");
        let indexes = exec
            .get_service()
            .expect("plasticity service")
            .registered_memory_area_indexes();
        assert!(
            !indexes.contains(&idx),
            "deleted memory area idx={idx} must leave plasticity, still registered: {indexes:?}"
        );
    }

    fn homeostat_test_manager() -> (
        ConnectomeManager,
        Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        CorticalID,
        u32,
    ) {
        use feagi_npu_burst_engine::{DynamicNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(
                StdRuntime::new(),
                feagi_npu_burst_engine::backend::CPUBackend::new(),
                64,
                64,
                8,
            )
            .unwrap(),
            "homeostat-test-npu",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(npu.clone());
        let area_id = CorticalID::try_from_bytes(b"chomeo01").unwrap();
        let mut area = CorticalArea::new(
            area_id,
            0,
            "homeostat".to_string(),
            CorticalAreaDimensions::new(2, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        area.properties.insert(
            "rate_modulated_leak".to_string(),
            serde_json::json!({ "enabled": true }),
        );
        let idx = manager.add_cortical_area(area).unwrap();
        manager.create_neurons_for_area(&area_id).unwrap();
        (manager, npu, area_id, idx)
    }

    #[test]
    fn remove_cortical_area_clears_homeostat_registration() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut manager, npu, area_id, idx) = homeostat_test_manager();
        npu.lock()
            .unwrap()
            .set_homeostatic_leak_areas([idx].into_iter().collect());
        assert!(npu.lock().unwrap().has_rate_modulated_leak(idx));
        assert!(npu.lock().unwrap().is_homeostatic_leak_area(idx));

        manager.remove_cortical_area(&area_id).unwrap();

        assert!(!npu.lock().unwrap().has_rate_modulated_leak(idx));
        assert!(!npu.lock().unwrap().is_homeostatic_leak_area(idx));
    }

    /// Deleting an area must delete its neurons and lower the counts that health and genome
    /// stats read. The per-area StateManager entry is unique to this test's area id, so it is
    /// asserted instead of the process-wide total that parallel tests also move.
    #[test]
    fn remove_cortical_area_deletes_its_neurons_and_lowers_the_counts() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut manager, npu, area_id, idx) = homeostat_test_manager();
        let key = area_id.as_base_64();
        let before = StateManager::instance()
            .read()
            .get_cortical_area_stats(&key)
            .expect("per-area stats exist after neuron creation")
            .neuron_count;
        assert_eq!(before, 2);
        assert_eq!(
            npu.lock().unwrap().get_neurons_in_cortical_area(idx).len(),
            2
        );

        manager.remove_cortical_area(&area_id).unwrap();

        assert!(
            npu.lock()
                .unwrap()
                .get_neurons_in_cortical_area(idx)
                .is_empty(),
            "the deleted area's neurons must leave the NPU"
        );
        let after = StateManager::instance()
            .read()
            .get_cortical_area_stats(&key)
            .map_or(0, |stats| stats.neuron_count);
        assert_eq!(
            after, 0,
            "the per-area neuron count must drop with the area"
        );
    }

    #[test]
    fn neuron_state_columns_leak_and_rate_ema_for_registered_area() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::NeuronStateField as F;
        let (manager, npu, _area_id, idx) = homeostat_test_manager();
        let cols = manager
            .neuron_state_columns(idx, &[F::LeakCoefficient, F::RateEma])
            .expect("npu present");
        assert_eq!(cols.count(), 2);
        assert!(cols.fields[1].1.iter().all(|v| *v == Some(0.0)));
        npu.lock().unwrap().clear_rate_modulated_leak();
        let cols = manager
            .neuron_state_columns(idx, &[F::LeakCoefficient, F::RateEma])
            .unwrap();
        assert_eq!(cols.count(), 2);
        assert!(cols.fields[0].1.iter().all(|v| v.is_some()));
        assert!(cols.fields[1].1.iter().all(|v| v.is_none()));
    }

    #[test]
    fn reregister_rate_modulated_leak_rebuilds_registry_from_areas() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (manager, npu, _area_id, idx) = homeostat_test_manager();
        npu.lock().unwrap().clear_rate_modulated_leak();
        assert!(!npu.lock().unwrap().has_rate_modulated_leak(idx));

        assert_eq!(manager.reregister_rate_modulated_leak_for_all_areas(), 1);

        assert!(npu.lock().unwrap().has_rate_modulated_leak(idx));
        assert!(npu.lock().unwrap().is_homeostatic_leak_area(idx));
    }

    #[test]
    fn test_singleton_instance() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let instance1 = ConnectomeManager::instance();
        let instance2 = ConnectomeManager::instance();

        // Both should point to the same instance
        assert_eq!(Arc::strong_count(&instance1), Arc::strong_count(&instance2));
    }

    #[test]
    fn test_add_cortical_area() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        let cortical_id = CorticalID::try_from_bytes(b"cst_add_").unwrap(); // Use unique custom ID
        let cortical_type = CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean);
        let area = CorticalArea::new(
            cortical_id,
            0,
            "Visual Input".to_string(),
            CorticalAreaDimensions::new(128, 128, 20).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .unwrap();

        let initial_count = manager.get_cortical_area_count();
        let _cortical_idx = manager.add_cortical_area(area).unwrap();

        assert_eq!(manager.get_cortical_area_count(), initial_count + 1);
        assert!(manager.has_cortical_area(&cortical_id));
        assert!(manager.is_initialized());
    }

    /// Modulator drivers are root members. Custom areas stay blocked from root.
    #[test]
    fn modulator_driver_may_join_root() {
        use feagi_structures::genomic::brain_regions::RegionID;

        let mut manager = ConnectomeManager::new_for_testing();
        let root = BrainRegion::new(
            RegionID::new(),
            "root".to_string(),
            crate::models::RegionType::Undefined,
        )
        .unwrap();
        let root_id = root.region_id.to_string();
        manager.add_brain_region(root, None).expect("root region");

        let driver = CorticalID::modulator_driver(1);
        let mut area = CorticalArea::new(
            driver,
            0,
            "reward_1".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Modulator,
        )
        .unwrap();
        area.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(root_id.clone()),
        );
        manager
            .add_cortical_area(area)
            .expect("modulator driver belongs in the root region");
        assert!(manager.has_cortical_area(&driver));

        let custom_id = CorticalID::try_from_bytes(b"crootblk").unwrap();
        let mut custom = CorticalArea::new(
            custom_id,
            0,
            "custom".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        custom
            .properties
            .insert("parent_region_id".to_string(), serde_json::json!(root_id));
        let rejected = manager.add_cortical_area(custom);
        assert!(
            rejected.is_err(),
            "custom areas remain blocked from the root region"
        );
    }

    #[test]
    fn refresh_all_connectome_hashes_publishes_mappings() {
        use feagi_structures::genomic::cortical_area::{
            CorticalArea, CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let src_id = CorticalID::try_from_bytes(b"chashsrc").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"chashdst").unwrap();
        let mut src = CorticalArea::new(
            src_id,
            1,
            "src".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dst_id.as_base_64(): [{ "morphology_id": "projector" }]
            }),
        );
        let mut manager = ConnectomeManager::new_for_testing();
        manager.add_cortical_area(src).unwrap();
        manager.refresh_all_connectome_hashes();
        let mappings_hash = feagi_state_manager::StateManager::instance()
            .read()
            .get_cortical_mappings_hash();
        assert_ne!(
            mappings_hash, 0,
            "refresh_all_connectome_hashes must publish cortical_mappings_hash"
        );
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-hash".to_string(),
            name: "hash_demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: "mkmem1".to_string(),
            class_memory_id: "mcmem1".to_string(),
            error_area_id: "cerr0001".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });
        manager.refresh_all_connectome_hashes();
        let classifiers_hash = feagi_state_manager::StateManager::instance()
            .read()
            .get_classifiers_hash();
        assert_ne!(
            classifiers_hash, 0,
            "refresh_all_connectome_hashes must publish classifiers_hash"
        );
    }

    #[test]
    fn test_cortical_area_lookups() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        let cortical_id = CorticalID::try_from_bytes(b"cst_look").unwrap(); // Use unique custom ID
        let cortical_type = CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean);
        let area = CorticalArea::new(
            cortical_id,
            0,
            "Test Area".to_string(),
            CorticalAreaDimensions::new(10, 10, 10).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .unwrap();

        let cortical_idx = manager.add_cortical_area(area).unwrap();

        // ID -> idx lookup
        assert_eq!(manager.get_cortical_idx(&cortical_id), Some(cortical_idx));

        // idx -> ID lookup
        assert_eq!(manager.get_cortical_id(cortical_idx), Some(&cortical_id));

        // Get area
        let retrieved_area = manager.get_cortical_area(&cortical_id).unwrap();
        assert_eq!(retrieved_area.name, "Test Area");
    }

    #[test]
    fn test_remove_cortical_area() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        let cortical_id = CoreCorticalType::Power.to_cortical_id();

        // Remove area if it already exists from previous tests
        if manager.has_cortical_area(&cortical_id) {
            manager.remove_cortical_area(&cortical_id).unwrap();
        }

        let cortical_type = CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean);
        let area = CorticalArea::new(
            cortical_id,
            0,
            "Test".to_string(),
            CorticalAreaDimensions::new(10, 10, 10).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .unwrap();

        let initial_count = manager.get_cortical_area_count();
        manager.add_cortical_area(area).unwrap();
        assert_eq!(manager.get_cortical_area_count(), initial_count + 1);

        let areas_hash_before = manager.compute_cortical_areas_hash();
        let geometry_hash_before = manager.compute_brain_geometry_hash();

        manager.remove_cortical_area(&cortical_id).unwrap();
        assert_eq!(manager.get_cortical_area_count(), initial_count);
        assert!(!manager.has_cortical_area(&cortical_id));

        let areas_hash_after = manager.compute_cortical_areas_hash();
        let geometry_hash_after = manager.compute_brain_geometry_hash();
        assert_ne!(
            areas_hash_before, areas_hash_after,
            "remove_cortical_area must change cortical_areas_hash"
        );
        assert_ne!(
            geometry_hash_before, geometry_hash_after,
            "remove_cortical_area must change brain_geometry_hash"
        );
    }

    #[test]
    fn test_duplicate_area_error() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        // Use a unique ID only for this test to avoid collisions with other tests (e.g. Power)
        // when tests run in parallel; we still test duplicate by adding the same ID twice.
        let cortical_id = CorticalID::try_from_bytes(b"cst_dup1").unwrap();
        let cortical_type = CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean);
        let area1 = CorticalArea::new(
            cortical_id,
            0,
            "First".to_string(),
            CorticalAreaDimensions::new(10, 10, 10).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .unwrap();

        let area2 = CorticalArea::new(
            cortical_id, // Same ID - duplicate
            1,
            "Second".to_string(),
            CorticalAreaDimensions::new(10, 10, 10).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .unwrap();

        manager.add_cortical_area(area1).unwrap();
        let result = manager.add_cortical_area(area2);

        assert!(result.is_err());
    }

    #[test]
    fn test_brain_region_management() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        let region_id = feagi_structures::genomic::brain_regions::RegionID::new();
        let region_id_str = region_id.to_string();
        let root = BrainRegion::new(
            region_id,
            "Root".to_string(),
            feagi_structures::genomic::brain_regions::RegionType::Undefined,
        )
        .unwrap();

        let initial_count = manager.get_brain_region_ids().len();
        manager.add_brain_region(root, None).unwrap();

        assert_eq!(manager.get_brain_region_ids().len(), initial_count + 1);
        assert!(manager.get_brain_region(&region_id_str).is_some());
    }

    /// Removing an area must drop it from every live brain region that lists it, in the root
    /// region and in a child region alike.
    #[test]
    fn remove_cortical_area_leaves_no_region_listing_it() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();
        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(child_id, "Child".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let make = |bytes: &[u8; 8], idx: u32| {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            let area = CorticalArea::new(
                id,
                idx,
                "Region member".to_string(),
                CorticalAreaDimensions::new(2, 2, 2).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            (id, area)
        };
        let (in_child, child_area) = make(b"cst_rmc1", 0);
        let (in_root, root_area) = make(b"cst_rmr1", 0);
        manager.add_cortical_area(child_area).unwrap();
        manager.add_cortical_area(root_area).unwrap();
        manager
            .get_brain_region_mut(&child_key)
            .unwrap()
            .add_area(in_child);
        manager
            .get_brain_region_mut(&root_key)
            .unwrap()
            .add_area(in_root);

        manager.remove_cortical_area(&in_child).unwrap();
        manager.remove_cortical_area(&in_root).unwrap();

        for key in [&root_key, &child_key] {
            let region = manager.get_brain_region(key).unwrap();
            assert!(
                !region.contains_area(&in_child),
                "region {key} lists child area"
            );
            assert!(
                !region.contains_area(&in_root),
                "region {key} lists root area"
            );
        }
    }

    #[test]
    fn test_update_brain_region_description_property() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing();

        let instance = ConnectomeManager::instance();
        let mut manager = instance.write();

        let region_id = feagi_structures::genomic::brain_regions::RegionID::new();
        let region_id_str = region_id.to_string();
        let root = BrainRegion::new(
            region_id,
            "Root".to_string(),
            feagi_structures::genomic::brain_regions::RegionType::Undefined,
        )
        .unwrap();
        manager.add_brain_region(root, None).unwrap();

        let mut properties = std::collections::HashMap::new();
        properties.insert(
            "description".to_string(),
            serde_json::json!("Holds core physiology"),
        );
        manager
            .update_brain_region_properties(&region_id_str, properties)
            .unwrap();

        let updated = manager
            .get_brain_region(&region_id_str)
            .expect("region exists after description update");
        assert_eq!(
            updated.get_property("description"),
            Some(&serde_json::json!("Holds core physiology"))
        );
    }

    #[test]
    fn test_synapse_operations() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::npu::RustNPU;
        use feagi_npu_burst_engine::TracingMutex;
        use std::sync::Arc;

        // Create NPU and manager for isolated test state
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::DynamicNPU;
        use feagi_npu_runtime::StdRuntime;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu_result =
            RustNPU::new(runtime, backend, 100, 1000, 10).expect("Failed to create NPU");
        let npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu_result), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(npu.clone());

        // First create a cortical area to add neurons to
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        let cortical_id = CorticalID::try_from_bytes(b"cst_syn_").unwrap(); // Use unique custom ID
        let cortical_type = CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean);
        let area = CorticalArea::new(
            cortical_id,
            0, // cortical_idx
            "Test Area".to_string(),
            CorticalAreaDimensions::new(10, 10, 1).unwrap(),
            (0, 0, 0).into(), // position
            cortical_type,
        )
        .unwrap();
        let cortical_idx = manager.add_cortical_area(area).unwrap();

        // Register the cortical area with the NPU using the cortical ID's base64 representation
        if let Some(npu_arc) = manager.get_npu() {
            if let Ok(mut npu_guard) = npu_arc.try_lock() {
                if let DynamicNPU::F32(ref mut npu) = *npu_guard {
                    npu.register_cortical_area(cortical_idx, cortical_id.as_base_64());
                }
            }
        }

        // Create two neurons
        let neuron1_id = manager
            .add_neuron(
                &cortical_id,
                0,
                0,
                0,     // coordinates
                100.0, // firing_threshold
                0.0,   // firing_threshold_limit (0 = no limit)
                0.1,   // leak_coefficient
                -60.0, // resting_potential
                0,     // neuron_type
                2,     // refractory_period
                1.0,   // excitability
                5,     // consecutive_fire_limit
                10,    // snooze_length
                false, // mp_charge_accumulation
            )
            .unwrap();

        let neuron2_id = manager
            .add_neuron(
                &cortical_id,
                1,
                0,
                0, // coordinates
                100.0,
                f32::MAX, // firing_threshold_limit (MAX = no limit, SIMD-friendly encoding)
                0.1,
                -60.0,
                0,
                2,
                1.0,
                5,
                10,
                false,
            )
            .unwrap();

        // Test create_synapse (creation should succeed)
        manager
            .create_synapse(
                neuron1_id, neuron2_id, 128.0, // weight
                64.0,  // psp
                0,     // excitatory
            )
            .unwrap();

        // Note: Synapse retrieval/update/removal tests require full NPU propagation engine initialization
        // which is beyond the scope of this unit test. The important part is that create_synapse succeeds.
        println!("✅ Synapse creation test passed");
    }

    #[test]
    fn test_apply_cortical_mapping_missing_rules_is_ok() {
        // This guards against a regression where deleting a mapping causes a 500 because
        // synapse regeneration treats "no mapping rules" as an error.
        let mut manager = ConnectomeManager::new_for_testing();

        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };

        let src_id = CorticalID::try_from_bytes(b"map_src_").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"map_dst_").unwrap();

        let src_area = CorticalArea::new(
            src_id,
            0,
            "src".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();

        let dst_area = CorticalArea::new(
            dst_id,
            1,
            "dst".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(dst_area).unwrap();

        // No cortical_mapping_dst property set -> should be Ok(0), not an error
        let count = manager
            .apply_cortical_mapping_for_pair(&src_id, &dst_id)
            .unwrap();
        assert_eq!(count, 0);

        // Now create then delete mapping; missing destination rules should still be Ok(0)
        manager
            .update_cortical_mapping(
                &src_id,
                &dst_id,
                vec![serde_json::json!({"morphology_id":"m1"})],
            )
            .unwrap();
        manager
            .update_cortical_mapping(&src_id, &dst_id, vec![])
            .unwrap();

        let count2 = manager
            .apply_cortical_mapping_for_pair(&src_id, &dst_id)
            .unwrap();
        assert_eq!(count2, 0);
    }

    #[test]
    fn test_get_mapping_rules_for_destination_supports_legacy_key() {
        let dst_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();
        let mapping_dst = serde_json::json!({
            "csrc0002": [
                {"morphology_id": "m1"}
            ]
        });
        let mapping_obj = mapping_dst.as_object().expect("mapping must be an object");

        let rules = ConnectomeManager::get_mapping_rules_for_destination(mapping_obj, &dst_id)
            .expect("legacy destination key should resolve");
        assert_eq!(rules.len(), 1);
        assert_eq!(
            rules[0].get("morphology_id").and_then(|v| v.as_str()),
            Some("m1")
        );
    }

    #[test]
    fn test_get_neuron_properties_always_includes_neuron_state_keys() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::RustNPU;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "TestNPU",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        let area_id = CorticalID::try_from_bytes(b"cst_nsp_").unwrap();
        let area = CorticalArea::new(
            area_id,
            0,
            "n".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();

        manager.add_cortical_area(area).unwrap();
        let nid = manager
            .add_neuron(
                &area_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();

        let props = manager
            .get_neuron_properties(nid)
            .expect("neuron properties");
        for key in [
            "consecutive_fire_count",
            "consecutive_fire_limit",
            "snooze_period",
            "membrane_potential",
            "threshold",
            "refractory_countdown",
            "mp_charge_accumulation",
            "neuron_type",
            "mp_driven_psp",
            "psp_uniform_distribution",
            "leak_coefficient",
            "resting_potential",
            "excitability",
            "threshold_limit",
            "refractory_period",
        ] {
            assert!(props.contains_key(key), "missing neuron state key: {key}");
        }
    }

    #[test]
    fn test_mapping_deletion_prunes_synapses_between_areas() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::RustNPU;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        use std::sync::Arc;

        // Create NPU and manager (small capacities for a deterministic unit test)
        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "TestNPU",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        // Create two cortical areas
        let src_id = CorticalID::try_from_bytes(b"cst_src_").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"cst_dst_").unwrap();

        let src_area = CorticalArea::new(
            src_id,
            0,
            "src".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let dst_area = CorticalArea::new(
            dst_id,
            1,
            "dst".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(dst_area).unwrap();

        // Add a couple neurons to each area
        let s0 = manager
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let s1 = manager
            .add_neuron(&src_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t0 = manager
            .add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t1 = manager
            .add_neuron(&dst_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        // Create synapses that represent an established mapping between the two areas
        manager.create_synapse(s0, t0, 128.0, 200.0, 0).unwrap();
        manager.create_synapse(s1, t1, 128.0, 200.0, 0).unwrap();

        // Build index once before pruning
        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 2);
        }

        // Simulate mapping deletion and regeneration: should prune synapses and not re-add any
        manager
            .update_cortical_mapping(&src_id, &dst_id, vec![])
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();
        assert_eq!(created, 0);

        // Verify synapses are gone (invalidated) and no outgoing synapses remain from the sources
        {
            let mut npu = dyn_npu.lock().unwrap();
            // Pruning invalidates synapses; rebuild the index so counts/outgoing queries reflect the current state.
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 0);
            assert!(npu.get_outgoing_synapses(s0 as u32).is_empty());
            assert!(npu.get_outgoing_synapses(s1 as u32).is_empty());
        }
    }

    #[test]
    fn test_mapping_update_prunes_synapses_between_areas() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::RustNPU;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, IOCorticalAreaConfigurationFlag,
        };
        use std::sync::Arc;

        // Create NPU and manager (small capacities for a deterministic unit test)
        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "TestNPU",
        ));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        // Seed core morphologies so mapping regeneration can resolve function morphologies (e.g. "episodic_memory").
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        // Create two cortical areas
        // Use valid custom cortical IDs (the `cst...` namespace).
        let src_id = CorticalID::try_from_bytes(b"cstupds1").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"cstupdt1").unwrap();

        let src_area = CorticalArea::new(
            src_id,
            0,
            "src".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let dst_area = CorticalArea::new(
            dst_id,
            0,
            "dst".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(dst_area).unwrap();

        // Add a couple neurons to each area
        let s0 = manager
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let s1 = manager
            .add_neuron(&src_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t0 = manager
            .add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t1 = manager
            .add_neuron(&dst_id, 1, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        // Create synapses that represent an established mapping between the two areas
        manager.create_synapse(s0, t0, 128.0, 200.0, 0).unwrap();
        manager.create_synapse(s1, t1, 128.0, 200.0, 0).unwrap();

        // Build index once before pruning
        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 2);
        }

        // Update mapping rules (non-empty) and regenerate.
        // This should prune the existing A→B synapses before re-applying the mapping.
        //
        // Use "episodic_memory" morphology to avoid creating physical synapses; the key assertion is that
        // the pre-existing synapses were pruned on update.
        manager
            .update_cortical_mapping(
                &src_id,
                &dst_id,
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": [1],
                    "postSynapticCurrent_multiplier": 1,
                    "plasticity_flag": false,
                    "plasticity_constant": 0,
                    "ltp_multiplier": 0,
                    "ltd_multiplier": 0,
                    "plasticity_window": 0,
                })],
            )
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();
        assert_eq!(created, 0);

        // Verify synapses are gone and no outgoing synapses remain from the sources
        {
            let mut npu = dyn_npu.lock().unwrap();
            // Pruning invalidates synapses; rebuild the index so counts/outgoing queries reflect the current state.
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_synapse_count(), 0);
            assert!(npu.get_outgoing_synapses(s0 as u32).is_empty());
            assert!(npu.get_outgoing_synapses(s1 as u32).is_empty());
        }
    }

    #[test]
    fn test_upstream_area_tracking() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Test that upstream_cortical_areas property is maintained correctly
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID,
        };

        // Create test manager with NPU
        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());

        // Seed the morphology registry with core morphologies so mapping regeneration can run.
        // (new_for_testing_with_npu() intentionally starts empty.)
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        // Create source area
        let src_id = CorticalID::try_from_bytes(b"csrc0000").unwrap();
        let src_area = CorticalArea::new(
            src_id,
            0,
            "Source Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        let src_idx = manager.add_cortical_area(src_area).unwrap();

        // Create destination area (memory area)
        let dst_id = CorticalID::try_from_bytes(b"cdst0000").unwrap();
        let dst_area = CorticalArea::new(
            dst_id,
            0,
            "Dest Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        manager.add_cortical_area(dst_area).unwrap();

        // Verify upstream_cortical_areas property was initialized to empty array
        {
            let dst_area = manager.get_cortical_area(&dst_id).unwrap();
            let upstream = dst_area.properties.get("upstream_cortical_areas").unwrap();
            assert!(
                upstream.as_array().unwrap().is_empty(),
                "Upstream areas should be empty initially"
            );
        }

        // Create a mapping from src to dst
        let mapping_data = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        manager
            .update_cortical_mapping(&src_id, &dst_id, mapping_data)
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();

        // Verify src_idx was added to dst's upstream_cortical_areas
        {
            let upstream_areas = manager.get_upstream_cortical_areas(&dst_id);
            assert_eq!(upstream_areas.len(), 1, "Should have 1 upstream area");
            assert_eq!(
                upstream_areas[0], src_idx,
                "Upstream area should be src_idx"
            );
        }

        // Delete the mapping
        manager
            .update_cortical_mapping(&src_id, &dst_id, vec![])
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();

        // Verify src_idx was removed from dst's upstream_cortical_areas
        {
            let upstream_areas = manager.get_upstream_cortical_areas(&dst_id);
            assert_eq!(
                upstream_areas.len(),
                0,
                "Should have 0 upstream areas after deletion"
            );
        }
    }

    #[test]
    fn test_refresh_upstream_areas_for_associative_memory_pairs() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let a1_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();
        let a2_id = CorticalID::try_from_bytes(b"csrc0003").unwrap();
        let m1_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();
        let m2_id = CorticalID::try_from_bytes(b"mmem0003").unwrap();

        let a1_area = CorticalArea::new(
            a1_id,
            0,
            "A1".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        let a2_area = CorticalArea::new(
            a2_id,
            0,
            "A2".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();

        let mut m1_area = CorticalArea::new(
            m1_id,
            0,
            "M1".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        m1_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        m1_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        let mut m2_area = CorticalArea::new(
            m2_id,
            0,
            "M2".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        m2_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        m2_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        let a1_idx = manager.add_cortical_area(a1_area).unwrap();
        let a2_idx = manager.add_cortical_area(a2_area).unwrap();
        let m1_idx = manager.add_cortical_area(m1_area).unwrap();
        let m2_idx = manager.add_cortical_area(m2_area).unwrap();

        manager
            .add_neuron(&a1_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        manager
            .add_neuron(&a2_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        let episodic_mapping = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        manager
            .update_cortical_mapping(&a1_id, &m1_id, episodic_mapping.clone())
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&a1_id, &m1_id)
            .unwrap();
        manager
            .update_cortical_mapping(&a2_id, &m2_id, episodic_mapping)
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&a2_id, &m2_id)
            .unwrap();

        let assoc_mapping = vec![serde_json::json!({
            "morphology_id": "associative_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 5,
        })];
        manager
            .update_cortical_mapping(&m1_id, &m2_id, assoc_mapping.clone())
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&m1_id, &m2_id)
            .unwrap();
        // Second directed edge (bidirectional link is two explicit mappings, not auto-mirror).
        manager
            .update_cortical_mapping(&m2_id, &m1_id, assoc_mapping)
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&m2_id, &m1_id)
            .unwrap();

        let upstream_m1 = manager.get_upstream_cortical_areas(&m1_id);
        let upstream_m2 = manager.get_upstream_cortical_areas(&m2_id);
        assert_eq!(
            upstream_m1.len(),
            2,
            "M1 should have A1 and M2 as upstreams once both directed associative edges exist"
        );
        assert_eq!(
            upstream_m2.len(),
            2,
            "M2 should have A2 and M1 as upstreams"
        );

        manager.refresh_upstream_cortical_areas_from_mappings(&m1_id);
        manager.refresh_upstream_cortical_areas_from_mappings(&m2_id);

        let upstream_m1 = manager.get_upstream_cortical_areas(&m1_id);
        let upstream_m2 = manager.get_upstream_cortical_areas(&m2_id);
        assert_eq!(upstream_m1.len(), 2, "M1 upstreams unchanged after refresh");
        assert_eq!(upstream_m2.len(), 2, "M2 upstreams unchanged after refresh");
        assert!(upstream_m1.contains(&a1_idx));
        assert!(upstream_m1.contains(&m2_idx));
        assert!(upstream_m2.contains(&a2_idx));
        assert!(upstream_m2.contains(&m1_idx));

        // Fire upstream neurons and ensure burst processing works without altering upstream tracking.
        {
            let mut npu_lock = dyn_npu.lock().unwrap();
            let injected_a1 = npu_lock.inject_sensory_xyzp_by_id(&a1_id, &[(0, 0, 0, 1.0)]);
            let injected_a2 = npu_lock.inject_sensory_xyzp_by_id(&a2_id, &[(0, 0, 0, 1.0)]);
            assert_eq!(injected_a1, 1, "Expected A1 injection to match one neuron");
            assert_eq!(injected_a2, 1, "Expected A2 injection to match one neuron");
            npu_lock.process_burst().expect("Burst processing failed");
        }

        let upstream_m1 = manager.get_upstream_cortical_areas(&m1_id);
        let upstream_m2 = manager.get_upstream_cortical_areas(&m2_id);
        assert_eq!(
            upstream_m1.len(),
            2,
            "M1 should keep 2 upstreams after firing"
        );
        assert_eq!(
            upstream_m2.len(),
            2,
            "M2 should keep 2 upstreams after firing"
        );

        let episodic_upstream_m1 = manager.get_episodic_memory_upstream_cortical_areas(&m1_id);
        let episodic_upstream_m2 = manager.get_episodic_memory_upstream_cortical_areas(&m2_id);
        assert_eq!(
            episodic_upstream_m1,
            vec![a1_idx],
            "Episodic upstream list for M1 should exclude associative-only memory source M2"
        );
        assert_eq!(
            episodic_upstream_m2,
            vec![a2_idx],
            "Episodic upstream list for M2 should exclude associative-only memory source M1"
        );
    }

    #[test]
    fn test_memory_to_non_memory_requires_associative_morphology() {
        use crate::models::cortical_area::CorticalArea;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let memory_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let destination_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let memory_area = CorticalArea::new(
            memory_id,
            0,
            "Memory Area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        let destination_area = CorticalArea::new(
            destination_id,
            0,
            "Destination Area".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (1, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        manager.add_cortical_area(memory_area).unwrap();
        manager.add_cortical_area(destination_area).unwrap();

        let invalid = manager.update_cortical_mapping(
            &memory_id,
            &destination_id,
            vec![serde_json::json!({"morphology_id": "episodic_memory"})],
        );
        assert!(matches!(invalid, Err(BduError::InvalidMorphology(_))));

        manager
            .update_cortical_mapping(
                &memory_id,
                &destination_id,
                vec![serde_json::json!({"morphology_id": "associative_memory"})],
            )
            .unwrap();
    }

    #[test]
    fn test_sequential_memory_is_a_memory_self_loop_creating_no_synapses() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let memory_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let other_memory_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();
        let plain_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        for (id, name, cortical_type, x) in [
            (
                memory_id,
                "Memory A",
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
                0,
            ),
            (
                other_memory_id,
                "Memory B",
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
                2,
            ),
            (
                plain_id,
                "Plain",
                CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
                4,
            ),
        ] {
            let is_memory = matches!(cortical_type, CorticalAreaType::Memory(_));
            let mut area = CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (x, 0, 0).into(),
                cortical_type,
            )
            .unwrap();
            if is_memory {
                area.properties
                    .insert("is_mem_type".to_string(), serde_json::json!(true));
            }
            manager.add_cortical_area(area).unwrap();
        }

        let rule = || {
            serde_json::json!({
                "morphology_id": "sequential_memory",
                "morphology_scalar": 1,
                "postSynapticCurrent_multiplier": 1.0,
                "plasticity_flag": false,
                "synaptic_delay_bursts": 2,
            })
        };

        // To another memory area, from a non-memory area, and to a non-memory area: rejected.
        for (src, dst) in [
            (memory_id, other_memory_id),
            (plain_id, plain_id),
            (memory_id, plain_id),
        ] {
            let err = manager.update_cortical_mapping(&src, &dst, vec![rule()]);
            assert!(
                matches!(err, Err(BduError::InvalidMorphology(_))),
                "{src} -> {dst}: {err:?}"
            );
        }
        // A second one on the same area is rejected.
        let twice = manager.update_cortical_mapping(&memory_id, &memory_id, vec![rule(), rule()]);
        assert!(
            matches!(twice, Err(BduError::InvalidMorphology(ref m)) if m.contains("at most one")),
            "{twice:?}"
        );

        // The self-loop on a memory area is accepted and creates no synapses.
        manager
            .add_neuron(
                &memory_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        manager
            .update_cortical_mapping(&memory_id, &memory_id, vec![rule()])
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&memory_id, &memory_id)
            .unwrap();
        assert_eq!(created, 0, "sequential_memory creates no synapses");
        assert_eq!(manager.count_mapping_synapses(&memory_id, &memory_id), 0);
    }

    #[test]
    fn test_memory_twin_created_for_memory_mapping() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let src_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let dst_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();

        let src_area = CorticalArea::new(
            src_id,
            0,
            "Source Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let mut dst_area = CorticalArea::new(
            dst_id,
            0,
            "Memory Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        dst_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        dst_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(dst_area).unwrap();

        let mapping_data = vec![serde_json::json!({
            "morphology_id": "episodic_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        manager
            .update_cortical_mapping(&src_id, &dst_id, mapping_data)
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();

        let memory_area = manager.get_cortical_area(&dst_id).unwrap();
        let twin_map = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .expect("memory_twin_areas should be set");
        let twin_id_str = twin_map
            .get(&src_id.as_base_64())
            .and_then(|v| v.as_str())
            .expect("Missing twin entry for upstream area");
        let twin_id = CorticalID::try_from_base_64(twin_id_str).unwrap();
        let mapping = memory_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&twin_id.as_base_64()))
            .and_then(|v| v.as_array())
            .expect("Missing memory replay mapping for twin area");
        let uses_episodic = mapping.iter().any(|rule| {
            rule.get("morphology_id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id == "episodic_memory")
        });
        assert!(
            uses_episodic,
            "Expected episodic_memory mapping from memory to its twin"
        );

        let twin_area = manager.get_cortical_area(&twin_id).unwrap();
        assert!(matches!(
            twin_area.cortical_type,
            CorticalAreaType::Custom(_)
        ));
        assert_eq!(
            twin_area
                .properties
                .get("memory_twin_of")
                .and_then(|v| v.as_str()),
            Some(src_id.as_base_64().as_str())
        );
        assert_eq!(
            twin_area
                .properties
                .get("memory_twin_for")
                .and_then(|v| v.as_str()),
            Some(dst_id.as_base_64().as_str())
        );
    }

    #[test]
    fn generated_memory_twin_joins_source_region_not_root() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(
                    child_id,
                    "Color Detector".to_string(),
                    RegionType::Undefined,
                )
                .unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let src_id = CorticalID::try_from_bytes(b"ckernel1").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmemclr1").unwrap();
        let src_area = CorticalArea::new(
            src_id,
            0,
            "Color Kernel".to_string(),
            CorticalAreaDimensions::new(3, 3, 3).unwrap(),
            (40, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mem_area = CorticalArea::new(
            mem_id,
            0,
            "Color Memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (52, 16, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();
        manager
            .get_brain_region_mut(&child_key)
            .unwrap()
            .add_area(src_id);
        manager
            .get_brain_region_mut(&child_key)
            .unwrap()
            .add_area(mem_id);

        let twin_id = manager
            .ensure_memory_twin_area(&mem_id, &src_id)
            .expect("twin should be created inside the source region");
        let twin = manager.get_cortical_area(&twin_id).unwrap();
        assert_eq!(twin.name, "Color_Kernel_twin");
        assert_eq!(twin.position.x, 44);
        assert_eq!(
            manager.get_parent_region_id_for_area(&twin_id).as_deref(),
            Some(child_key.as_str())
        );
        assert!(
            !manager
                .get_brain_region(&root_key)
                .unwrap()
                .contains_area(&twin_id),
            "generated twin must not be a root member"
        );
    }

    #[test]
    fn classifier_episodic_rebuild_purges_auto_twins_and_keeps_stamps() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(
                    child_id,
                    "Color Detector".to_string(),
                    RegionType::Undefined,
                )
                .unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let kernel_id = CorticalID::try_from_bytes(b"ckernel2").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mclfmem2").unwrap();
        let field_id = CorticalID::try_from_bytes(b"cfield02").unwrap();
        let mut kernel = CorticalArea::new(
            kernel_id,
            0,
            "Color Kernel".to_string(),
            CorticalAreaDimensions::new(3, 3, 3).unwrap(),
            (40, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        kernel.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{ "morphology_id": "episodic_memory" }]
            }),
        );
        let mut memory = CorticalArea::new(
            mem_id,
            0,
            "Color Classifier_kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (52, 16, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        memory
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        memory.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("kernel_memory"),
        );
        let field = CorticalArea::new(
            field_id,
            0,
            "Input Canvas".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (10, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let auto_twin_id = manager.build_memory_twin_id(&mem_id, &kernel_id).unwrap();
        let mut auto_twin = CorticalArea::new(
            auto_twin_id,
            0,
            "Color_Kernel_twin".to_string(),
            CorticalAreaDimensions::new(3, 3, 3).unwrap(),
            (44, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        auto_twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(kernel_id.as_base_64()),
        );
        auto_twin.properties.insert(
            "memory_twin_for".to_string(),
            serde_json::json!(mem_id.as_base_64()),
        );
        let stamp_id = CorticalID::try_from_bytes(b"cstamp02").unwrap();
        let mut stamp = CorticalArea::new(
            stamp_id,
            0,
            "Color Classifier_Input Canvas_twin".to_string(),
            CorticalAreaDimensions::new(2, 2, 2).unwrap(),
            (78, 14, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        stamp.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("class_output"),
        );
        stamp
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        stamp.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(field_id.as_base_64()),
        );
        stamp.properties.insert(
            "memory_twin_for".to_string(),
            serde_json::json!(mem_id.as_base_64()),
        );
        memory.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({
                kernel_id.as_base_64(): auto_twin_id.as_base_64(),
                field_id.as_base_64(): stamp_id.as_base_64(),
            }),
        );

        manager.add_cortical_area(kernel).unwrap();
        manager.add_cortical_area(memory).unwrap();
        manager.add_cortical_area(field).unwrap();
        manager.add_cortical_area(auto_twin).unwrap();
        manager.add_cortical_area(stamp).unwrap();
        for area_id in [kernel_id, mem_id, field_id] {
            manager
                .get_brain_region_mut(&child_key)
                .unwrap()
                .add_area(area_id);
        }

        manager.rebuild_memory_twin_mappings().unwrap();

        assert!(
            manager.get_cortical_area(&auto_twin_id).is_none(),
            "classifier kernel episodic edge must not keep an auto twin"
        );
        assert!(manager.get_cortical_area(&stamp_id).is_some());
        assert_eq!(
            manager.get_parent_region_id_for_area(&stamp_id).as_deref(),
            Some(child_key.as_str())
        );
        assert!(!manager
            .get_brain_region(&root_key)
            .unwrap()
            .contains_area(&stamp_id));
        assert!(manager
            .ensure_memory_twin_area(&mem_id, &kernel_id)
            .is_err());
        assert!(manager.get_cortical_area(&auto_twin_id).is_none());
    }

    fn manager_with_npu() -> (
        ConnectomeManager,
        std::sync::Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
    ) {
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = std::sync::Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);
        (manager, dyn_npu)
    }

    fn custom_area_1x1x1(
        bytes: &[u8; 8],
        name: &str,
    ) -> crate::models::cortical_area::CorticalArea {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };
        crate::models::cortical_area::CorticalArea::new(
            CorticalID::try_from_bytes(bytes).unwrap(),
            0,
            name.to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap()
    }

    /// The area's `neuron_constant_leak` reaches every way a neuron is created, and an in-place
    /// update reaches the live neurons.
    #[test]
    fn area_constant_leak_reaches_created_neurons_and_live_updates() {
        let (mut manager, dyn_npu) = manager_with_npu();
        let mut area = custom_area_1x1x1(b"cclkbld1", "pacer");
        area.dimensions =
            feagi_structures::genomic::cortical_area::CorticalAreaDimensions::new(2, 1, 1).unwrap();
        area.properties
            .insert("leak_coefficient".to_string(), serde_json::json!(0.0));
        area.properties
            .insert("neuron_constant_leak".to_string(), serde_json::json!(0.3));
        area.properties
            .insert("firing_threshold".to_string(), serde_json::json!(100.0));
        area.properties.insert(
            "mp_charge_accumulation".to_string(),
            serde_json::json!(true),
        );
        let area_id = area.cortical_id;
        let idx = manager.add_cortical_area(area).unwrap();
        manager.create_neurons_for_area(&area_id).unwrap();
        let single = manager
            .add_neuron(
                &area_id, 5, 0, 0, 100.0, 0.0, 0.0, 0.0, 0, 0, 1.0, 0, 0, true,
            )
            .unwrap() as u32;
        let batch = manager
            .batch_create_neurons(
                &area_id,
                vec![(6, 0, 0, 100.0, 0.0, 0.0, 0.0, 0, 0, 1.0, 0, 0, true)],
            )
            .unwrap()[0] as u32;
        let mut ids = dyn_npu.lock().unwrap().get_neurons_in_cortical_area(idx);
        assert!(ids.contains(&single) && ids.contains(&batch));
        ids.sort_unstable();

        // Charge every neuron at burst 1; with g = 0 the membrane falls by c per idle burst.
        let membrane_at = |burst: u64, id: u32| -> f32 {
            let npu = dyn_npu.lock().unwrap();
            while npu.get_burst_count() < burst {
                npu.process_burst().unwrap();
            }
            npu.get_neuron_property_by_index(id as usize, "membrane_potential")
                .unwrap()
        };
        {
            let mut npu = dyn_npu.lock().unwrap();
            let pairs: Vec<(feagi_npu_neural::types::NeuronId, f32)> = ids
                .iter()
                .map(|&id| (feagi_npu_neural::types::NeuronId(id), 5.0))
                .collect();
            npu.inject_sensory_with_potentials(&pairs);
            npu.process_burst().unwrap();
        }
        for &id in &ids {
            let v = membrane_at(4, id);
            assert!((v - (5.0 - 3.0 * 0.3)).abs() < 1e-5, "{id}: {v}");
        }

        // A live update catches up with 0.3 first, then applies 0.0 from the same burst.
        let updated = dyn_npu
            .lock()
            .unwrap()
            .update_cortical_area_constant_leak(idx, 0.0);
        assert_eq!(updated, ids.len());
        for &id in &ids {
            assert!(
                (membrane_at(8, id) - (5.0 - 3.0 * 0.3)).abs() < 1e-5,
                "{id}"
            );
        }
    }

    /// Item 6: a `cortical_mapping_dst` entry whose destination was dropped from the index
    /// (what `delete_modulator` used to leave behind) must not abort the cascade or touch
    /// unrelated mappings.
    #[test]
    fn test_detach_mappings_tolerates_stale_destination_and_keeps_other_synapses() {
        let (mut manager, dyn_npu) = manager_with_npu();
        let src = custom_area_1x1x1(b"cdetsrc1", "src");
        let sink = custom_area_1x1x1(b"cdetsnk1", "sink");
        let stale = custom_area_1x1x1(b"cdetstl1", "stale");
        let (src_id, sink_id, stale_id) = (src.cortical_id, sink.cortical_id, stale.cortical_id);
        manager.add_cortical_area(src).unwrap();
        manager.add_cortical_area(sink).unwrap();
        manager.add_cortical_area(stale).unwrap();
        let s0 = manager
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let k0 = manager
            .add_neuron(
                &sink_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false,
            )
            .unwrap();
        manager.create_synapse(s0, k0, 1.0, 1.0, 0).unwrap();
        dyn_npu.lock().unwrap().rebuild_synapse_index();
        manager
            .update_cortical_mapping(
                &src_id,
                &sink_id,
                vec![serde_json::json!({"morphology_id": "all_to_all"})],
            )
            .unwrap();
        manager
            .update_cortical_mapping(
                &src_id,
                &stale_id,
                vec![serde_json::json!({"morphology_id": "all_to_all"})],
            )
            .unwrap();
        assert_eq!(
            dyn_npu
                .lock()
                .unwrap()
                .get_outgoing_synapses(s0 as u32)
                .len(),
            1,
            "precondition: src -> sink synapse exists"
        );
        // Thin delete: area and idx gone, mapping entry on `src` left behind.
        manager.remove_cortical_area(&stale_id).unwrap();

        let (cleared, pruned_in, pruned_out) = manager
            .detach_cortical_area_mappings(&stale_id)
            .expect("stale destination must not abort the detach");
        assert_eq!((cleared, pruned_in, pruned_out), (1, 0, 0));

        let src_mapping = manager
            .get_cortical_area(&src_id)
            .unwrap()
            .properties
            .get("cortical_mapping_dst")
            .cloned()
            .unwrap();
        assert!(src_mapping.get(stale_id.as_base_64()).is_none());
        assert!(src_mapping.get(sink_id.as_base_64()).is_some());
        let outgoing = dyn_npu.lock().unwrap().get_outgoing_synapses(s0 as u32);
        assert_eq!(outgoing.len(), 1, "src -> sink synapse must survive");
    }

    /// Item 1: a MEMORY area mapped to a CUSTOM area with `associative_memory` starts with
    /// no synapses and grows one per co-firing (memory neuron, destination neuron) pair.
    #[test]
    fn test_memory_to_custom_associative_mapping_learns_synapses_on_cofire() {
        use feagi_npu_burst_engine::fire_structures::FIRE_KIND_EPISODIC_MEMORY;
        use feagi_npu_neural::types::NeuronId;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        const MEMORY_NEURON_ID_START: u32 = 50_000_000;

        let (mut manager, dyn_npu) = manager_with_npu();
        let mem_id = CorticalID::try_from_bytes(b"mmemcus1").unwrap();
        let mut mem_area = crate::models::cortical_area::CorticalArea::new(
            mem_id,
            0,
            "Memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        let dst = custom_area_1x1x1(b"cmemdst1", "Drive");
        let dst_id = dst.cortical_id;
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(dst).unwrap();
        let d0 = manager
            .add_neuron(
                &dst_id,
                0,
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

        manager
            .update_cortical_mapping(
                &mem_id,
                &dst_id,
                vec![serde_json::json!({
                    "morphology_id": "associative_memory",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": true,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "plasticity_window": 1,
                })],
            )
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&mem_id, &dst_id)
            .unwrap();
        assert_eq!(
            created, 0,
            "associative rules start without physical synapses"
        );

        let mem_idx = manager.get_cortical_idx(&mem_id).unwrap();
        let dst_idx = manager.get_cortical_idx(&dst_id).unwrap();
        {
            let npu = dyn_npu.lock().unwrap();
            let tracked = npu.get_all_fire_ledger_configs();
            assert!(tracked.iter().any(|(idx, _)| *idx == mem_idx));
            assert!(tracked.iter().any(|(idx, _)| *idx == dst_idx));
        }

        let mem_neuron = MEMORY_NEURON_ID_START + 1;
        let mut npu = dyn_npu.lock().unwrap();
        npu.register_dynamic_neuron_mapping(mem_neuron, mem_id);
        for _ in 0..3 {
            npu.inject_memory_neuron_to_fcl_with_kind(
                mem_neuron,
                mem_idx,
                2.0,
                FIRE_KIND_EPISODIC_MEMORY,
            );
            npu.inject_sensory_with_potentials(&[(NeuronId(d0 as u32), 128.0)]);
            npu.process_burst().unwrap();
        }
        let out = npu.get_outgoing_synapses(mem_neuron);
        assert_eq!(
            out.len(),
            1,
            "co-firing must create the memory -> destination synapse"
        );
        assert_eq!(out[0].0, d0 as u32);
    }

    /// Item 7: a block_to_block self-mapping with delay 1 keeps a neuron firing every burst.
    #[test]
    fn test_block_to_block_self_mapping_fires_every_burst() {
        use feagi_npu_neural::types::NeuronId;
        let (mut manager, dyn_npu) = manager_with_npu();
        let mut area = custom_area_1x1x1(b"cselfmap", "Osc");
        area.properties
            .insert("postsynaptic_current".to_string(), serde_json::json!(30.0));
        area.properties
            .insert("firing_threshold".to_string(), serde_json::json!(0.1));
        let area_id = area.cortical_id;
        manager.add_cortical_area(area).unwrap();
        let n = manager
            .add_neuron(
                &area_id,
                0,
                0,
                0,
                0.1,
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
        manager
            .update_cortical_mapping(
                &area_id,
                &area_id,
                vec![serde_json::json!({
                    "morphology_id": "block_to_block",
                    "morphology_scalar": [1, 1, 1],
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false,
                    "synaptic_delay_bursts": 1,
                })],
            )
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&area_id, &area_id)
            .unwrap();
        assert_eq!(created, 1);

        let mut npu = dyn_npu.lock().unwrap();
        npu.inject_sensory_with_potentials(&[(NeuronId(n as u32), 1.0)]);
        let pattern: Vec<bool> = (0..8)
            .map(|_| {
                npu.process_burst()
                    .unwrap()
                    .fired_neurons
                    .contains(&NeuronId(n as u32))
            })
            .collect();
        assert!(
            pattern.iter().all(|fired| *fired),
            "self-mapped neuron must fire on every burst, got {pattern:?}"
        );
    }

    #[test]
    fn memory_area_properties_drive_associative_lif_params() {
        use crate::models::cortical_area::CorticalArea;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };

        let (mut manager, dyn_npu) = manager_with_npu();
        let id = CorticalID::try_from_bytes(b"mmem0410").unwrap();
        let mut area = CorticalArea::new(
            id,
            0,
            "Memory LIF".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        area.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        area.properties
            .insert("firing_threshold".to_string(), serde_json::json!(3.0));
        area.properties
            .insert("firing_threshold_limit".to_string(), serde_json::json!(0.0));
        area.properties
            .insert("refractory_period".to_string(), serde_json::json!(2));
        area.properties
            .insert("consecutive_fire_limit".to_string(), serde_json::json!(0));
        area.properties
            .insert("snooze_period".to_string(), serde_json::json!(4));
        area.properties.insert(
            "replay_trigger".to_string(),
            serde_json::json!("recall_only"),
        );
        let idx = manager.add_cortical_area(area).unwrap();

        let p = dyn_npu
            .lock()
            .unwrap()
            .get_memory_associative_lif_params(idx)
            .expect("memory area registration must set its associative LIF params");
        assert_eq!(p.threshold, 3.0);
        assert_eq!(p.threshold_limit, f32::MAX);
        assert_eq!(p.excitability, 1.0);
        assert_eq!(p.refractory_period, 2);
        assert_eq!(p.consecutive_fire_limit, u16::MAX);
        assert_eq!(p.snooze_period, 4);
        assert!(p.replay_recall_only, "replay_trigger must reach the NPU");

        // Live update through the regular per-area setter takes effect without restart.
        dyn_npu
            .lock()
            .unwrap()
            .update_cortical_area_threshold(idx, 5.0);
        let p = dyn_npu
            .lock()
            .unwrap()
            .get_memory_associative_lif_params(idx)
            .unwrap();
        assert_eq!(p.threshold, 5.0);
    }

    #[test]
    fn default_memory_firing_threshold_drives_associative_lif_params() {
        use crate::models::cortical_area::CorticalArea;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };

        let (mut manager, dyn_npu) = manager_with_npu();
        let id = CorticalID::try_from_bytes(b"mmem0411").unwrap();
        let mut area = CorticalArea::new(
            id,
            0,
            "Memory default".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        area.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        area.properties.insert(
            "firing_threshold".to_string(),
            serde_json::json!(feagi_evolutionary::DEFAULT_MEMORY_FIRING_THRESHOLD),
        );
        let idx = manager.add_cortical_area(area).unwrap();
        let p = dyn_npu
            .lock()
            .unwrap()
            .get_memory_associative_lif_params(idx)
            .expect("memory area registration must set its associative LIF params");
        assert_eq!(p.threshold, 1.0);
    }

    #[test]
    fn test_associative_memory_between_memory_areas_creates_synapses() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let m1_id = CorticalID::try_from_bytes(b"mmem0402").unwrap();
        let m2_id = CorticalID::try_from_bytes(b"mmem0403").unwrap();

        let mut m1_area = CorticalArea::new(
            m1_id,
            0,
            "Memory M1".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        m1_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        m1_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        let mut m2_area = CorticalArea::new(
            m2_id,
            0,
            "Memory M2".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        m2_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        m2_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        manager.add_cortical_area(m1_area).unwrap();
        manager.add_cortical_area(m2_area).unwrap();

        manager
            .add_neuron(&m1_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        manager
            .add_neuron(&m2_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        let mapping_data = vec![serde_json::json!({
            "morphology_id": "associative_memory",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 5,
        })];
        manager
            .update_cortical_mapping(&m1_id, &m2_id, mapping_data)
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&m1_id, &m2_id)
            .unwrap();
        assert!(
            created > 0,
            "Expected associative memory mapping between memory areas to create synapses"
        );
        let npu_guard = dyn_npu.lock().unwrap();
        let assoc_tagged =
            npu_guard.count_synapses_with_edge_flag_bits(SYNAPSE_EDGE_ASSOCIATIVE_MEMORY);
        assert!(
            assoc_tagged >= 1,
            "associative_memory connectome path should stamp SYNAPSE_EDGE_ASSOCIATIVE_MEMORY on created synapses"
        );
    }

    #[test]
    fn test_kernel_scan_twin_matches_the_class_input() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let field_id = CorticalID::try_from_bytes(b"cfld0001").unwrap();
        let class_id = CorticalID::try_from_bytes(b"ccls0001").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();

        let field_area = CorticalArea::new(
            field_id,
            0,
            "Field".to_string(),
            CorticalAreaDimensions::new(8, 6, 4).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let class_area = CorticalArea::new(
            class_id,
            0,
            "Class".to_string(),
            CorticalAreaDimensions::new(1, 1, 5).unwrap(),
            (20, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "KernelMem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (40, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area.properties.insert(
            "classifier_class_area_id".to_string(),
            serde_json::json!(class_id.as_base_64()),
        );

        manager.add_cortical_area(field_area).unwrap();
        manager.add_cortical_area(class_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();

        let mapping_data = vec![serde_json::json!({
            "morphology_id": "episodic_scan",
            "morphology_scalar": 1,
            "postSynapticCurrent_multiplier": 1.0,
        })];
        manager
            .update_cortical_mapping(&field_id, &mem_id, mapping_data)
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&field_id, &mem_id)
            .unwrap();

        let memory_area = manager.get_cortical_area(&mem_id).unwrap();
        let twin_map = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .expect("memory_twin_areas should be set");
        let twin_id_str = twin_map
            .get(&field_id.as_base_64())
            .and_then(|v| v.as_str())
            .expect("Missing scan twin entry");
        let twin_id = CorticalID::try_from_base_64(twin_id_str).unwrap();
        let twin_area = manager.get_cortical_area(&twin_id).unwrap();
        assert_eq!(twin_area.dimensions.width, 1);
        assert_eq!(twin_area.dimensions.height, 1);
        assert_eq!(
            twin_area.dimensions.depth, 5,
            "kernel mode output matches the 1x1xn class input"
        );
        assert_eq!(
            twin_area
                .properties
                .get("scan_twin")
                .and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            twin_area
                .properties
                .get("mp_driven_psp")
                .and_then(|v| v.as_bool()),
            Some(false),
            "kernel mode reports the class as depth z"
        );
        let has_replay = memory_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&twin_id.as_base_64()))
            .is_some();
        assert!(!has_replay, "scan twin must not receive memory_replay");
        let episodic_upstreams = manager.get_episodic_memory_upstream_cortical_areas(&mem_id);
        let field_idx = manager.get_cortical_idx(&field_id).unwrap();
        assert!(
            !episodic_upstreams.contains(&field_idx),
            "scan source must not enter episodic hash upstreams"
        );
    }

    #[test]
    fn test_scan_twin_rejects_class_area_that_is_not_one_by_one_by_n() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let field_id = CorticalID::try_from_bytes(b"cfld0002").unwrap();
        let class_id = CorticalID::try_from_bytes(b"ccls0002").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmem0003").unwrap();
        let field_area = CorticalArea::new(
            field_id,
            0,
            "Field".to_string(),
            CorticalAreaDimensions::new(8, 6, 4).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let class_area = CorticalArea::new(
            class_id,
            0,
            "Class".to_string(),
            CorticalAreaDimensions::new(2, 7, 4).unwrap(),
            (20, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "KernelMem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (40, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area.properties.insert(
            "classifier_class_area_id".to_string(),
            serde_json::json!(class_id.as_base_64()),
        );
        manager.add_cortical_area(field_area).unwrap();
        manager.add_cortical_area(class_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();

        let error = manager
            .ensure_scan_twin_area(&mem_id, &field_id)
            .expect_err("2x7x4 class area must not size a scan twin");
        assert!(
            error.to_string().contains("1x1xn"),
            "unexpected error: {error}"
        );
    }

    /// A reloaded genome keeps `memory_twin_of` but not `memory_twin_for`.
    /// The saved twin must still be indexed and bound for NPU replay.
    #[test]
    fn reloaded_twin_without_owner_field_is_bound_for_replay() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10)
            .expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let src_id = CorticalID::try_from_bytes(b"csrc0009").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmem0009").unwrap();
        // Not the hash-derived twin id, as in a genome saved by an older build.
        let twin_id = CorticalID::try_from_bytes(b"ctwin009").unwrap();
        let custom = |id: CorticalID, name: &str| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(2, 2, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap()
        };

        let mut src_area = custom(src_id, "source");
        src_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ mem_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
        );
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "memory".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ twin_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
        );
        let mut twin_area = custom(twin_id, "source_twin");
        twin_area.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(src_id.as_base_64()),
        );

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(twin_area).unwrap();

        let synapses_before = manager.get_synapse_count();
        manager.rebuild_memory_twin_mappings().unwrap();
        assert_eq!(
            manager.get_synapse_count(),
            synapses_before,
            "rebinding a saved twin must not regenerate synapses"
        );

        let indexed = manager
            .get_cortical_area(&mem_id)
            .unwrap()
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.get(src_id.as_base_64()))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        assert_eq!(
            indexed.as_deref(),
            Some(twin_id.as_base_64().as_str()),
            "the saved twin must be indexed, not replaced"
        );

        let mem_idx = manager.get_cortical_idx(&mem_id).unwrap();
        let src_idx = manager.get_cortical_idx(&src_id).unwrap();
        let twin_idx = manager.get_cortical_idx(&twin_id).unwrap();
        let bound = dyn_npu
            .lock()
            .unwrap()
            .get_memory_twin_mapping(mem_idx, src_idx)
            .map(|(idx, _)| idx);
        assert_eq!(
            bound,
            Some(twin_idx),
            "NPU replay must target the saved twin"
        );
    }

    /// A twin whose upstream area was deleted is an orphan. Rebuilding twin
    /// mappings must skip it instead of failing with "Upstream area not found".
    #[test]
    fn rebuild_memory_twin_mappings_skips_twin_with_missing_upstream() {
        use crate::models::cortical_area::CorticalArea;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let mem_id = CorticalID::try_from_bytes(b"mmem0010").unwrap();
        let twin_id = CorticalID::try_from_bytes(b"ctwin010").unwrap();
        // Never added to the manager: the upstream area is gone.
        let missing_upstream_id = CorticalID::try_from_bytes(b"cgone010").unwrap();

        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "memory".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ twin_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
        );
        let mut twin_area = CorticalArea::new(
            twin_id,
            0,
            "orphan_twin".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        twin_area.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(missing_upstream_id.as_base_64()),
        );
        twin_area.properties.insert(
            "memory_twin_for".to_string(),
            serde_json::json!(mem_id.as_base_64()),
        );
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(twin_area).unwrap();

        let restored = manager
            .rebuild_memory_twin_mappings()
            .expect("orphan twin must not fail the rebuild");
        assert_eq!(
            restored, 0,
            "no twin mapping is rebuilt for a missing upstream"
        );
        assert!(
            !manager
                .get_cortical_area(&mem_id)
                .unwrap()
                .properties
                .contains_key("memory_twin_areas"),
            "no index entry may be created for a missing upstream"
        );
    }

    /// Placing a twin that does not exist must fail, not skip: a region never lists a
    /// missing area.
    #[test]
    fn assign_generated_twin_region_rejects_a_missing_twin() {
        use crate::models::cortical_area::CorticalArea;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let upstream_id = CorticalID::try_from_bytes(b"cupa0011").unwrap();
        let memory_id = CorticalID::try_from_bytes(b"mmem0011").unwrap();
        let missing_twin_id = CorticalID::try_from_bytes(b"ctwn0011").unwrap();
        let area = CorticalArea::new(
            upstream_id,
            0,
            "upstream".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        manager.add_cortical_area(area).unwrap();

        let error = manager
            .assign_generated_twin_region(&missing_twin_id, &upstream_id, &memory_id)
            .expect_err("a missing twin must be an error");
        assert!(error.to_string().contains("not found"), "{error}");
        for region_id in manager.get_brain_region_ids() {
            assert!(!manager
                .get_brain_region(region_id)
                .unwrap()
                .contains_area(&missing_twin_id));
        }
    }

    // ---- Stray Custom/Memory area repair (root membership or no region) ----

    fn stray_fixture(
        stray_in_root: bool,
    ) -> (
        ConnectomeManager,
        String,
        CorticalID,
        CorticalID,
        CorticalID,
    ) {
        use feagi_structures::genomic::brain_regions::RegionID;
        use feagi_structures::genomic::cortical_area::{CustomCorticalType, MemoryCorticalType};
        let mut manager = ConnectomeManager::new_for_testing();
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);
        let root = BrainRegion::new(
            RegionID::new(),
            "root".to_string(),
            crate::models::RegionType::Undefined,
        )
        .unwrap();
        let root_id = root.region_id.to_string();
        manager.add_brain_region(root, None).unwrap();

        let up_id = CorticalID::try_from_bytes(b"cstr0001").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mstr0001").unwrap();
        let ipu_id = CorticalID::try_from_bytes(b"cstr0002").unwrap();
        let dims = CorticalAreaDimensions::new(1, 1, 1).unwrap();
        let up = CorticalArea::new(
            up_id,
            0,
            "upstream".to_string(),
            dims,
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut mem = CorticalArea::new(
            mem_id,
            0,
            "memory".to_string(),
            dims,
            (1, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        let mut up = up;
        up.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ mem_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
        );
        manager.add_cortical_area(up).unwrap();
        manager.add_cortical_area(mem).unwrap();
        if stray_in_root {
            let root = manager.get_brain_region_mut(&root_id).unwrap();
            root.add_area(up_id);
            root.add_area(mem_id);
        }
        (manager, root_id, up_id, mem_id, ipu_id)
    }

    fn assert_strays_repaired(manager: &ConnectomeManager, root_id: &str, ids: &[CorticalID]) {
        let recovered: Vec<String> = manager
            .get_brain_region_ids()
            .into_iter()
            .filter(|id| {
                manager
                    .get_brain_region(id)
                    .is_some_and(|r| r.name == RECOVERED_AREAS_REGION_NAME)
            })
            .cloned()
            .collect();
        assert_eq!(recovered.len(), 1, "exactly one Recovered Areas region");
        let region = manager.get_brain_region(&recovered[0]).unwrap();
        assert_eq!(
            manager
                .get_brain_region_hierarchy()
                .get_parent(&recovered[0])
                .map(|p| p.to_string()),
            Some(root_id.to_string())
        );
        for id in ids {
            assert!(region.contains_area(id));
            assert!(!manager.get_brain_region(root_id).unwrap().contains_area(id));
        }
    }

    fn twin_of(manager: &ConnectomeManager, up: &CorticalID, mem: &CorticalID) -> CorticalID {
        let twin = manager
            .get_cortical_area(mem)
            .and_then(|a| a.properties.get("memory_twin_areas"))
            .and_then(|v| v.get(up.as_base_64()))
            .and_then(|v| v.as_str())
            .and_then(|s| CorticalID::try_from_base_64(s).ok())
            .expect("twin must be indexed");
        assert!(manager.has_cortical_area(&twin));
        twin
    }

    #[test]
    fn strays_in_root_are_moved_and_twin_places_on_rebuild() {
        let (mut manager, root_id, up, mem, _) = stray_fixture(true);
        manager.rebuild_memory_twin_mappings().expect("rebuild");
        assert_strays_repaired(&manager, &root_id, &[up, mem]);
        let twin = twin_of(&manager, &up, &mem);
        let twin_region = manager.get_parent_region_id_for_area(&twin).unwrap();
        assert_ne!(twin_region, root_id);
    }

    #[test]
    fn strays_in_no_region_are_placed_and_twin_places_on_rebuild() {
        let (mut manager, root_id, up, mem, _) = stray_fixture(false);
        assert!(manager.get_parent_region_id_for_area(&mem).is_none());
        manager.rebuild_memory_twin_mappings().expect("rebuild");
        assert_strays_repaired(&manager, &root_id, &[up, mem]);
        let twin = twin_of(&manager, &up, &mem);
        assert_ne!(
            manager.get_parent_region_id_for_area(&twin).unwrap(),
            root_id
        );
    }

    #[test]
    fn stray_repair_survives_save_and_reload() {
        use feagi_evolutionary::{
            convert_hierarchical_to_flat, load_genome_from_json, GenomeMetadata, GenomeSignatures,
            GenomeStats, PhysiologyConfig, RuntimeGenome,
        };
        let (mut manager, root_id, up, mem, _) = stray_fixture(true);
        manager.rebuild_memory_twin_mappings().expect("rebuild");
        let mut genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "stray-round-trip".to_string(),
                genome_title: "stray".to_string(),
                genome_description: "".to_string(),
                version: "3.0".to_string(),
                timestamp: 0.0,
                brain_regions_root: Some(root_id.clone()),
            },
            cortical_areas: HashMap::new(),
            brain_regions: HashMap::new(),
            classifiers: HashMap::new(),
            io_plates: HashMap::new(),
            morphologies: feagi_evolutionary::MorphologyRegistry::new(),
            modulators: feagi_evolutionary::ModulatorRegistry::new(),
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
        for id in manager.get_cortical_area_ids() {
            genome
                .cortical_areas
                .insert(*id, manager.get_cortical_area(id).unwrap().clone());
        }
        for region_id in manager.get_brain_region_ids() {
            let mut region = manager.get_brain_region(region_id).unwrap().clone();
            if let Some(parent) = manager.get_brain_region_hierarchy().get_parent(region_id) {
                region.add_property("parent_region_id".to_string(), serde_json::json!(parent));
            }
            genome.brain_regions.insert(region_id.clone(), region);
        }
        let flat = convert_hierarchical_to_flat(&genome).unwrap();
        let loaded = load_genome_from_json(&flat.to_string()).unwrap();
        let recovered = loaded
            .brain_regions
            .values()
            .find(|r| r.name == RECOVERED_AREAS_REGION_NAME)
            .expect("Recovered Areas must survive save and reload");
        assert!(recovered.contains_area(&up) && recovered.contains_area(&mem));
        for region in loaded.brain_regions.values() {
            if region.name != RECOVERED_AREAS_REGION_NAME {
                assert!(!region.contains_area(&up) && !region.contains_area(&mem));
            }
        }
    }

    #[test]
    fn clean_hierarchy_gets_no_recovered_areas_region() {
        let (mut manager, root_id, up, mem, _) = stray_fixture(false);
        use feagi_structures::genomic::brain_regions::RegionID;
        let circuit = BrainRegion::new(
            RegionID::new(),
            "circuit".to_string(),
            crate::models::RegionType::Undefined,
        )
        .unwrap()
        .with_areas([up, mem]);
        manager.add_brain_region(circuit, Some(root_id)).unwrap();
        let before = manager.get_brain_region_ids().len();
        manager.rebuild_memory_twin_mappings().expect("rebuild");
        assert_eq!(manager.get_brain_region_ids().len(), before);
        assert!(manager.get_brain_region_ids().into_iter().all(|id| manager
            .get_brain_region(id)
            .unwrap()
            .name
            != RECOVERED_AREAS_REGION_NAME));
    }

    #[test]
    fn test_memory_twin_repair_on_load_preserves_replay_mapping() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::models::cortical_area::CorticalArea;
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu.clone());
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let src_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();

        let src_area = CorticalArea::new(
            src_id,
            0,
            "Source Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "Memory Area".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));

        manager.add_cortical_area(src_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();

        let twin_id = manager
            .build_memory_twin_id(&mem_id, &src_id)
            .expect("Failed to build twin id");
        let twin_area = CorticalArea::new(
            twin_id,
            0,
            "Source Area_twin".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(
                feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
            ),
        )
        .unwrap();
        manager.add_cortical_area(twin_area).unwrap();

        let repaired = manager
            .ensure_memory_twin_area(&mem_id, &src_id)
            .expect("Failed to repair twin");
        assert_eq!(repaired, twin_id);

        let mem_area = manager.get_cortical_area(&mem_id).unwrap();
        let twin_map = mem_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .expect("memory_twin_areas should be set");
        let twin_id_str = twin_map
            .get(&src_id.as_base_64())
            .and_then(|v| v.as_str())
            .expect("Missing twin entry for upstream area");
        assert_eq!(twin_id_str, twin_id.as_base_64());

        let replay_map = mem_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&twin_id.as_base_64()))
            .and_then(|v| v.as_array())
            .expect("Missing memory replay mapping for twin area");
        let uses_episodic = replay_map.iter().any(|rule| {
            rule.get("morphology_id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id == "episodic_memory")
        });
        assert!(
            uses_episodic,
            "Expected episodic_memory mapping from memory to its twin"
        );

        let twin_area = manager.get_cortical_area(&twin_id).unwrap();
        assert_eq!(
            twin_area
                .properties
                .get("memory_twin_of")
                .and_then(|v| v.as_str()),
            Some(src_id.as_base_64().as_str())
        );
        assert_eq!(
            twin_area
                .properties
                .get("memory_twin_for")
                .and_then(|v| v.as_str()),
            Some(mem_id.as_base_64().as_str())
        );
    }

    #[test]
    fn classifier_mapping_change_updates_kernel_slot_not_field() {
        let mut manager = ConnectomeManager::new_for_testing();
        let mut classifier = feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-1".to_string(),
            name: "demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: "mkmem1".to_string(),
            class_memory_id: "mcmem1".to_string(),
            error_area_id: "cerr0001".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        };
        manager.upsert_classifier(classifier.clone());
        let hash_after_upsert = manager.compute_classifiers_hash();
        assert_ne!(hash_after_upsert, 0, "upsert must publish classifiers_hash");
        let ignored = manager.apply_classifier_mapping_change(
            "cfield",
            "mcmem1",
            feagi_structures::genomic::classifiers::CLASSIFIER_SAMPLE_MORPHOLOGY,
            false,
        );
        assert!(ignored.is_empty());
        assert!(manager
            .get_classifier("clf-1")
            .unwrap()
            .sample_area_ids
            .is_empty());
        let updated = manager.apply_classifier_mapping_change(
            "csamp1",
            "mkmem1",
            feagi_structures::genomic::classifiers::CLASSIFIER_SAMPLE_MORPHOLOGY,
            false,
        );
        assert!(updated.is_empty());
        classifier = manager.get_classifier("clf-1").cloned().unwrap();
        assert_eq!(classifier.sample_area_ids, vec!["csamp1".to_string()]);
        let hash_after_kernel_bind = manager.compute_classifiers_hash();
        assert_ne!(
            hash_after_kernel_bind, hash_after_upsert,
            "binding a classifier input must change classifiers_hash"
        );
    }

    #[test]
    fn classifier_input_rules_apply_without_a_catalog_morphology() {
        use feagi_structures::genomic::classifiers::{
            CLASSIFIER_CLASS_MORPHOLOGY, CLASSIFIER_SAMPLE_MORPHOLOGY,
        };
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut manager = ConnectomeManager::new_for_testing();
        assert!(manager
            .morphology_registry
            .get(CLASSIFIER_SAMPLE_MORPHOLOGY)
            .is_none());
        assert!(manager
            .morphology_registry
            .get(CLASSIFIER_CLASS_MORPHOLOGY)
            .is_none());
        let src = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let dst = CorticalID::try_from_bytes(b"msamp001").unwrap();
        for morphology_id in [CLASSIFIER_SAMPLE_MORPHOLOGY, CLASSIFIER_CLASS_MORPHOLOGY] {
            let rule = serde_json::json!({
                "morphology_id": morphology_id,
                "morphology_scalar": [1, 1, 1],
                "postSynapticCurrent_multiplier": 1.0,
                "plasticity_flag": false,
                "synaptic_delay_bursts": 1,
            });
            let count = manager
                .apply_single_morphology_rule(&src, &dst, &rule)
                .unwrap_or_else(|error| {
                    panic!("{morphology_id} should apply without a catalog entry: {error}")
                });
            assert_eq!(
                count, 0,
                "{morphology_id} is an episodic encode and creates no synapses"
            );
        }
    }

    #[test]
    fn classifier_class_mapping_creates_a_matching_output() {
        use feagi_structures::genomic::classifiers::CLASSIFIER_CLASS_MORPHOLOGY;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let class_id = CorticalID::try_from_bytes(b"cclass01").unwrap();
        let sample_mem = CorticalID::try_from_bytes(b"msamp001").unwrap();
        let class_mem = CorticalID::try_from_bytes(b"mclass01").unwrap();
        let class_area = CorticalArea::new(
            class_id,
            0,
            "Class".to_string(),
            CorticalAreaDimensions::new(4, 3, 2).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let sample_area = CorticalArea::new(
            sample_mem,
            0,
            "sample_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        let class_memory = CorticalArea::new(
            class_mem,
            0,
            "class_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        manager.add_cortical_area(class_area).unwrap();
        manager.add_cortical_area(sample_area).unwrap();
        manager.add_cortical_area(class_memory).unwrap();
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-1".to_string(),
            name: "demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: sample_mem.as_base_64(),
            class_memory_id: class_mem.as_base_64(),
            error_area_id: "cerr0001".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });

        let removed = manager.apply_classifier_mapping_change(
            &class_id.as_base_64(),
            &class_mem.as_base_64(),
            CLASSIFIER_CLASS_MORPHOLOGY,
            false,
        );
        assert!(removed.is_empty());
        let classifier = manager.get_classifier("clf-1").unwrap();
        let output_id = classifier
            .binding_for_class(&class_id.as_base_64())
            .unwrap()
            .class_output_area_id
            .clone();
        let output = manager
            .get_cortical_area(&CorticalID::try_from_base_64(&output_id).unwrap())
            .unwrap();
        assert_eq!(
            (
                output.dimensions.width,
                output.dimensions.height,
                output.dimensions.depth
            ),
            (4, 3, 2)
        );
        assert_eq!(
            output
                .properties
                .get("classifier_role")
                .and_then(|value| value.as_str()),
            Some("class_output")
        );
        assert!(matches!(
            output.cortical_id.as_cortical_type().unwrap(),
            CorticalAreaType::Custom(_)
        ));
    }

    #[test]
    fn classifier_circuit_designates_sample_as_input_and_outputs() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::classifiers::CLASSIFIER_CLASS_MORPHOLOGY;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let root_id = RegionID::new();
        let circuit_id = RegionID::new();
        let root_key = root_id.to_string();
        let circuit_key = circuit_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(circuit_id, "Demo".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key),
            )
            .unwrap();

        let class_id = CorticalID::try_from_bytes(b"cclass01").unwrap();
        let sample_mem = CorticalID::try_from_bytes(b"msamp001").unwrap();
        let class_mem = CorticalID::try_from_bytes(b"mclass01").unwrap();
        let error_id = CorticalID::try_from_bytes(b"cerr0001").unwrap();
        let correct_id = CorticalID::try_from_bytes(b"cok00001").unwrap();
        let class_area = CorticalArea::new(
            class_id,
            0,
            "Class".to_string(),
            CorticalAreaDimensions::new(1, 1, 4).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let sample_area = CorticalArea::new(
            sample_mem,
            0,
            "sample_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        let class_memory = CorticalArea::new(
            class_mem,
            0,
            "class_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        let error_area = CorticalArea::new(
            error_id,
            0,
            "error".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        manager.add_cortical_area(class_area).unwrap();
        manager.add_cortical_area(sample_area).unwrap();
        manager.add_cortical_area(class_memory).unwrap();
        manager.add_cortical_area(error_area).unwrap();
        manager
            .add_cortical_area(
                CorticalArea::new(
                    correct_id,
                    0,
                    "correct".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
        {
            let circuit = manager
                .get_brain_region_mut(&circuit_key)
                .expect("classifier circuit");
            circuit
                .properties
                .insert("classifier_circuit".to_string(), serde_json::json!(true));
            circuit.add_area(sample_mem);
            circuit.add_area(class_mem);
            circuit.add_area(error_id);
            circuit.add_area(correct_id);
        }
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-io".to_string(),
            name: "Demo".to_string(),
            parent_region_id: circuit_key.clone(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: sample_mem.as_base_64(),
            class_memory_id: class_mem.as_base_64(),
            error_area_id: error_id.as_base_64(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: correct_id.as_base_64(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });

        let designated = |manager: &ConnectomeManager, key: &str| -> Vec<String> {
            manager
                .get_brain_region(&circuit_key)
                .unwrap()
                .properties
                .get(key)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        // No relay area is a member, so sample memory and class memory are the connectors.
        let mut expected_in = vec![sample_mem.as_base_64(), class_mem.as_base_64()];
        expected_in.sort();
        assert_eq!(designated(&manager, "designated_inputs"), expected_in);
        let mut expected = vec![error_id.as_base_64(), correct_id.as_base_64()];
        expected.sort();
        assert_eq!(
            designated(&manager, "designated_outputs"),
            expected,
            "error and correct areas are both circuit outputs"
        );

        // A PATCH of the lists is stored and survives a recompute (derived once, not every pass).
        let mut patch = HashMap::new();
        patch.insert(
            "designated_inputs".to_string(),
            serde_json::json!([sample_mem.as_base_64()]),
        );
        manager
            .update_brain_region_properties(&circuit_key, patch)
            .unwrap();
        manager.recompute_brain_region_io_registry().unwrap();
        assert_eq!(
            designated(&manager, "designated_inputs"),
            vec![sample_mem.as_base_64()],
            "classifier PATCH survives recompute"
        );
        let io = manager.recompute_brain_region_io_registry().unwrap();
        assert!(
            io.get(&circuit_key)
                .is_none_or(|(i, o)| i.is_empty() && o.is_empty()),
            "registry is observed traffic only"
        );

        manager.apply_classifier_mapping_change(
            &class_id.as_base_64(),
            &class_mem.as_base_64(),
            CLASSIFIER_CLASS_MORPHOLOGY,
            false,
        );
        let output_id = manager
            .get_classifier("clf-io")
            .unwrap()
            .binding_for_class(&class_id.as_base_64())
            .unwrap()
            .class_output_area_id
            .clone();
        let classifier = manager.get_classifier("clf-io").unwrap().clone();
        manager.upsert_classifier(classifier);
        let outs = designated(&manager, "designated_outputs");
        assert!(outs.contains(&error_id.as_base_64()));
        assert!(outs.contains(&output_id));
        assert!(!outs.contains(&class_mem.as_base_64()));
    }

    #[test]
    fn classifier_answer_delay_follows_the_class_input_rule() {
        let mut manager = ConnectomeManager::new_for_testing();
        let class_id = CorticalID::try_from_bytes(b"cdlycls1").unwrap();
        let class_mem = CorticalID::try_from_bytes(b"mdlymem1").unwrap();
        manager
            .add_cortical_area(
                CorticalArea::new(
                    class_id,
                    0,
                    "Class".to_string(),
                    feagi_structures::genomic::cortical_area::CorticalAreaDimensions::new(1, 1, 2)
                        .unwrap(),
                    (0, 0, 0).into(),
                    feagi_structures::genomic::cortical_area::CorticalAreaType::Custom(
                        feagi_structures::genomic::cortical_area::CustomCorticalType::LeakyIntegrateFire,
                    ),
                )
                .unwrap(),
            )
            .unwrap();
        let mut classifier = feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-delay".to_string(),
            name: "delay".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: vec![
                feagi_structures::genomic::classifiers::ClassifierClassBinding {
                    class_area_id: class_id.as_base_64(),
                    class_output_area_id: "out".to_string(),
                },
            ],
            sample_memory_id: "smem".to_string(),
            class_memory_id: class_mem.as_base_64(),
            error_area_id: "err".to_string(),
            reward_training: true,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        };
        assert_eq!(
            manager.classifier_answer_delay_bursts(&classifier),
            3,
            "no rule: one burst into class memory, one to fire the memory neuron, one replay"
        );
        manager
            .get_cortical_area_mut(&class_id)
            .unwrap()
            .properties
            .insert(
                "cortical_mapping_dst".to_string(),
                serde_json::json!({ class_mem.as_base_64(): [{"synaptic_delay_bursts": 3}] }),
            );
        assert_eq!(manager.classifier_answer_delay_bursts(&classifier), 5);
        classifier.class_bindings.clear();
        assert_eq!(manager.classifier_answer_delay_bursts(&classifier), 3);
    }

    fn eligibility_test_memory_area(
        bytes: &[u8; 8],
        name: &str,
    ) -> crate::models::cortical_area::CorticalArea {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, MemoryCorticalType,
        };
        let mut area = CorticalArea::new(
            CorticalID::try_from_bytes(bytes).unwrap(),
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
    }

    /// Manager with a sample memory -> class memory rstdp mapping that stores `stored`
    /// eligibility, registered on the NPU, plus one classifier over it.
    fn eligibility_fixture(
        reward_training: bool,
        stored: u32,
    ) -> (
        ConnectomeManager,
        std::sync::Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        CorticalID,
        CorticalID,
    ) {
        let (mut manager, npu) = manager_with_npu();
        let sample = eligibility_test_memory_area(b"melgsmp1", "sample");
        let class_mem = eligibility_test_memory_area(b"melgcls1", "class");
        let (sample_id, class_id) = (sample.cortical_id, class_mem.cortical_id);
        manager.add_cortical_area(sample).unwrap();
        manager.add_cortical_area(class_mem).unwrap();
        manager
            .update_cortical_mapping(
                &sample_id,
                &class_id,
                vec![serde_json::json!({
                    "morphology_id": "associative_memory",
                    "plasticity_flag": true,
                    "plasticity_mode": "rstdp",
                    "modulators": [],
                    "eligibility_decay_bursts": stored,
                    "plasticity_constant": 1,
                    "ltp_multiplier": 1,
                    "ltd_multiplier": 1,
                    "plasticity_window": 4
                })],
            )
            .unwrap();
        manager
            .apply_mapping_plasticity_in_place(&sample_id, &class_id)
            .unwrap();
        manager.replace_classifiers(HashMap::from([(
            "clf-elig".to_string(),
            feagi_structures::genomic::classifiers::Classifier {
                classifier_id: "clf-elig".to_string(),
                name: "elig".to_string(),
                parent_region_id: "root".to_string(),
                coordinates_3d: [0, 0, 0],
                sample_area_ids: Vec::new(),
                class_bindings: Vec::new(),
                sample_memory_id: sample_id.as_base_64(),
                class_memory_id: class_id.as_base_64(),
                error_area_id: "err".to_string(),
                reward_training,
                answer_feedback_area_id: None,
                correct_area_id: String::new(),
                reward_modulator_ids: Vec::new(),
                answer_latency_bursts: 0,
                learn_area_id: None,
                confidence_area_id: None,
                properties: HashMap::new(),
            },
        )]));
        (manager, npu, sample_id, class_id)
    }

    fn stored_and_npu_eligibility(
        manager: &ConnectomeManager,
        npu: &std::sync::Arc<
            feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>,
        >,
        sample_id: &CorticalID,
        class_id: &CorticalID,
    ) -> (u64, u32) {
        let stored = manager.get_mapping_rules(sample_id, class_id).unwrap()[0]
            ["eligibility_decay_bursts"]
            .as_u64()
            .unwrap();
        let npu_value = npu
            .lock()
            .unwrap()
            .stdp_mapping_params(
                manager.cortical_id_to_idx[sample_id],
                manager.cortical_id_to_idx[class_id],
            )
            .unwrap()
            .eligibility_decay_bursts;
        (stored, npu_value)
    }

    #[test]
    fn classifier_reward_eligibility_refreshes_on_sync_and_is_idempotent() {
        let (mut manager, npu, sample_id, class_id) = eligibility_fixture(true, 4);
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (4, 4)
        );
        manager.apply_loaded_classifier_assemblies();
        // Default circuit: answer delay 3, so eligibility 5, in the rule and on the NPU.
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (5, 5)
        );
        let rules_after_first = manager.get_mapping_rules(&sample_id, &class_id);
        manager.apply_loaded_classifier_assemblies();
        assert_eq!(
            manager.get_mapping_rules(&sample_id, &class_id),
            rules_after_first
        );
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (5, 5)
        );
    }

    #[test]
    fn class_input_mapping_delay_edit_resyncs_answer_delay_and_eligibility() {
        use feagi_structures::genomic::classifiers::{
            classifier_answer_delay_bursts, classifier_reward_eligibility_bursts,
            ClassifierClassBinding,
        };
        let (mut manager, npu, sample_id, class_id) = eligibility_fixture(true, 4);
        let input = eligibility_test_memory_area(b"melgin01", "input");
        let other = eligibility_test_memory_area(b"melgoth1", "other");
        let output = eligibility_test_memory_area(b"melgout1", "output");
        let (input_id, other_id, output_id) =
            (input.cortical_id, other.cortical_id, output.cortical_id);
        manager.add_cortical_area(input).unwrap();
        manager.add_cortical_area(other).unwrap();
        manager.add_cortical_area(output).unwrap();
        let mut classifier = manager.get_classifier("clf-elig").unwrap().clone();
        classifier.class_bindings = vec![ClassifierClassBinding {
            class_area_id: input_id.as_base_64(),
            class_output_area_id: output_id.as_base_64(),
        }];
        classifier.error_area_id = other_id.as_base_64();
        manager.replace_classifiers(HashMap::from([("clf-elig".to_string(), classifier)]));
        let set_delay = |manager: &mut ConnectomeManager, delay: u64| {
            manager
                .update_cortical_mapping(
                    &input_id,
                    &class_id,
                    vec![serde_json::json!({
                        "morphology_id": "episodic_memory",
                        "synaptic_delay_bursts": delay
                    })],
                )
                .unwrap();
        };
        let delays = |npu: &std::sync::Arc<
            feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>,
        >| npu.lock().unwrap().classifier_error_watch_answer_delays();

        set_delay(&mut manager, 1);
        let (answer_1, elig_1) = (
            classifier_answer_delay_bursts(1),
            classifier_reward_eligibility_bursts(classifier_answer_delay_bursts(1)),
        );
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (u64::from(elig_1), elig_1)
        );
        assert_eq!(delays(&npu), vec![answer_1]);

        set_delay(&mut manager, 2);
        let (answer_2, elig_2) = (
            classifier_answer_delay_bursts(2),
            classifier_reward_eligibility_bursts(classifier_answer_delay_bursts(2)),
        );
        assert_ne!(answer_1, answer_2);
        assert_eq!(delays(&npu), vec![answer_2]);
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (u64::from(elig_2), elig_2)
        );

        // An unrelated mapping edit changes nothing, even with a stale stored eligibility.
        manager
            .update_cortical_mapping(
                &other_id,
                &class_id,
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "synaptic_delay_bursts": 9
                })],
            )
            .unwrap();
        assert_eq!(delays(&npu), vec![answer_2]);
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (u64::from(elig_2), elig_2)
        );
    }

    #[test]
    fn classifier_reward_eligibility_left_alone_without_reward_training() {
        let (mut manager, npu, sample_id, class_id) = eligibility_fixture(false, 4);
        manager.apply_loaded_classifier_assemblies();
        assert_eq!(
            stored_and_npu_eligibility(&manager, &npu, &sample_id, &class_id),
            (4, 4)
        );
    }

    #[test]
    fn deleting_referenced_input_clears_classifier_slot() {
        let mut manager = ConnectomeManager::new_for_testing();
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-1".to_string(),
            name: "demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: vec!["csamp1".to_string()],
            class_bindings: Vec::new(),
            sample_memory_id: "mkmem1".to_string(),
            error_area_id: "cerr0001".to_string(),
            class_memory_id: "mcmem1".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });
        assert_eq!(manager.clear_classifier_inputs_for_area("csamp1"), 1);
        let classifier = manager.get_classifier("clf-1").unwrap();
        assert!(classifier.sample_area_ids.is_empty());
        assert!(classifier.class_bindings.is_empty());
        assert!(manager.classifiers_owning_area("cfield").is_empty());
        assert_eq!(manager.classifiers_owning_area("mkmem1").len(), 1);
        let hash_after_clear = manager.compute_classifiers_hash();
        manager.remove_classifier("clf-1");
        let hash_after_remove = manager.compute_classifiers_hash();
        assert_ne!(
            hash_after_remove, hash_after_clear,
            "removing a classifier must change classifiers_hash"
        );
    }

    #[test]
    fn generated_memory_twin_edge_ignores_region_io_designation() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10)
            .expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);
        let root_id = RegionID::new();
        let r1_id = RegionID::new();
        let r2_id = RegionID::new();
        let root_key = root_id.to_string();
        let r1_key = r1_id.to_string();
        let r2_key = r2_id.to_string();
        for (id, name, parent) in [
            (root_id, "Root", None),
            (r1_id, "R1", Some(root_key.clone())),
            (r2_id, "R2", Some(root_key.clone())),
        ] {
            manager
                .add_brain_region(
                    BrainRegion::new(id, name.to_string(), RegionType::Undefined).unwrap(),
                    parent,
                )
                .unwrap();
        }

        let upstream_id = CorticalID::try_from_bytes(b"cupstrm1").unwrap();
        let other_id = CorticalID::try_from_bytes(b"cother01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mtwinio1").unwrap();
        for (idx, (id, name)) in [(upstream_id, "upstream"), (other_id, "other")]
            .into_iter()
            .enumerate()
        {
            let area = CorticalArea::new(
                id,
                idx as u32,
                name.to_string(),
                CorticalAreaDimensions::new(2, 2, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            manager.add_cortical_area(area).unwrap();
        }
        let mut mem = CorticalArea::new(
            mem_id,
            2,
            "mem".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        manager.add_cortical_area(mem).unwrap();

        // R1 holds the memory area (designated input); R2 holds the upstream and another area.
        manager
            .brain_regions
            .get_region_mut(&r1_key)
            .expect("region")
            .add_area(mem_id);
        manager
            .brain_regions
            .get_region_mut(&r2_key)
            .expect("region")
            .add_area(upstream_id);
        manager
            .brain_regions
            .get_region_mut(&r2_key)
            .expect("region")
            .add_area(other_id);
        manager
            .brain_regions
            .get_region_mut(&r1_key)
            .expect("R1")
            .properties
            .insert(
                "designated_inputs".to_string(),
                serde_json::json!([mem_id.as_base_64()]),
            );

        manager
            .brain_regions
            .get_region_mut(&r2_key)
            .expect("R2")
            .properties
            .insert(
                "designated_outputs".to_string(),
                serde_json::json!([upstream_id.as_base_64()]),
            );

        // (a) upstream -> memory episodic mapping creates the memory -> twin episodic edge.
        manager
            .update_cortical_mapping(
                &upstream_id,
                &mem_id,
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&upstream_id, &mem_id)
            .unwrap();
        let memory_area = manager.get_cortical_area(&mem_id).unwrap();
        let twin_key = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&upstream_id.as_base_64()))
            .and_then(|v| v.as_str())
            .expect("twin entry for upstream")
            .to_string();
        let twin_rules = memory_area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .and_then(|map| map.get(&twin_key))
            .and_then(|v| v.as_array())
            .expect("memory -> twin mapping");
        assert!(twin_rules.iter().any(|rule| {
            rule.get("morphology_id").and_then(|v| v.as_str()) == Some("episodic_memory")
        }));

        // (b) rebuilding the generated twin mappings must not trip region IO designation.
        manager
            .rebuild_memory_twin_mappings()
            .expect("twin rebuild must ignore region IO designation");

        // (c) a user-authored edge out of the designated input is still rejected.
        let err = manager
            .update_cortical_mapping(
                &mem_id,
                &other_id,
                vec![serde_json::json!({
                    "morphology_id": "associative_memory",
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .unwrap_err();
        assert!(
            matches!(err, BduError::RegionIoPolicyViolation(_)),
            "expected RegionIoPolicyViolation, got {err:?}"
        );
    }

    #[test]
    fn regenerate_mapping_returns_error_when_memory_twin_cannot_be_created() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };
        use std::sync::Arc;

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10)
            .expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        // A non-root region exists, but both areas are only in root, so no twin region is available.
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let root_key = root_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(child_id, "Child".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let upstream_id = CorticalID::try_from_bytes(b"cupstrm2").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mtwinerr").unwrap();
        let upstream = CorticalArea::new(
            upstream_id,
            0,
            "upstream".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        let mut mem = CorticalArea::new(
            mem_id,
            1,
            "mem".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem.properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem.properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        manager.add_cortical_area(upstream).unwrap();
        manager.add_cortical_area(mem).unwrap();
        for id in [upstream_id, mem_id] {
            manager
                .brain_regions
                .get_region_mut(&root_key)
                .expect("root")
                .add_area(id);
        }

        manager
            .update_cortical_mapping(
                &upstream_id,
                &mem_id,
                vec![serde_json::json!({
                    "morphology_id": "episodic_memory",
                    "morphology_scalar": 1,
                    "postSynapticCurrent_multiplier": 1.0,
                })],
            )
            .unwrap();
        let err = manager
            .regenerate_synapses_for_mapping(&upstream_id, &mem_id)
            .expect_err("twin creation failure must surface from regeneration");
        assert!(
            err.to_string().contains("twin"),
            "error should name the twin failure, got {err}"
        );
    }

    #[test]
    fn stale_designated_input_is_dropped_from_region_io() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(child_id, "Child".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let member_id = CorticalID::try_from_bytes(b"cmember1").unwrap();
        let stale_id = CorticalID::try_from_bytes(b"cstale01").unwrap();
        let mut member = CorticalArea::new(
            member_id,
            0,
            "member".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        member.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(child_key.clone()),
        );
        manager.add_cortical_area(member).unwrap();

        {
            let child = manager
                .brain_regions
                .get_region_mut(&child_key)
                .expect("child region");
            child.properties.insert(
                "designated_inputs".to_string(),
                serde_json::json!([member_id.as_base_64(), stale_id.as_base_64()]),
            );
        }

        let io = manager.recompute_brain_region_io_registry().unwrap();
        let child_inputs = &io.get(&child_key).expect("child region io").0;
        assert!(
            !child_inputs.contains(&stale_id.as_base_64())
                && !child_inputs.contains(&member_id.as_base_64()),
            "designated ids are not observed traffic; got {child_inputs:?}"
        );
        let stored = manager
            .brain_regions
            .get_region(&child_key)
            .expect("child region")
            .properties
            .get("designated_inputs")
            .and_then(|value| value.as_array())
            .expect("designated_inputs");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].as_str(), Some(member_id.as_base_64().as_str()));
    }

    #[test]
    fn classifier_assembly_mappings_do_not_become_region_io() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let other_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        let other_key = other_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(child_id, "Child".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(other_id, "Other".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let field_id = CorticalID::try_from_bytes(b"cfield01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mclfmem1").unwrap();
        let regular_field_id = CorticalID::try_from_bytes(b"cregfld1").unwrap();
        let regular_mem_id = CorticalID::try_from_bytes(b"mregmem1").unwrap();

        let mut field = CorticalArea::new(
            field_id,
            0,
            "field".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        field.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(child_key.clone()),
        );
        field.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{ "morphology_id": "episodic_memory" }]
            }),
        );

        let mut classifier_mem = CorticalArea::new(
            mem_id,
            0,
            "clf_kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (10, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        classifier_mem.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(other_key.clone()),
        );
        classifier_mem
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        classifier_mem.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("kernel_memory"),
        );

        let mut regular_field = CorticalArea::new(
            regular_field_id,
            0,
            "regular_field".to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (20, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        regular_field.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(child_key.clone()),
        );
        regular_field.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                regular_mem_id.as_base_64(): [{ "morphology_id": "episodic_memory" }]
            }),
        );

        let mut regular_mem = CorticalArea::new(
            regular_mem_id,
            0,
            "regular_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (30, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        regular_mem.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(other_key.clone()),
        );

        manager.add_cortical_area(field).unwrap();
        manager.add_cortical_area(classifier_mem).unwrap();
        manager.add_cortical_area(regular_field).unwrap();
        manager.add_cortical_area(regular_mem).unwrap();

        let io = manager.recompute_brain_region_io_registry().unwrap();
        let child_outputs = &io.get(&child_key).expect("child region io").1;
        assert!(
            !child_outputs.contains(&field_id.as_base_64()),
            "classifier input must stay inside the circuit; got outputs {child_outputs:?}"
        );
        assert!(
            child_outputs.contains(&regular_field_id.as_base_64()),
            "non-classifier cross-region mappings must still become region outputs; got {child_outputs:?}"
        );
    }

    #[test]
    fn classifier_scan_twin_mapping_becomes_region_io() {
        use feagi_structures::genomic::brain_regions::{RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let root_id = RegionID::new();
        let child_id = RegionID::new();
        let other_id = RegionID::new();
        let root_key = root_id.to_string();
        let child_key = child_id.to_string();
        let other_key = other_id.to_string();
        manager
            .add_brain_region(
                BrainRegion::new(root_id, "Root".to_string(), RegionType::Undefined).unwrap(),
                None,
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(child_id, "Child".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();
        manager
            .add_brain_region(
                BrainRegion::new(other_id, "Other".to_string(), RegionType::Undefined).unwrap(),
                Some(root_key.clone()),
            )
            .unwrap();

        let twin_id = CorticalID::try_from_bytes(b"ctwin001").unwrap();
        let dest_id = CorticalID::try_from_bytes(b"cdst0001").unwrap();

        let mut twin = CorticalArea::new(
            twin_id,
            0,
            "detection_twin".to_string(),
            CorticalAreaDimensions::new(3, 10, 10).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        twin.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(child_key.clone()),
        );
        twin.properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        twin.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("scan_twin"),
        );
        twin.properties
            .insert("scan_twin".to_string(), serde_json::json!(true));
        twin.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                dest_id.as_base_64(): [{ "morphology_id": "projector" }]
            }),
        );

        let mut dest = CorticalArea::new(
            dest_id,
            0,
            "downstream".to_string(),
            CorticalAreaDimensions::new(3, 10, 10).unwrap(),
            (20, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        dest.properties.insert(
            "parent_region_id".to_string(),
            serde_json::json!(other_key.clone()),
        );

        manager.add_cortical_area(twin).unwrap();
        manager.add_cortical_area(dest).unwrap();

        let io = manager.recompute_brain_region_io_registry().unwrap();
        let child_outputs = &io.get(&child_key).expect("child region io").1;
        let other_inputs = &io.get(&other_key).expect("destination region io").0;
        assert!(
            child_outputs.contains(&twin_id.as_base_64()),
            "a detection twin must leave its circuit like any other area; got outputs {child_outputs:?}"
        );
        assert!(
            other_inputs.contains(&dest_id.as_base_64()),
            "the area a detection twin maps into must become a region input; got inputs {other_inputs:?}"
        );
    }

    #[test]
    fn classifier_assembly_area_is_detected_from_role_or_flag() {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };

        let mut flagged = CorticalArea::new(
            CorticalID::try_from_bytes(b"mflagged").unwrap(),
            0,
            "flagged".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        flagged
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        assert!(ConnectomeManager::area_belongs_to_classifier_assembly(
            &flagged
        ));

        let mut role = CorticalArea::new(
            CorticalID::try_from_bytes(b"mrole001").unwrap(),
            0,
            "role".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        role.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("class_output"),
        );
        assert!(ConnectomeManager::area_belongs_to_classifier_assembly(
            &role
        ));

        let plain = CorticalArea::new(
            CorticalID::try_from_bytes(b"mplain01").unwrap(),
            0,
            "plain".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        assert!(!ConnectomeManager::area_belongs_to_classifier_assembly(
            &plain
        ));
    }

    #[test]
    fn rekey_memory_twin_source_retargets_classifier_stamp() {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let mut manager = ConnectomeManager::new_for_testing();
        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let stamp_id = CorticalID::try_from_bytes(b"cstamp01").unwrap();
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("kernel_memory"),
        );
        mem_area.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ "cfield01": stamp_id.as_base_64() }),
        );
        let mut stamp = CorticalArea::new(
            stamp_id,
            0,
            "stamp".to_string(),
            CorticalAreaDimensions::new(4, 4, 2).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        stamp.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("scan_twin"),
        );
        stamp
            .properties
            .insert("memory_twin_of".to_string(), serde_json::json!("cfield01"));
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(stamp).unwrap();
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-1".to_string(),
            name: "demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: Vec::new(),
            class_bindings: Vec::new(),
            sample_memory_id: mem_id.as_base_64(),
            error_area_id: "cerr0001".to_string(),
            class_memory_id: "mcmem001".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });

        manager
            .rekey_memory_twin_source(&mem_id.as_base_64(), "cfield01", "cfield02")
            .unwrap();

        let memory_area = manager.get_cortical_area(&mem_id).unwrap();
        let twins = memory_area
            .properties
            .get("memory_twin_areas")
            .and_then(|value| value.as_object())
            .expect("memory_twin_areas");
        assert_eq!(
            twins.get("cfield02").and_then(|value| value.as_str()),
            Some(stamp_id.as_base_64().as_str())
        );
        assert!(!twins.contains_key("cfield01"));
        let stamp = manager.get_cortical_area(&stamp_id).unwrap();
        assert_eq!(
            stamp
                .properties
                .get("memory_twin_of")
                .and_then(|value| value.as_str()),
            Some("cfield02")
        );
    }

    #[test]
    fn classifier_stamp_survives_field_mapping_delete() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::TracingMutex;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            IOCorticalAreaConfigurationFlag, MemoryCorticalType,
        };
        use std::sync::Arc;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();
        let npu = RustNPU::new(runtime, backend, 10_000, 10_000, 10).expect("Failed to create NPU");
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut manager = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        feagi_evolutionary::templates::add_core_morphologies(&mut manager.morphology_registry);

        let field_id = CorticalID::try_from_bytes(b"cfield01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let stamp_id = CorticalID::try_from_bytes(b"cstamp01").unwrap();
        let field_area = CorticalArea::new(
            field_id,
            0,
            "Field".to_string(),
            CorticalAreaDimensions::new(4, 3, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
        )
        .unwrap();
        let mut mem_area = CorticalArea::new(
            mem_id,
            0,
            "kernel_mem".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (10, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("kernel_memory"),
        );
        mem_area
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        mem_area.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({ field_id.as_base_64(): stamp_id.as_base_64() }),
        );
        let mut stamp = CorticalArea::new(
            stamp_id,
            0,
            "stamp".to_string(),
            CorticalAreaDimensions::new(4, 3, 2).unwrap(),
            (20, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        stamp.properties.insert(
            "classifier_role".to_string(),
            serde_json::json!("scan_twin"),
        );
        stamp
            .properties
            .insert("classifier_assembly".to_string(), serde_json::json!(true));
        stamp.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(field_id.as_base_64()),
        );
        manager.add_cortical_area(field_area).unwrap();
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(stamp).unwrap();
        manager.upsert_classifier(feagi_structures::genomic::classifiers::Classifier {
            classifier_id: "clf-1".to_string(),
            name: "demo".to_string(),
            parent_region_id: "root".to_string(),
            coordinates_3d: [0, 0, 0],
            sample_area_ids: vec![field_id.as_base_64()],
            class_bindings: Vec::new(),
            sample_memory_id: mem_id.as_base_64(),
            error_area_id: "cerr0001".to_string(),
            class_memory_id: "mcmem001".to_string(),
            reward_training: false,
            answer_feedback_area_id: None,
            correct_area_id: String::new(),
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        });

        let mapping_data = vec![serde_json::json!({
            "morphology_id": "episodic_scan",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": 1,
        })];
        manager
            .update_cortical_mapping(&field_id, &mem_id, mapping_data)
            .unwrap();
        manager
            .update_cortical_mapping(&field_id, &mem_id, Vec::new())
            .unwrap();

        assert!(
            manager.get_cortical_area(&stamp_id).is_some(),
            "classifier stamp must survive field mapping delete"
        );
        assert_eq!(
            manager.get_classifier("clf-1").unwrap().sample_area_ids,
            vec![field_id.as_base_64()],
            "a mapping delete on the connectome does not clear a recorded sample input"
        );
    }

    /// Scan injection targets only twins listed in kernel memory's
    /// `memory_twin_areas`. An empty map is the live "twin never fires" case.
    #[cfg(feature = "plasticity")]
    #[test]
    fn classifier_scan_config_targets_each_field_twin() {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let kernel_id = CorticalID::try_from_bytes(b"ckern001").unwrap();
        let class_id = CorticalID::try_from_bytes(b"cclass01").unwrap();
        let field_a = CorticalID::try_from_bytes(b"cfield01").unwrap();
        let field_b = CorticalID::try_from_bytes(b"cfield02").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let class_mem_id = CorticalID::try_from_bytes(b"mcmem001").unwrap();
        let twin_a = CorticalID::try_from_bytes(b"ctwin001").unwrap();
        let twin_b = CorticalID::try_from_bytes(b"ctwin002").unwrap();

        let custom = |id: CorticalID, name: &str, dims: (u32, u32, u32)| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(dims.0, dims.1, dims.2).unwrap(),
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

        let mut manager = ConnectomeManager::new_for_testing();
        let kernel = custom(kernel_id, "kernel", (2, 2, 1));
        let class_area = custom(class_id, "class", (1, 1, 10));
        let mut field_a_area = custom(field_a, "field_a", (4, 3, 1));
        let mut field_b_area = custom(field_b, "field_b", (2, 2, 1));
        field_a_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{ "morphology_id": "episodic_scan" }]
            }),
        );
        field_b_area.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{ "morphology_id": "episodic_scan" }]
            }),
        );
        let mut kernel_mem = memory(mem_id, "kernel_mem");
        kernel_mem.properties.insert(
            "classifier_kernel_area_id".to_string(),
            serde_json::json!(kernel_id.as_base_64()),
        );
        kernel_mem.properties.insert(
            "classifier_class_area_id".to_string(),
            serde_json::json!(class_id.as_base_64()),
        );
        kernel_mem.properties.insert(
            "classifier_class_memory_id".to_string(),
            serde_json::json!(class_mem_id.as_base_64()),
        );
        kernel_mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                class_mem_id.as_base_64(): [{ "morphology_id": "associative_memory" }]
            }),
        );
        kernel_mem.properties.insert(
            "memory_twin_areas".to_string(),
            serde_json::json!({
                field_a.as_base_64(): twin_a.as_base_64(),
                field_b.as_base_64(): twin_b.as_base_64(),
            }),
        );
        let class_mem = memory(class_mem_id, "class_mem");
        let twin_a_area = custom(twin_a, "twin_a", (4, 3, 10));
        let twin_b_area = custom(twin_b, "twin_b", (2, 2, 10));

        manager.add_cortical_area(kernel).unwrap();
        manager.add_cortical_area(class_area).unwrap();
        manager.add_cortical_area(field_a_area).unwrap();
        manager.add_cortical_area(field_b_area).unwrap();
        manager.add_cortical_area(kernel_mem).unwrap();
        manager.add_cortical_area(class_mem).unwrap();
        manager.add_cortical_area(twin_a_area).unwrap();
        manager.add_cortical_area(twin_b_area).unwrap();

        assert!(
            manager.build_memory_scan_config(&mem_id).is_none(),
            "classifier assemblies no longer configure episodic scan"
        );
    }

    /// Saving a genome keeps the classifier record, not the scan properties on
    /// kernel memory. Loading must put those properties back or the twin stays dark.
    #[cfg(feature = "plasticity")]
    #[test]
    fn classifier_genome_round_trip_restores_scan_target() {
        use feagi_evolutionary::{
            convert_hierarchical_to_flat, load_genome_from_json, GenomeMetadata, GenomeSignatures,
            GenomeStats, PhysiologyConfig, RuntimeGenome,
        };
        use feagi_structures::genomic::classifiers::Classifier;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let kernel_id = CorticalID::try_from_bytes(b"ckern001").unwrap();
        let class_id = CorticalID::try_from_bytes(b"cclass01").unwrap();
        let field_id = CorticalID::try_from_bytes(b"cfield01").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mkmem001").unwrap();
        let class_mem_id = CorticalID::try_from_bytes(b"mcmem001").unwrap();
        let twin_id = CorticalID::try_from_bytes(b"ctwin001").unwrap();

        let custom = |id: CorticalID, name: &str, dims: (u32, u32, u32)| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(dims.0, dims.1, dims.2).unwrap(),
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

        let mut kernel = custom(kernel_id, "kernel", (2, 2, 1));
        kernel.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_memory",
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false
                }]
            }),
        );
        let class_area = custom(class_id, "class", (1, 1, 4));
        let mut field = custom(field_id, "field", (3, 2, 1));
        field
            .properties
            .insert("burst_engine_active".to_string(), serde_json::json!(true));
        field.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_scan",
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false
                }]
            }),
        );
        let mut kernel_mem = memory(mem_id, "kernel_mem");
        kernel_mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                class_mem_id.as_base_64(): [{
                    "morphology_id": "associative_memory",
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false
                }]
            }),
        );
        let class_mem = memory(class_mem_id, "class_mem");
        let mut twin = custom(twin_id, "twin", (3, 2, 4));
        twin.properties
            .insert("burst_engine_active".to_string(), serde_json::json!(true));
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(field_id.as_base_64()),
        );

        let mut genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "clf-round-trip".to_string(),
                genome_title: "clf".to_string(),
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
        for area in [kernel, class_area, field, kernel_mem, class_mem, twin] {
            genome.cortical_areas.insert(area.cortical_id, area);
        }
        genome.classifiers.insert(
            "clf-1".to_string(),
            Classifier {
                classifier_id: "clf-1".to_string(),
                name: "asdf".to_string(),
                parent_region_id: "root".to_string(),
                coordinates_3d: [0, 0, 0],
                sample_area_ids: Vec::new(),
                class_bindings: Vec::new(),
                sample_memory_id: mem_id.as_base_64(),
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
            },
        );

        let flat = convert_hierarchical_to_flat(&genome).unwrap();
        let loaded = load_genome_from_json(&flat.to_string()).unwrap();
        let loaded_classifier = loaded.classifiers.get("clf-1").unwrap();
        assert_eq!(loaded_classifier.sample_memory_id, mem_id.as_base_64());
        assert_eq!(loaded_classifier.class_memory_id, class_mem_id.as_base_64());
        assert_eq!(loaded_classifier.error_area_id, "cerr0001");
        assert_eq!(
            loaded
                .cortical_areas
                .get(&twin_id)
                .unwrap()
                .properties
                .get("burst_engine_active")
                .and_then(|value| value.as_bool()),
            Some(true),
            "twin burst must survive save and load"
        );
        assert!(
            !loaded.cortical_areas[&mem_id]
                .properties
                .contains_key("classifier_kernel_area_id"),
            "the blueprint does not store classifier area ids; load must restore them"
        );

        let mut manager = ConnectomeManager::new_for_testing();
        for area in loaded.cortical_areas.values() {
            manager.add_cortical_area(area.clone()).unwrap();
        }
        manager.replace_classifiers(loaded.classifiers);
        manager.apply_loaded_classifier_assemblies();

        let kernel_mem = manager.get_cortical_area(&mem_id).unwrap();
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
                .map(|map| map.len()),
            Some(0)
        );
        assert_eq!(
            kernel_mem
                .properties
                .get("burst_engine_active")
                .and_then(|value| value.as_bool()),
            Some(true)
        );
        let twin_area = manager.get_cortical_area(&twin_id).unwrap();
        assert_eq!(
            twin_area
                .properties
                .get("memory_twin_of")
                .and_then(|value| value.as_str()),
            Some(field_id.as_base_64().as_str())
        );

        assert!(
            manager.mapping_from_src_to_dst_has_associative(&mem_id, &class_mem_id),
            "kernel memory to class memory associative mapping must survive save and load, got {:?}",
            manager
                .get_cortical_area(&mem_id)
                .unwrap()
                .properties
                .get("cortical_mapping_dst")
        );
        assert!(
            !manager
                .get_episodic_scan_upstream_cortical_areas(&mem_id)
                .is_empty(),
            "field episodic_scan must survive save and load, got {:?}",
            manager
                .get_cortical_area(&field_id)
                .unwrap()
                .properties
                .get("cortical_mapping_dst")
        );
        assert!(manager.build_memory_scan_config(&mem_id).is_none());
    }

    /// Scanner mode persists the mask and kernel size in the genome. Load writes
    /// them back onto kernel memory so scan uses that size and the mask depth.
    #[cfg(feature = "plasticity")]
    #[test]
    fn scanner_genome_round_trip_restores_mask_kernel_and_scan() {
        use feagi_evolutionary::{
            convert_hierarchical_to_flat, load_genome_from_json, GenomeMetadata, GenomeSignatures,
            GenomeStats, PhysiologyConfig, RuntimeGenome,
        };
        use feagi_structures::genomic::classifiers::Classifier;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
            MemoryCorticalType,
        };

        let field_id = CorticalID::try_from_bytes(b"cfieldsc").unwrap();
        let mask_id = CorticalID::try_from_bytes(b"cmaskscn").unwrap();
        let mem_id = CorticalID::try_from_bytes(b"mkmemscn").unwrap();
        let class_mem_id = CorticalID::try_from_bytes(b"mcmemscn").unwrap();
        let twin_id = CorticalID::try_from_bytes(b"ctwinscn").unwrap();

        let custom = |id: CorticalID, name: &str, dims: (u32, u32, u32)| {
            CorticalArea::new(
                id,
                0,
                name.to_string(),
                CorticalAreaDimensions::new(dims.0, dims.1, dims.2).unwrap(),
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

        let mut field = custom(field_id, "field", (4, 3, 3));
        field.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                mem_id.as_base_64(): [{
                    "morphology_id": "episodic_scan",
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false
                }]
            }),
        );
        let mask = custom(mask_id, "mask", (4, 3, 1));
        let mut kernel_mem = memory(mem_id, "kernel_mem");
        kernel_mem.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({
                class_mem_id.as_base_64(): [{
                    "morphology_id": "associative_memory",
                    "postSynapticCurrent_multiplier": 1.0,
                    "plasticity_flag": false
                }]
            }),
        );
        let class_mem = memory(class_mem_id, "class_mem");
        let mut twin = custom(twin_id, "twin", (4, 3, 1));
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(field_id.as_base_64()),
        );

        let mut genome = RuntimeGenome {
            metadata: GenomeMetadata {
                genome_id: "clf-scanner".to_string(),
                genome_title: "clf".to_string(),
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
        for area in [field, mask, kernel_mem, class_mem, twin] {
            genome.cortical_areas.insert(area.cortical_id, area);
        }
        genome.classifiers.insert(
            "clf-scan".to_string(),
            Classifier {
                classifier_id: "clf-scan".to_string(),
                name: "scanner".to_string(),
                parent_region_id: "root".to_string(),
                coordinates_3d: [1, 2, 3],
                sample_area_ids: Vec::new(),
                class_bindings: Vec::new(),
                sample_memory_id: mem_id.as_base_64(),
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
            },
        );

        let flat = convert_hierarchical_to_flat(&genome).unwrap();
        assert!(flat["classifiers"]["clf-scan"]
            .get("training_mode")
            .is_none());
        assert_eq!(
            flat["classifiers"]["clf-scan"]["sample_memory_id"],
            serde_json::json!(mem_id.as_base_64())
        );
        let loaded = load_genome_from_json(&flat.to_string()).unwrap();
        let loaded_classifier = loaded.classifiers.get("clf-scan").unwrap();
        assert_eq!(loaded_classifier.sample_memory_id, mem_id.as_base_64());
        assert_eq!(loaded_classifier.error_area_id, "cerr0001");

        let mut manager = ConnectomeManager::new_for_testing();
        for area in loaded.cortical_areas.values() {
            manager.add_cortical_area(area.clone()).unwrap();
        }
        manager.replace_classifiers(loaded.classifiers);
        manager.apply_loaded_classifier_assemblies();

        let kernel_mem = manager.get_cortical_area(&mem_id).unwrap();
        assert_eq!(
            kernel_mem
                .properties
                .get("classifier_role")
                .and_then(|value| value.as_str()),
            Some("sample_memory")
        );
        assert!(manager.build_memory_scan_config(&mem_id).is_none());
    }

    fn classifier_reward_test_npu(
    ) -> Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>> {
        use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
        use feagi_structures::genomic::ModulatorKind;
        let npu = Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::new_f32(
                feagi_npu_runtime::StdRuntime::new(),
                feagi_npu_burst_engine::backend::CPUBackend::new(),
                16,
                16,
                8,
            )
            .unwrap(),
            "classifier-reward-test-npu",
        ));
        let binding = |id: &str, kind: ModulatorKind, idx: u32| ModulatorBinding {
            instance_id: id.to_string(),
            kind,
            magnitude_percent: 100.0,
            graded: false,
            full_scale_potential: 1.0,
            driver_cortical_idx: idx,

            recency_window_bursts: None,
        };
        npu.lock().unwrap().set_modulator_bindings(vec![
            binding("pleasure", ModulatorKind::Reward, 20),
            binding("pain", ModulatorKind::Reward, 21),
            binding("eta", ModulatorKind::LearningRate, 22),
        ]);
        npu
    }

    fn register_classifier_reward_rule(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        modulators: serde_json::Value,
    ) -> BduResult<()> {
        let src = CorticalID::try_from_bytes(b"mcsrc001").unwrap();
        let dst = CorticalID::try_from_bytes(b"mcdst001").unwrap();
        // Rule shape produced by feagi-api `classifier_reward_mapping_rule`: standard R-STDP
        // over the reward sources in `modulators`.
        let rule = serde_json::json!({
            "morphology_id": "associative_memory",
            "plasticity_flag": true,
            "plasticity_mode": "rstdp",
            "modulators": modulators,
            "eligibility_decay_bursts": 4,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 4
        });
        ConnectomeManager::register_stdp_mapping_for_rule(
            npu,
            &src,
            &dst,
            1,
            2,
            rule.as_object().unwrap(),
            false,
            1.0,
            feagi_npu_neural::SynapseType::Excitatory,
            1,
        )
    }

    #[test]
    fn classifier_reward_rule_registers_as_standard_rstdp() {
        let npu = classifier_reward_test_npu();
        let result = register_classifier_reward_rule(&npu, serde_json::json!(["pleasure", "pain"]));
        assert!(result.is_ok(), "reward mapping rejected: {:?}", result);
    }

    #[test]
    fn classifier_reward_rule_without_sources_registers() {
        let npu = classifier_reward_test_npu();
        let result = register_classifier_reward_rule(&npu, serde_json::json!([]));
        assert!(
            result.is_ok(),
            "empty reward sources rejected: {:?}",
            result
        );
    }

    fn stdp_rule(weight: f64) -> serde_json::Value {
        serde_json::json!({
            "morphology_id": "projector",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": weight,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 1,
        })
    }

    /// Deleting a plastic mapping between two dense areas must drop its synapses, and
    /// recreating the mapping must start from the rule's initial weight, not the learned one.
    #[test]
    fn test_delete_then_recreate_dense_plastic_mapping_resets_weights() {
        use feagi_npu_neural::types::{NeuronId, SynapticWeight};
        let (mut manager, dyn_npu) = manager_with_npu();
        let src = custom_area_1x1x1(b"cwrsrc01", "src");
        let dst = custom_area_1x1x1(b"cwrdst01", "dst");
        let (src_id, dst_id) = (src.cortical_id, dst.cortical_id);
        manager.add_cortical_area(src).unwrap();
        manager.add_cortical_area(dst).unwrap();
        let s0 = manager
            .add_neuron(&src_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();
        let t0 = manager
            .add_neuron(&dst_id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
            .unwrap();

        manager
            .update_cortical_mapping(&src_id, &dst_id, vec![stdp_rule(2.0)])
            .unwrap();
        let created = manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();
        assert_eq!(created, 1);
        {
            let mut npu = dyn_npu.lock().unwrap();
            assert!(npu.update_synapse_weight(
                NeuronId(s0 as u32),
                NeuronId(t0 as u32),
                SynapticWeight(9.0)
            ));
            assert_eq!(npu.get_outgoing_synapses(s0 as u32)[0].1, 9.0);
        }

        manager
            .update_cortical_mapping(&src_id, &dst_id, Vec::new())
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();
        {
            let npu = dyn_npu.lock().unwrap();
            assert!(npu.get_outgoing_synapses(s0 as u32).is_empty());
            assert_eq!(npu.get_synapse_count(), 0);
        }

        manager
            .update_cortical_mapping(&src_id, &dst_id, vec![stdp_rule(2.0)])
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src_id, &dst_id)
            .unwrap();
        let npu = dyn_npu.lock().unwrap();
        let out = npu.get_outgoing_synapses(s0 as u32);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].1, 2.0,
            "recreated synapse must carry the rule weight"
        );
    }

    /// A synapse learned from a dynamic memory neuron (id outside dense neuron storage)
    /// must be pruned when its mapping is deleted. Before the fix the prune only looked at
    /// dense neurons, so the learned synapse and its weight survived delete + recreate.
    #[test]
    fn test_delete_associative_mapping_prunes_memory_neuron_synapses() {
        use feagi_npu_burst_engine::fire_structures::FIRE_KIND_EPISODIC_MEMORY;
        use feagi_npu_neural::types::NeuronId;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CorticalID, MemoryCorticalType,
        };
        const MEMORY_NEURON_ID_START: u32 = 50_000_000;

        let (mut manager, dyn_npu) = manager_with_npu();
        let mem_id = CorticalID::try_from_bytes(b"mmemdel1").unwrap();
        let mut mem_area = crate::models::cortical_area::CorticalArea::new(
            mem_id,
            0,
            "Memory".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Memory(MemoryCorticalType::Memory),
        )
        .unwrap();
        mem_area
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        mem_area
            .properties
            .insert("temporal_depth".to_string(), serde_json::json!(1));
        let dst = custom_area_1x1x1(b"cmemdel1", "Drive");
        let dst_id = dst.cortical_id;
        manager.add_cortical_area(mem_area).unwrap();
        manager.add_cortical_area(dst).unwrap();
        let d0 = manager
            .add_neuron(
                &dst_id,
                0,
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
        let rule = serde_json::json!({
            "morphology_id": "associative_memory",
            "morphology_scalar": [1, 1, 1],
            "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": true,
            "plasticity_constant": 1,
            "ltp_multiplier": 1,
            "ltd_multiplier": 1,
            "plasticity_window": 1,
        });
        manager
            .update_cortical_mapping(&mem_id, &dst_id, vec![rule.clone()])
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&mem_id, &dst_id)
            .unwrap();
        let mem_idx = manager.get_cortical_idx(&mem_id).unwrap();

        let mem_neuron = MEMORY_NEURON_ID_START + 1;
        {
            let mut npu = dyn_npu.lock().unwrap();
            npu.register_dynamic_neuron_mapping(mem_neuron, mem_id);
            for _ in 0..3 {
                npu.inject_memory_neuron_to_fcl_with_kind(
                    mem_neuron,
                    mem_idx,
                    2.0,
                    FIRE_KIND_EPISODIC_MEMORY,
                );
                npu.inject_sensory_with_potentials(&[(NeuronId(d0 as u32), 128.0)]);
                npu.process_burst().unwrap();
            }
            assert_eq!(npu.get_outgoing_synapses(mem_neuron).len(), 1);
            // The weight reset must also cover the learned memory-neuron synapse.
            let dst_idx = manager.get_cortical_idx(&dst_id).unwrap();
            assert_eq!(npu.reset_mapping_synapse_weights(mem_idx, dst_idx, 0.5), 1);
            assert_eq!(npu.get_outgoing_synapses(mem_neuron)[0].1, 0.5);
        }

        manager
            .update_cortical_mapping(&mem_id, &dst_id, Vec::new())
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&mem_id, &dst_id)
            .unwrap();
        let npu = dyn_npu.lock().unwrap();
        assert!(
            npu.get_outgoing_synapses(mem_neuron).is_empty(),
            "learned memory -> destination synapse must not survive mapping deletion"
        );
        assert_eq!(npu.get_synapse_count(), 0);
    }

    #[test]
    fn plastic_rule_options_are_validated_before_a_mapping_is_stored() {
        let check = |rule: serde_json::Value| {
            ConnectomeManager::validate_plastic_rule_options(
                rule.as_object().unwrap(),
                "src",
                "dst",
            )
        };
        assert!(check(
            serde_json::json!({"plasticity_mode": "rstdp", "eligibility_decay_bursts": 20})
        )
        .is_ok());
        assert!(check(
            serde_json::json!({"plasticity_mode": "stdp", "max_weight": 5.0, "plasticity_eta": 0.5})
        )
        .is_ok());
        assert!(check(serde_json::json!({})).is_ok(), "absent mode is stdp");
        let eligibility =
            check(serde_json::json!({"plasticity_mode": "stdp", "eligibility_decay_bursts": 5}));
        assert!(eligibility
            .unwrap_err()
            .contains("only valid when plasticity_mode='rstdp'"));
        assert!(check(serde_json::json!({"eligibility_decay_bursts": 5})).is_err());
        assert!(check(serde_json::json!({"plasticity_mode": "wat"})).is_err());
        assert!(check(serde_json::json!({"max_weight": -1.0})).is_err());
        assert!(check(serde_json::json!({"plasticity_eta": 0.0})).is_err());
        assert!(check(serde_json::json!({"plasticity_mode": "off", "max_weight": 2.0})).is_err());
        assert!(
            check(serde_json::json!({"plasticity_mode": "off", "plasticity_eta": 2.0})).is_err()
        );
    }

    #[test]
    fn one_sided_firing_rule_option_defaults_validates_and_is_plasticity_only() {
        use feagi_npu_burst_engine::npu::OneSidedFiring;
        let parse = |rule: serde_json::Value| {
            ConnectomeManager::parse_one_sided_firing(rule.as_object().unwrap(), "src", "dst")
        };
        // Missing (or null) field resolves to the default; known values parse.
        assert_eq!(parse(serde_json::json!({})), Ok(OneSidedFiring::Decrement));
        assert_eq!(
            parse(serde_json::json!({"one_sided_firing": null})),
            Ok(OneSidedFiring::Decrement)
        );
        assert_eq!(
            parse(serde_json::json!({"one_sided_firing": "decrement"})),
            Ok(OneSidedFiring::Decrement)
        );
        assert_eq!(
            parse(serde_json::json!({"one_sided_firing": "ignore"})),
            Ok(OneSidedFiring::Ignore)
        );
        // Unknown values and wrong types are refused with a message naming the mapping.
        let unknown = parse(serde_json::json!({"one_sided_firing": "increment"})).unwrap_err();
        assert!(unknown.contains("Unknown one_sided_firing 'increment'"));
        assert!(unknown.contains("src -> dst"));
        assert!(parse(serde_json::json!({"one_sided_firing": 1})).is_err());
        // The same check guards a mapping update before anything is stored.
        let validate = |rule: serde_json::Value| {
            ConnectomeManager::validate_plastic_rule_options(
                rule.as_object().unwrap(),
                "src",
                "dst",
            )
        };
        assert!(validate(serde_json::json!({"one_sided_firing": "ignore"})).is_ok());
        assert!(validate(serde_json::json!({"one_sided_firing": "bogus"})).is_err());
        // Changing only this option re-registers plasticity in place (no synapse rebuild) and
        // the value survives a JSON round trip of the stored rule.
        let rule = |value: &str| {
            serde_json::json!({
                "morphology_id": "projector", "plasticity_flag": true,
                "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1,
                "plasticity_window": 1, "one_sided_firing": value
            })
        };
        assert!(ConnectomeManager::mapping_rules_differ_only_in_plasticity(
            &[rule("decrement")],
            &[rule("ignore")]
        ));
        let round_trip: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&rule("ignore")).unwrap()).unwrap();
        assert_eq!(round_trip["one_sided_firing"], "ignore");
    }

    /// One mapping that cannot be applied (a rule naming a modulator the genome never defined)
    /// must not stop the source area's other mappings from getting their synapses.
    #[test]
    fn a_failing_mapping_does_not_take_the_sources_other_mappings_down() {
        let _state_guard = PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_npu_burst_engine::backend::CPUBackend;
        use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
        use feagi_npu_runtime::StdRuntime;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap();
        let dyn_npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "TestNPU"));
        let mut mgr = ConnectomeManager::new_for_testing_with_npu(dyn_npu);
        mgr.setup_core_morphologies_for_testing();
        let make = |mgr: &mut ConnectomeManager, bytes: &[u8; 8]| {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            mgr.add_cortical_area(
                CorticalArea::new(
                    id,
                    0,
                    "a".to_string(),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap(),
            )
            .unwrap();
            mgr.add_neuron(&id, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
                .unwrap();
            id
        };
        let src = make(&mut mgr, b"cfpsrc01");
        let mut dsts = [
            make(&mut mgr, b"cfpdst01"),
            make(&mut mgr, b"cfpdst02"),
            make(&mut mgr, b"cfpdst03"),
        ];
        // The dstmap is walked in key order; the middle destination is the bad one.
        dsts.sort_by_key(|id| id.as_base_64());
        let rule = |bad: bool| {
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
            if bad {
                let object = rule.as_object_mut().unwrap();
                object.insert("plasticity_flag".into(), serde_json::json!(true));
                object.insert("plasticity_mode".into(), serde_json::json!("rstdp"));
                object.insert("eligibility_decay_bursts".into(), serde_json::json!(20));
                object.insert("modulators".into(), serde_json::json!(["never_defined"]));
            }
            rule
        };
        let dstmap: serde_json::Map<String, serde_json::Value> = dsts
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_base_64(), serde_json::json!([rule(i == 1)])))
            .collect();
        mgr.get_cortical_area_mut(&src).unwrap().properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::Value::Object(dstmap),
        );

        let result = mgr.apply_cortical_mapping(&src);
        let error = result
            .expect_err("the bad mapping is still reported")
            .to_string();
        assert!(error.contains("1 of 3 mappings"), "{error}");
        assert!(error.contains("not synaptic instances"), "{error}");
        assert_eq!(
            mgr.count_mapping_synapses(&src, &dsts[0]),
            1,
            "before the bad one"
        );
        assert_eq!(mgr.count_mapping_synapses(&src, &dsts[1]), 0, "the bad one");
        assert_eq!(
            mgr.count_mapping_synapses(&src, &dsts[2]),
            1,
            "after the bad one"
        );
    }

    /// Areas of one genome must report one unit: a legacy percent (100) and the fraction (1) are
    /// the same excitability and are both stored and reported as the fraction.
    #[test]
    fn excitability_is_stored_and_reported_as_a_fraction() {
        use crate::models::CorticalAreaExt;
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
        };

        let mut mgr = ConnectomeManager::new_for_testing();
        let mut make = |bytes: &[u8; 8], value: Option<serde_json::Value>| {
            let id = CorticalID::try_from_bytes(bytes).unwrap();
            let mut area = CorticalArea::new(
                id,
                0,
                "a".to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            if let Some(value) = value {
                area.properties
                    .insert("neuron_excitability".to_string(), value);
            }
            mgr.add_cortical_area(area).unwrap();
            id
        };
        let percent = make(b"cexcpct1", Some(serde_json::json!(100)));
        let fraction = make(b"cexcfrc1", Some(serde_json::json!(1.0)));
        let partial = make(b"cexcpar1", Some(serde_json::json!(0.25)));
        let legacy_partial = make(b"cexcleg1", Some(serde_json::json!(25)));
        let unset = make(b"cexcunk1", None);
        for (id, expected) in [
            (percent, 1.0),
            (fraction, 1.0),
            (partial, 0.25),
            (legacy_partial, 0.25),
        ] {
            let area = mgr.get_cortical_area(&id).unwrap();
            let stored = area.properties["neuron_excitability"].as_f64().unwrap();
            assert!(
                (stored - expected).abs() < 1e-6,
                "stored {stored} for {expected}"
            );
            assert!((f64::from(area.neuron_excitability()) - expected).abs() < 1e-6);
        }
        assert!(!mgr
            .get_cortical_area(&unset)
            .unwrap()
            .properties
            .contains_key("neuron_excitability"));
        assert_eq!(
            mgr.get_cortical_area(&unset).unwrap().neuron_excitability(),
            1.0
        );
    }
}
