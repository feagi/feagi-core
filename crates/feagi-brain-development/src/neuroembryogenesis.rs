// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Neuroembryogenesis - Brain Development from Genome.

This module orchestrates the development of a functional connectome (phenotype)
from a genome blueprint (genotype). It coordinates:

1. **Corticogenesis**: Creating cortical area structures
2. **Voxelogenesis**: Establishing 3D spatial framework
3. **Neurogenesis**: Generating neurons within cortical areas
4. **Synaptogenesis**: Forming synaptic connections between neurons

The process is biologically inspired by embryonic brain development.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::connectome_manager::ConnectomeManager;
use crate::models::{CorticalArea, CorticalID};
use crate::types::{BduError, BduResult};
use feagi_evolutionary::{
    apply_genome_title_to_unique_top_circuit, wrap_parentless_regions_under_named_root,
    RuntimeGenome,
};
use feagi_npu_neural::types::{Precision, QuantizationSpec};
use feagi_structures::genomic::brain_regions::ROOT_BRAIN_REGION_NAME;
use parking_lot::RwLock;
use std::sync::Arc;
use tracing::{debug, error, info, trace, warn};

/// Label for the CUSTOM/MEMORY subregion when the genome JSON has no `brain_regions` and
/// neuroembryogenesis must synthesize one. Prefer `metadata.genome_title` so Hub replace/upload
/// shows the circuit title instead of the generic "Autogen Circuit".
fn autogen_subregion_display_name(genome_title: &str) -> String {
    let t = genome_title.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("untitled") {
        "Autogen Circuit".to_string()
    } else {
        t.to_string()
    }
}

/// Order region IDs so every parent in `region_ids` is emitted before its children.
///
/// Genome `brain_regions` is a `HashMap`, so iteration order is not stable. Inserting in
/// that order fails whenever a nested child (e.g. grandchild of root) is visited before
/// its parent. Kahn's algorithm makes insert order independent of hashing.
///
/// A region's in-degree is 1 only when its parent is also in `region_ids`. Regions whose
/// parent is the already-inserted root (or missing from this set) start ready.
/// Cyclic leftovers are appended after the acyclic prefix so the caller still attempts
/// insert and surfaces the existing "Parent region does not exist" error.
fn order_regions_parent_before_child(
    region_ids: &[String],
    region_parent_map: &std::collections::HashMap<String, String>,
) -> Vec<String> {
    use std::collections::{HashMap, HashSet, VecDeque};

    let id_set: HashSet<&str> = region_ids.iter().map(String::as_str).collect();
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut in_degree: HashMap<&str, usize> =
        region_ids.iter().map(|id| (id.as_str(), 0usize)).collect();

    for id in region_ids {
        if let Some(parent) = region_parent_map.get(id) {
            if id_set.contains(parent.as_str()) {
                if let Some(degree) = in_degree.get_mut(id.as_str()) {
                    *degree += 1;
                }
                children
                    .entry(parent.as_str())
                    .or_default()
                    .push(id.as_str());
            }
        }
    }

    let mut ready: Vec<&str> = in_degree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(id, _)| *id)
        .collect();
    ready.sort_unstable();

    let mut ordered = Vec::with_capacity(region_ids.len());
    let mut queue: VecDeque<&str> = ready.into();

    while let Some(id) = queue.pop_front() {
        ordered.push(id.to_string());
        if let Some(kids) = children.get_mut(id) {
            kids.sort_unstable();
            for child in kids.iter().copied() {
                if let Some(degree) = in_degree.get_mut(child) {
                    *degree -= 1;
                    if *degree == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }

    if ordered.len() < region_ids.len() {
        let emitted: HashSet<&str> = ordered.iter().map(String::as_str).collect();
        let mut leftovers: Vec<String> = region_ids
            .iter()
            .filter(|id| !emitted.contains(id.as_str()))
            .cloned()
            .collect();
        leftovers.sort();
        ordered.extend(leftovers);
    }

    ordered
}

/// Development stage tracking
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevelopmentStage {
    /// Initial state, not started
    Initialization,
    /// Creating cortical area structures
    Corticogenesis,
    /// Establishing spatial framework
    Voxelogenesis,
    /// Generating neurons
    Neurogenesis,
    /// Forming synaptic connections
    Synaptogenesis,
    /// Development completed successfully
    Completed,
    /// Development failed
    Failed,
}

/// Development progress information
#[derive(Debug, Clone)]
pub struct DevelopmentProgress {
    /// Current development stage
    pub stage: DevelopmentStage,
    /// Progress percentage within current stage (0-100)
    pub progress: u8,
    /// Cortical areas created
    pub cortical_areas_created: usize,
    /// Neurons created
    pub neurons_created: usize,
    /// Synapses created
    pub synapses_created: usize,
    /// Duration of development in milliseconds
    pub duration_ms: u64,
}

impl Default for DevelopmentProgress {
    fn default() -> Self {
        Self {
            stage: DevelopmentStage::Initialization,
            progress: 0,
            cortical_areas_created: 0,
            neurons_created: 0,
            synapses_created: 0,
            duration_ms: 0,
        }
    }
}

/// Neuroembryogenesis orchestrator
///
/// Manages the development of a brain from genome instructions.
/// Uses ConnectomeManager to build the actual neural structures.
///
/// # Type Parameters
/// - `T: NeuralValue`: The numeric precision for the connectome (f32, INT8Value, f16)
pub struct Neuroembryogenesis {
    /// Reference to ConnectomeManager for building structures
    connectome_manager: Arc<RwLock<ConnectomeManager>>,

    /// Current development progress
    progress: Arc<RwLock<DevelopmentProgress>>,

    /// Start time for duration tracking
    start_time: std::time::Instant,
}

/// Order in which a genome's areas are registered: core areas first in reserved index order,
/// then areas with a stored index in index order, then areas without one by id.
///
/// `genome.cortical_areas` is a `HashMap`, so iterating it registers areas in a different order
/// on every load. That breaks the rule that core area `n` owns neuron `n` and gives the other
/// areas different indices each time.
pub fn registration_order_key(cortical_id: &CorticalID, area: &CorticalArea) -> (u8, u32, String) {
    use feagi_structures::genomic::cortical_area::CoreCorticalType;

    const CORE_ORDER: [CoreCorticalType; 7] = [
        CoreCorticalType::Death,
        CoreCorticalType::Power,
        CoreCorticalType::Fatigue,
        CoreCorticalType::Pain,
        CoreCorticalType::Pleasure,
        CoreCorticalType::Fear,
        CoreCorticalType::Hope,
    ];
    if let Some(position) = CORE_ORDER
        .iter()
        .position(|core| core.to_cortical_id() == *cortical_id)
    {
        return (0, position as u32, String::new());
    }
    if area.cortical_idx != 0 {
        return (1, area.cortical_idx, cortical_id.as_base_64());
    }
    (2, 0, cortical_id.as_base_64())
}

/// The genome's areas in registration order (see [`registration_order_key`]).
fn ordered_genome_areas(genome: &RuntimeGenome) -> Vec<(&CorticalID, &CorticalArea)> {
    let mut areas: Vec<(&CorticalID, &CorticalArea)> = genome.cortical_areas.iter().collect();
    areas.sort_by_key(|(cortical_id, area)| registration_order_key(cortical_id, area));
    areas
}

impl Neuroembryogenesis {
    /// Create a new neuroembryogenesis instance
    pub fn new(connectome_manager: Arc<RwLock<ConnectomeManager>>) -> Self {
        Self {
            connectome_manager,
            progress: Arc::new(RwLock::new(DevelopmentProgress::default())),
            start_time: std::time::Instant::now(),
        }
    }

    /// Get current development progress
    pub fn get_progress(&self) -> DevelopmentProgress {
        self.progress.read().clone()
    }

    /// Sync existing core neuron parameters with cortical area properties.
    ///
    /// This updates neuron parameters in-place without creating new neurons.
    fn sync_core_neuron_params(&self, cortical_idx: u32, area: &CorticalArea) -> BduResult<()> {
        use crate::models::CorticalAreaExt;

        let npu_arc = {
            let manager = self.connectome_manager.read();
            manager
                .get_npu()
                .cloned()
                .ok_or_else(|| BduError::Internal("NPU not connected".to_string()))?
        };

        let mut npu_lock = npu_arc
            .lock()
            .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;

        npu_lock.update_cortical_area_threshold_with_gradient(
            cortical_idx,
            area.firing_threshold(),
            area.firing_threshold_increment_x(),
            area.firing_threshold_increment_y(),
            area.firing_threshold_increment_z(),
        );
        npu_lock.update_cortical_area_threshold_limit(cortical_idx, area.firing_threshold_limit());
        npu_lock.update_cortical_area_leak(cortical_idx, area.leak_coefficient());
        npu_lock.update_cortical_area_constant_leak(cortical_idx, area.constant_leak());
        npu_lock.update_cortical_area_excitability(cortical_idx, area.neuron_excitability());
        npu_lock.update_cortical_area_refractory_period(cortical_idx, area.refractory_period());
        npu_lock.update_cortical_area_consecutive_fire_limit(
            cortical_idx,
            area.consecutive_fire_count() as u16,
        );
        npu_lock.update_cortical_area_snooze_period(cortical_idx, area.snooze_period());
        npu_lock.update_cortical_area_mp_charge_accumulation(
            cortical_idx,
            area.mp_charge_accumulation(),
        );

        Ok(())
    }

    /// Incrementally add cortical areas to an existing connectome
    ///
    /// This is for adding new cortical areas after the initial genome has been loaded.
    /// Unlike `develop_from_genome()`, this only processes the new areas.
    ///
    /// # Arguments
    /// * `areas` - The cortical areas to add
    /// * `genome` - The full runtime genome (needed for synaptogenesis context)
    ///
    /// # Returns
    /// * Number of neurons created and synapses created
    pub fn add_cortical_areas(
        &mut self,
        areas: Vec<CorticalArea>,
        genome: &RuntimeGenome,
    ) -> BduResult<(usize, usize)> {
        info!(target: "feagi-bdu", "🧬 Incrementally adding {} cortical areas", areas.len());

        let mut total_neurons = 0;
        let mut total_synapses = 0;

        // Stage 1: Add cortical area structures (Corticogenesis)
        for area in &areas {
            let mut manager = self.connectome_manager.write();
            manager.add_cortical_area(area.clone())?;
            info!(target: "feagi-bdu", "  ✓ Added cortical area structure: {}", area.cortical_id.as_base_64());
        }

        // Stage 2: Create neurons for each area (Neurogenesis)
        // CRITICAL: Create core area neurons FIRST to ensure deterministic IDs
        use feagi_structures::genomic::cortical_area::CoreCorticalType;
        let death_id = CoreCorticalType::Death.to_cortical_id();
        let power_id = CoreCorticalType::Power.to_cortical_id();
        let fatigue_id = CoreCorticalType::Fatigue.to_cortical_id();
        let pain_id = CoreCorticalType::Pain.to_cortical_id();
        let pleasure_id = CoreCorticalType::Pleasure.to_cortical_id();
        let fear_id = CoreCorticalType::Fear.to_cortical_id();
        let hope_id = CoreCorticalType::Hope.to_cortical_id();

        let mut core_areas = Vec::new();
        let mut other_areas = Vec::new();

        // Separate core areas from other areas
        for area in &areas {
            if area.cortical_id == death_id {
                core_areas.push((0, area)); // Area 0 = _death
            } else if area.cortical_id == power_id {
                core_areas.push((1, area)); // Area 1 = _power
            } else if area.cortical_id == fatigue_id {
                core_areas.push((2, area)); // Area 2 = _fatigue
            } else if area.cortical_id == pain_id {
                core_areas.push((3, area)); // Area 3 = _pain
            } else if area.cortical_id == pleasure_id {
                core_areas.push((4, area)); // Area 4 = _pleasure
            } else if area.cortical_id == fear_id {
                core_areas.push((5, area)); // Area 5 = _fear
            } else if area.cortical_id == hope_id {
                core_areas.push((6, area)); // Area 6 = _hope
            } else {
                other_areas.push(area);
            }
        }

        // Sort core areas by their deterministic index (0..=6)
        core_areas.sort_by_key(|(idx, _)| *idx);

        // STEP 1: Create core area neurons FIRST
        if !core_areas.is_empty() {
            info!(target: "feagi-bdu", "  🎯 Creating core area neurons FIRST ({} areas) for deterministic IDs", core_areas.len());
            for (core_idx, area) in &core_areas {
                let existing_core_neurons = {
                    let manager = self.connectome_manager.read();
                    let npu = manager.get_npu();
                    match npu {
                        Some(npu_arc) => {
                            let npu_lock = npu_arc.lock();
                            match npu_lock {
                                Ok(npu_guard) => {
                                    npu_guard.get_neurons_in_cortical_area(*core_idx).len()
                                }
                                Err(_) => 0,
                            }
                        }
                        None => 0,
                    }
                };

                if existing_core_neurons > 0 {
                    self.sync_core_neuron_params(*core_idx, area)?;
                    let refreshed = {
                        let manager = self.connectome_manager.read();
                        manager.refresh_neuron_count_for_area(&area.cortical_id)
                    };
                    let count = refreshed.unwrap_or(existing_core_neurons);
                    total_neurons += count;
                    info!(
                        target: "feagi-bdu",
                        "  ↪ Skipping core neuron creation for {} (existing={}, idx={})",
                        area.cortical_id.as_base_64(),
                        count,
                        core_idx
                    );
                    continue;
                }
                let neurons_created = {
                    let mut manager = self.connectome_manager.write();
                    manager.create_neurons_for_area(&area.cortical_id)
                };

                match neurons_created {
                    Ok(count) => {
                        total_neurons += count as usize;
                        info!(target: "feagi-bdu", "  ✅ Created {} neurons for core area {} (deterministic ID: neuron {})",
                            count, area.cortical_id.as_base_64(), core_idx);
                    }
                    Err(e) => {
                        error!(target: "feagi-bdu", "  ❌ FATAL: Failed to create neurons for core area {}: {}", area.cortical_id.as_base_64(), e);
                        return Err(e);
                    }
                }
            }
        }

        // STEP 2: Create neurons for other areas
        for area in &other_areas {
            let neurons_created = {
                let mut manager = self.connectome_manager.write();
                manager.create_neurons_for_area(&area.cortical_id)
            };

            match neurons_created {
                Ok(count) => {
                    total_neurons += count as usize;
                    trace!(
                        target: "feagi-bdu",
                        "Created {} neurons for area {}",
                        count,
                        area.cortical_id.as_base_64()
                    );
                }
                Err(e) => {
                    error!(target: "feagi-bdu", "  ❌ FATAL: Failed to create neurons for {}: {}", area.cortical_id.as_base_64(), e);
                    // CRITICAL: NPU capacity errors must propagate to UI
                    return Err(e);
                }
            }
        }

        // Stage 3: Create synapses for each area (Synaptogenesis)
        for area in &areas {
            // Check if area has mappings
            let has_dstmap = area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .map(|m| !m.is_empty())
                .unwrap_or(false);

            if !has_dstmap {
                debug!(target: "feagi-bdu", "  No mappings for area {}", area.cortical_id.as_base_64());
                continue;
            }

            let synapses_created = {
                let mut manager = self.connectome_manager.write();
                manager.apply_cortical_mapping(&area.cortical_id)
            };

            match synapses_created {
                Ok(count) => {
                    total_synapses += count as usize;
                    trace!(
                        target: "feagi-bdu",
                        "Created {} synapses for area {}",
                        count,
                        area.cortical_id
                    );
                }
                Err(e) => {
                    warn!(target: "feagi-bdu", "  ⚠️ Failed to create synapses for {}: {}", area.cortical_id, e);
                    let estimated = estimate_synapses_for_area(area, genome);
                    total_synapses += estimated;
                }
            }
        }

        info!(target: "feagi-bdu", "✅ Incremental add complete: {} areas, {} neurons, {} synapses",
              areas.len(), total_neurons, total_synapses);

        Ok((total_neurons, total_synapses))
    }

    /// Develop the brain from a genome
    ///
    /// This is the main entry point that orchestrates all development stages.
    pub fn develop_from_genome(&mut self, genome: &RuntimeGenome) -> BduResult<()> {
        info!(target: "feagi-bdu","🧬 Starting neuroembryogenesis for genome: {}", genome.metadata.genome_id);

        // Phase 5: Parse quantization precision and dispatch to type-specific builder
        let _quantization_precision = &genome.physiology.quantization_precision;
        // Precision parsing handled in genome loader
        let quant_spec = QuantizationSpec::default();

        info!(target: "feagi-bdu",
            "   Quantization precision: {:?} (range: [{}, {}] for membrane potential)",
            quant_spec.precision,
            quant_spec.membrane_potential_min,
            quant_spec.membrane_potential_max
        );

        // Phase 6: Type dispatch - Neuroembryogenesis is now fully generic!
        // The precision is determined by the type T of this Neuroembryogenesis instance.
        // All stages (corticogenesis, neurogenesis, synaptogenesis) automatically use the correct type.
        match quant_spec.precision {
            Precision::FP32 => {
                info!(target: "feagi-bdu", "   ✓ Using FP32 (32-bit floating-point) - highest precision");
                info!(target: "feagi-bdu", "   Memory usage: Baseline (4 bytes/neuron for membrane potential)");
            }
            Precision::INT8 => {
                info!(target: "feagi-bdu", "   ✓ Using INT8 (8-bit integer) - memory efficient");
                info!(target: "feagi-bdu", "   Memory reduction: 42% (1 byte/neuron for membrane potential)");
                info!(target: "feagi-bdu", "   Quantization range: [{}, {}]",
                    quant_spec.membrane_potential_min,
                    quant_spec.membrane_potential_max);
                // Note: If this Neuroembryogenesis was created with <f32>, this will warn below
                // The caller must create Neuroembryogenesis::<INT8Value> to use INT8
            }
            Precision::FP16 => {
                warn!(target: "feagi-bdu", "   FP16 quantization requested but not yet implemented.");
                warn!(target: "feagi-bdu", "   FP16 support planned for future GPU optimization.");
                // Note: Requires f16 type and implementation
            }
        }

        // Type consistency is now handled by DynamicNPU at creation time
        // The caller (main.rs) peeks at genome precision and creates the correct DynamicNPU variant
        info!(target: "feagi-bdu", "   ✓ Quantization handled by DynamicNPU (dispatches at runtime)");

        // Update stage: Initialization
        self.update_stage(DevelopmentStage::Initialization, 0);

        // Stage 1: Corticogenesis - Create cortical area structures
        self.corticogenesis(genome)?;

        // Stage 2: Voxelogenesis - Establish spatial framework
        self.voxelogenesis(genome)?;

        // Stage 3: Neurogenesis - Generate neurons
        self.neurogenesis(genome)?;

        // Stage 4: Synaptogenesis - Form synaptic connections
        self.synaptogenesis(genome)?;

        // Mark as completed
        self.update_stage(DevelopmentStage::Completed, 100);

        let progress = self.progress.read();
        info!(target: "feagi-bdu",
            "✅ Neuroembryogenesis completed in {}ms: {} cortical areas, {} neurons, {} synapses",
            progress.duration_ms,
            progress.cortical_areas_created,
            progress.neurons_created,
            progress.synapses_created
        );

        Ok(())
    }

    /// Stage 1: Corticogenesis - Create cortical area structures
    fn corticogenesis(&mut self, genome: &RuntimeGenome) -> BduResult<()> {
        self.update_stage(DevelopmentStage::Corticogenesis, 0);
        info!(target: "feagi-bdu","🧠 Stage 1: Corticogenesis - Creating {} cortical areas", genome.cortical_areas.len());
        info!(target: "feagi-bdu","🔍 Genome brain_regions check: is_empty={}, count={}",
              genome.brain_regions.is_empty(), genome.brain_regions.len());
        if !genome.brain_regions.is_empty() {
            info!(target: "feagi-bdu","   Existing regions: {:?}", genome.brain_regions.keys().collect::<Vec<_>>());
        }

        let total_areas = genome.cortical_areas.len();

        // CRITICAL: Minimize lock scope - only hold lock when actually adding areas
        for (idx, (cortical_id, area)) in ordered_genome_areas(genome).into_iter().enumerate() {
            // Add cortical area to connectome - lock held only during this operation
            {
                let mut manager = self.connectome_manager.write();
                manager.add_cortical_area(area.clone())?;
            } // Lock released immediately after adding

            // Update progress (doesn't need lock)
            let progress_pct = ((idx + 1) * 100 / total_areas.max(1)) as u8;
            self.update_progress(|p| {
                p.cortical_areas_created = idx + 1;
                p.progress = progress_pct;
            });

            trace!(target: "feagi-bdu", "Created cortical area: {} ({})", cortical_id, area.name);
        }

        // Ensure brain regions structure exists (auto-generate if missing)
        // This matches Python's normalize_brain_region_membership() behavior
        info!(target: "feagi-bdu","🔍 BRAIN REGION AUTO-GEN CHECK: genome.brain_regions.is_empty() = {}", genome.brain_regions.is_empty());
        let (brain_regions_to_add, region_parent_map) = if genome.brain_regions.is_empty() {
            info!(target: "feagi-bdu","  ✅ TRIGGERING AUTO-GENERATION: No brain_regions in genome - auto-generating default root region");
            info!(target: "feagi-bdu","  📊 Genome has {} cortical areas to process", genome.cortical_areas.len());

            // Collect all cortical area IDs
            let all_cortical_ids = genome.cortical_areas.keys().cloned().collect::<Vec<_>>();
            info!(target: "feagi-bdu","  📊 Collected {} cortical area IDs: {:?}", all_cortical_ids.len(),
            if all_cortical_ids.len() <= 5 {
                format!("{:?}", all_cortical_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>())
            } else {
                format!("{:?}...", all_cortical_ids[0..5].iter().map(|id| id.to_string()).collect::<Vec<_>>())
            });

            // Classify areas into inputs/outputs based on their AreaType
            let mut auto_inputs = Vec::new();
            let mut auto_outputs = Vec::new();

            // Classify areas into categories following Python's normalize_brain_region_membership()
            let mut ipu_areas = Vec::new(); // Sensory inputs
            let mut opu_areas = Vec::new(); // Motor outputs
            let mut core_areas = Vec::new(); // Core/maintenance (like _power)
            let mut custom_memory_areas = Vec::new(); // CUSTOM/MEMORY (go to subregion)

            for (area_id, area) in genome.cortical_areas.iter() {
                // Classify following Python's logic with gradual migration to new type system:
                // 1. Areas starting with "_" are always CORE
                // 2. Check cortical_type_new (new strongly-typed system) - Phase 2+
                // 3. Check cortical_group property (parsed from genome)
                // 4. Fallback to area_type (old simple enum)

                let area_id_str = area_id.to_string();
                // Note: Core IDs are 8-byte padded and start with "___" (three underscores)
                let category = if area_id_str.starts_with("___") {
                    "CORE"
                } else if let Ok(cortical_type) = area.cortical_id.as_cortical_type() {
                    // Use cortical type from CorticalID
                    use feagi_structures::genomic::cortical_area::CorticalAreaType;
                    match cortical_type {
                        CorticalAreaType::Core(_) => "CORE",
                        CorticalAreaType::BrainInput(_) => "IPU",
                        CorticalAreaType::BrainOutput(_) => "OPU",
                        CorticalAreaType::Memory(_) => "MEMORY",
                        CorticalAreaType::Custom(_) => "CUSTOM",
                        CorticalAreaType::Modulator => "MODULATOR",
                    }
                } else {
                    // Fallback to cortical_group property or area_type
                    let cortical_group = area
                        .properties
                        .get("cortical_group")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_uppercase());

                    match cortical_group.as_deref() {
                        Some("IPU") => "IPU",
                        Some("OPU") => "OPU",
                        Some("CORE") => "CORE",
                        Some("MEMORY") => "MEMORY",
                        Some("CUSTOM") => "CUSTOM",
                        Some("MODULATOR") => "MODULATOR",
                        _ => "CUSTOM", // Default fallback
                    }
                };

                // Phase 3: Enhanced logging with detailed type information
                if ipu_areas.len() + opu_areas.len() + core_areas.len() + custom_memory_areas.len()
                    < 5
                {
                    let source = if area.cortical_id.as_cortical_type().is_ok() {
                        "cortical_id_type"
                    } else if area.properties.contains_key("cortical_group") {
                        "cortical_group"
                    } else {
                        "default_fallback"
                    };

                    // Phase 3: Show detailed type information if available
                    if area.cortical_id.as_cortical_type().is_ok() {
                        let type_desc = crate::cortical_type_utils::describe_cortical_type(area);
                        let frame_handling =
                            if crate::cortical_type_utils::uses_absolute_frames(area) {
                                "absolute"
                            } else if crate::cortical_type_utils::uses_incremental_frames(area) {
                                "incremental"
                            } else {
                                "n/a"
                            };
                        info!(target: "feagi-bdu","    🔍 {}, frames={}, source={}",
                              type_desc, frame_handling, source);
                    } else {
                        info!(target: "feagi-bdu","    🔍 Area {}: category={}, source={}",
                              area_id_str, category, source);
                    }
                }

                // Assign to appropriate list
                match category {
                    "IPU" => {
                        ipu_areas.push(*area_id);
                        auto_inputs.push(*area_id);
                    }
                    "OPU" => {
                        opu_areas.push(*area_id);
                        auto_outputs.push(*area_id);
                    }
                    "CORE" | "MODULATOR" => {
                        core_areas.push(*area_id);
                    }
                    "MEMORY" | "CUSTOM" => {
                        custom_memory_areas.push(*area_id);
                    }
                    _ => {}
                }
            }

            info!(target: "feagi-bdu","  📊 Classification complete: IPU={}, OPU={}, CORE={}, CUSTOM/MEMORY={}",
                  ipu_areas.len(), opu_areas.len(), core_areas.len(), custom_memory_areas.len());

            // Build brain region structure following Python's normalize_brain_region_membership()
            use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
            let mut regions_map = std::collections::HashMap::new();

            // Step 1: Create root region with only IPU/OPU/CORE areas
            let mut root_area_ids = Vec::new();
            root_area_ids.extend(ipu_areas.iter().cloned());
            root_area_ids.extend(opu_areas.iter().cloned());
            root_area_ids.extend(core_areas.iter().cloned());

            // Analyze connections to determine actual inputs/outputs for root
            let (root_inputs, root_outputs) =
                Self::analyze_region_io(&root_area_ids, &genome.cortical_areas);

            // Convert CorticalID to base64 for with_areas()
            // Create a root region with a generated RegionID
            let root_region_id = RegionID::new();
            let root_region_id_str = root_region_id.to_string();

            let mut root_region = BrainRegion::new(
                root_region_id,
                ROOT_BRAIN_REGION_NAME.to_string(),
                RegionType::Undefined,
            )
            .expect("Failed to create root region")
            .with_areas(root_area_ids.iter().cloned());

            // Store inputs/outputs based on connection analysis
            if !root_inputs.is_empty() {
                root_region
                    .add_property("inputs".to_string(), serde_json::json!(root_inputs.clone()));
            }
            if !root_outputs.is_empty() {
                root_region.add_property(
                    "outputs".to_string(),
                    serde_json::json!(root_outputs.clone()),
                );
            }

            info!(target: "feagi-bdu","  ✅ Created root region with {} areas (IPU={}, OPU={}, CORE={}) - analyzed: {} inputs, {} outputs",
                  root_area_ids.len(), ipu_areas.len(), opu_areas.len(), core_areas.len(),
                  root_inputs.len(), root_outputs.len());

            // Step 2: Create subregion for CUSTOM/MEMORY areas if any exist
            let mut subregion_id = None;
            if !custom_memory_areas.is_empty() {
                // Convert CorticalID to base64 for sorting and hashing
                let mut custom_memory_strs: Vec<String> = custom_memory_areas
                    .iter()
                    .map(|id| id.as_base_64())
                    .collect();
                custom_memory_strs.sort(); // Sort for deterministic hash
                let combined = custom_memory_strs.join("|");

                // Use a simple hash (matching Python's sha1[:8])
                use std::collections::hash_map::DefaultHasher;
                use std::hash::{Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                combined.hash(&mut hasher);
                let hash = hasher.finish();
                let hash_hex = format!("{:08x}", hash as u32);
                let region_id = format!("region_autogen_{}", hash_hex);

                // Analyze connections to determine inputs/outputs for subregion
                let (subregion_inputs, subregion_outputs) =
                    Self::analyze_region_io(&custom_memory_areas, &genome.cortical_areas);

                // Calculate smart position: Place autogen region outside root's bounding box
                let autogen_position =
                    Self::calculate_autogen_region_position(&root_area_ids, genome);

                // Create subregion
                let subregion_name = autogen_subregion_display_name(&genome.metadata.genome_title);
                let mut subregion = BrainRegion::new(
                    RegionID::new(), // Generate new UUID instead of using string
                    subregion_name,
                    RegionType::Undefined, // RegionType no longer has Custom variant
                )
                .expect("Failed to create subregion")
                .with_areas(custom_memory_areas.iter().cloned());

                // Set 3D coordinates (place outside root's bounding box)
                subregion.add_property(
                    "coordinate_3d".to_string(),
                    serde_json::json!(autogen_position),
                );
                subregion.add_property("coordinate_2d".to_string(), serde_json::json!([0, 0]));

                // Store inputs/outputs for subregion
                if !subregion_inputs.is_empty() {
                    subregion.add_property(
                        "inputs".to_string(),
                        serde_json::json!(subregion_inputs.clone()),
                    );
                }
                if !subregion_outputs.is_empty() {
                    subregion.add_property(
                        "outputs".to_string(),
                        serde_json::json!(subregion_outputs.clone()),
                    );
                }

                let subregion_id_str = subregion.region_id.to_string();

                info!(target: "feagi-bdu","  ✅ Created subregion '{}' with {} CUSTOM/MEMORY areas ({} inputs, {} outputs)",
                      region_id, custom_memory_areas.len(), subregion_inputs.len(), subregion_outputs.len());

                regions_map.insert(subregion_id_str.clone(), subregion);
                subregion_id = Some(subregion_id_str);
            }

            regions_map.insert(root_region_id_str.clone(), root_region);

            // Count total inputs/outputs across all regions
            let total_inputs = root_inputs.len()
                + if let Some(ref sid) = subregion_id {
                    regions_map
                        .get(sid)
                        .and_then(|r| r.properties.get("inputs"))
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0)
                } else {
                    0
                };

            let total_outputs = root_outputs.len()
                + if let Some(ref sid) = subregion_id {
                    regions_map
                        .get(sid)
                        .and_then(|r| r.properties.get("outputs"))
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0)
                } else {
                    0
                };

            info!(target: "feagi-bdu","  ✅ Auto-generated {} brain region(s) with {} total cortical areas ({} total inputs, {} total outputs)",
                  regions_map.len(), all_cortical_ids.len(), total_inputs, total_outputs);

            // Return (regions_map, parent_map) so we can properly link hierarchy
            let mut parent_map = std::collections::HashMap::new();
            if let Some(ref sub_id) = subregion_id {
                parent_map.insert(sub_id.clone(), root_region_id_str.clone());
                info!(target: "feagi-bdu","  🔗 Parent relationship: {} -> {}", sub_id, root_region_id_str);
            }

            (regions_map, parent_map)
        } else {
            info!(target: "feagi-bdu","  📋 Genome already has {} brain regions - using existing structure", genome.brain_regions.len());
            let mut regions_map = genome.brain_regions.clone();
            if let Some(wrapper_id) = wrap_parentless_regions_under_named_root(&mut regions_map) {
                info!(
                    target: "feagi-bdu",
                    "  🔗 Wrapped parentless circuit(s) under new {} ({}); original circuit names preserved",
                    ROOT_BRAIN_REGION_NAME,
                    wrapper_id
                );
            }
            if let Some(circuit_name) = apply_genome_title_to_unique_top_circuit(
                &mut regions_map,
                &genome.metadata.genome_title,
            ) {
                info!(
                    target: "feagi-bdu",
                    "  Applied genome_title to unique top-level circuit: {}",
                    circuit_name
                );
            }
            // Parent links may be stored on each region as `parent_region_id` (properties). Flat/v3
            // exports often omit them; without parents, add_brain_region(..., None) only registers the
            // first region as root and leaves other regions detached — BV then shows an empty tree.
            let mut region_parent_map: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for (region_id, region) in &regions_map {
                if let Some(pid) = region
                    .properties
                    .get("parent_region_id")
                    .and_then(|v| v.as_str())
                {
                    region_parent_map.insert(region_id.clone(), pid.to_string());
                }
            }
            if region_parent_map.is_empty() {
                if let Some((root_id, _)) = regions_map
                    .iter()
                    .find(|(_, r)| r.name == ROOT_BRAIN_REGION_NAME)
                {
                    for (region_id, region) in &regions_map {
                        if region.name == ROOT_BRAIN_REGION_NAME {
                            continue;
                        }
                        region_parent_map.insert(region_id.clone(), root_id.clone());
                    }
                    if !region_parent_map.is_empty() {
                        info!(target: "feagi-bdu",
                            "  🔗 Inferred {} sub-region parent link(s) under root {}",
                            region_parent_map.len(),
                            root_id
                        );
                    }
                } else {
                    warn!(target: "feagi-bdu",
                        "  ⚠️ brain_regions present but no '{}' and no parent_region_id — hierarchy may not load in BV",
                        ROOT_BRAIN_REGION_NAME
                    );
                }
            }
            (regions_map, region_parent_map)
        };

        // Add brain regions with proper parent relationships - minimize lock scope
        {
            let mut manager = self.connectome_manager.write();
            let brain_region_count = brain_regions_to_add.len();
            info!(target: "feagi-bdu","  Adding {} brain regions from genome", brain_region_count);

            // Named root first (parent=None). Remaining regions are inserted in
            // parent-before-child order so nested trees do not depend on HashMap iteration.
            let root_entry = brain_regions_to_add
                .iter()
                .find(|(_, region)| region.name == ROOT_BRAIN_REGION_NAME);
            if let Some((root_id, root_region)) = root_entry {
                manager.add_brain_region(root_region.clone(), None)?;
                debug!(target: "feagi-bdu","    ✓ Added brain region: {} ({}) [parent=None]", root_id, ROOT_BRAIN_REGION_NAME);
            }

            let remaining_ids: Vec<String> = brain_regions_to_add
                .iter()
                .filter(|(_, region)| region.name != ROOT_BRAIN_REGION_NAME)
                .map(|(region_id, _)| region_id.clone())
                .collect();
            let ordered_ids = order_regions_parent_before_child(&remaining_ids, &region_parent_map);

            for region_id in ordered_ids {
                let region = brain_regions_to_add.get(&region_id).ok_or_else(|| {
                    BduError::Internal(format!(
                        "Ordered region {} missing from genome region map",
                        region_id
                    ))
                })?;
                let parent_id = region_parent_map.get(&region_id).cloned();
                manager.add_brain_region(region.clone(), parent_id.clone())?;
                debug!(target: "feagi-bdu","    ✓ Added brain region: {} ({}) [parent={:?}]",
                       region_id, region.name, parent_id);
            }

            info!(target: "feagi-bdu","  Total brain regions in ConnectomeManager: {}", manager.get_brain_region_ids().len());

            manager.replace_classifiers(genome.classifiers.clone());
            let dropped_plates = manager.replace_io_plates(genome.io_plates.clone());
            // The scope drop unwired the live areas; the loaded genome is not rewritten here.
            let _ = manager.take_unwired_io_mappings();
            if !dropped_plates.is_empty() {
                info!(
                    target: "feagi-bdu",
                    "  Dropped {} IO plate reservation(s) from another reservation scope; their areas are Unassigned",
                    dropped_plates.len()
                );
            }
            for classifier in genome.classifiers.values() {
                if let Some(region) = manager.get_brain_region_mut(&classifier.parent_region_id) {
                    for area_id in classifier.owned_area_ids() {
                        if let Ok(cortical_id) =
                            feagi_structures::genomic::cortical_area::CorticalID::try_from_base_64(
                                &area_id,
                            )
                        {
                            region.add_area(cortical_id);
                        }
                    }
                }
            }
            manager.apply_loaded_classifier_assemblies();
            info!(
                target: "feagi-bdu",
                "  Loaded {} classifier assemblies from genome",
                genome.classifiers.len()
            );

            // Derive region IO (including each designated port's `port_encoding`) from the loaded
            // regions and mappings, the same pass every later mapping or membership change runs.
            manager.recompute_brain_region_io_registry()?;
        } // Lock released

        self.update_stage(DevelopmentStage::Corticogenesis, 100);
        info!(target: "feagi-bdu","  ✅ Corticogenesis complete: {} cortical areas created", total_areas);

        Ok(())
    }

    /// Stage 2: Voxelogenesis - Establish spatial framework
    fn voxelogenesis(&mut self, _genome: &RuntimeGenome) -> BduResult<()> {
        self.update_stage(DevelopmentStage::Voxelogenesis, 0);
        info!(target: "feagi-bdu","📐 Stage 2: Voxelogenesis - Establishing spatial framework");

        // Spatial framework is implicitly established by cortical area dimensions
        // The Morton spatial hash in ConnectomeManager handles the actual indexing

        self.update_stage(DevelopmentStage::Voxelogenesis, 100);
        info!(target: "feagi-bdu","  ✅ Voxelogenesis complete: Spatial framework established");

        Ok(())
    }

    /// Stage 3: Neurogenesis - Generate neurons within cortical areas
    ///
    /// This uses ConnectomeManager which delegates to NPU's SIMD-optimized batch operations.
    /// Each cortical area is processed with `create_cortical_area_neurons()` which creates
    /// ALL neurons for that area in one vectorized operation (not a loop).
    ///
    /// CRITICAL: Core areas (0=_death, 1=_power, 2=_fatigue, 3=_pain, 4=_pleasure, 5=_fear, 6=_hope) are created
    /// FIRST to ensure deterministic neuron IDs.
    fn neurogenesis(&mut self, genome: &RuntimeGenome) -> BduResult<()> {
        self.update_stage(DevelopmentStage::Neurogenesis, 0);
        info!(target: "feagi-bdu","🔬 Stage 3: Neurogenesis - Generating neurons (SIMD-optimized batches)");

        let expected_neurons = genome.stats.innate_neuron_count;
        info!(target: "feagi-bdu","  Expected innate neurons from genome: {}", expected_neurons);

        // CRITICAL: Identify core areas first to ensure deterministic neuron IDs
        use feagi_structures::genomic::cortical_area::CoreCorticalType;
        let death_id = CoreCorticalType::Death.to_cortical_id();
        let power_id = CoreCorticalType::Power.to_cortical_id();
        let fatigue_id = CoreCorticalType::Fatigue.to_cortical_id();
        let pain_id = CoreCorticalType::Pain.to_cortical_id();
        let pleasure_id = CoreCorticalType::Pleasure.to_cortical_id();
        let fear_id = CoreCorticalType::Fear.to_cortical_id();
        let hope_id = CoreCorticalType::Hope.to_cortical_id();

        let mut core_areas = Vec::new();
        let mut other_areas = Vec::new();

        // Separate core areas from other areas
        for (cortical_id, area) in genome.cortical_areas.iter() {
            if *cortical_id == death_id {
                core_areas.push((0, *cortical_id, area)); // Area 0 = _death
            } else if *cortical_id == power_id {
                core_areas.push((1, *cortical_id, area)); // Area 1 = _power
            } else if *cortical_id == fatigue_id {
                core_areas.push((2, *cortical_id, area)); // Area 2 = _fatigue
            } else if *cortical_id == pain_id {
                core_areas.push((3, *cortical_id, area)); // Area 3 = _pain
            } else if *cortical_id == pleasure_id {
                core_areas.push((4, *cortical_id, area)); // Area 4 = _pleasure
            } else if *cortical_id == fear_id {
                core_areas.push((5, *cortical_id, area)); // Area 5 = _fear
            } else if *cortical_id == hope_id {
                core_areas.push((6, *cortical_id, area)); // Area 6 = _hope
            } else {
                other_areas.push((*cortical_id, area));
            }
        }

        // Sort core areas by their deterministic index (0..=6); the rest in registration order
        core_areas.sort_by_key(|(idx, _, _)| *idx);
        other_areas.sort_by_key(|(cortical_id, area)| registration_order_key(cortical_id, area));

        info!(target: "feagi-bdu","  🎯 Creating core area neurons FIRST ({} areas) for deterministic IDs", core_areas.len());

        let mut total_neurons_created = 0;
        let mut processed_count = 0;
        let total_areas = genome.cortical_areas.len();

        // STEP 1: Create core area neurons FIRST (in order: 0..=6)
        for (core_idx, cortical_id, area) in &core_areas {
            let existing_core_neurons = {
                let manager = self.connectome_manager.read();
                let npu = manager.get_npu();
                match npu {
                    Some(npu_arc) => {
                        let npu_lock = npu_arc.lock();
                        match npu_lock {
                            Ok(npu_guard) => {
                                npu_guard.get_neurons_in_cortical_area(*core_idx).len()
                            }
                            Err(_) => 0,
                        }
                    }
                    None => 0,
                }
            };

            if existing_core_neurons > 0 {
                self.sync_core_neuron_params(*core_idx, area)?;
                let refreshed = {
                    let manager = self.connectome_manager.read();
                    manager.refresh_neuron_count_for_area(cortical_id)
                };
                let count = refreshed.unwrap_or(existing_core_neurons);
                total_neurons_created += count;
                info!(
                    target: "feagi-bdu",
                    "  ↪ Skipping core neuron creation for {} (existing={}, idx={})",
                    cortical_id.as_base_64(),
                    count,
                    core_idx
                );
                processed_count += 1;
                let progress_pct = (processed_count * 100 / total_areas.max(1)) as u8;
                self.update_progress(|p| {
                    p.neurons_created = total_neurons_created;
                    p.progress = progress_pct;
                });
                continue;
            }
            let per_voxel_count = area
                .properties
                .get("neurons_per_voxel")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as i64;

            let cortical_id_str = cortical_id.to_string();
            info!(target: "feagi-bdu","  🔋 [CORE-AREA {}] {} - dimensions: {:?}, per_voxel: {}",
                core_idx, cortical_id_str, area.dimensions, per_voxel_count);

            if per_voxel_count == 0 {
                warn!(target: "feagi-bdu","  ⚠️ Skipping core area {} - per_voxel_neuron_cnt is 0", cortical_id_str);
                continue;
            }

            // Create neurons for core area (ensures deterministic ID: area 0→neuron 0, area 1→neuron 1, area 2→neuron 2)
            let neurons_created = {
                let manager_arc = self.connectome_manager.clone();
                let mut manager = manager_arc.write();
                manager.create_neurons_for_area(cortical_id)
            };

            match neurons_created {
                Ok(count) => {
                    total_neurons_created += count as usize;
                    info!(target: "feagi-bdu","  ✅ Created {} neurons for core area {} (deterministic ID: neuron {})",
                        count, cortical_id_str, core_idx);
                }
                Err(e) => {
                    error!(target: "feagi-bdu","  ❌ FATAL: Failed to create neurons for core area {}: {}", cortical_id_str, e);
                    return Err(e);
                }
            }

            processed_count += 1;
            let progress_pct = (processed_count * 100 / total_areas.max(1)) as u8;
            self.update_progress(|p| {
                p.neurons_created = total_neurons_created;
                p.progress = progress_pct;
            });
        }

        // STEP 2: Create neurons for all other areas
        info!(target: "feagi-bdu","  📦 Creating neurons for {} other areas", other_areas.len());
        for (cortical_id, area) in &other_areas {
            // Get neurons_per_voxel from typed field (single source of truth)
            let _per_voxel_count = area
                .properties
                .get("neurons_per_voxel")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as i64;

            let per_voxel_count = area
                .properties
                .get("neurons_per_voxel")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as i64;

            let cortical_id_str = cortical_id.to_string();

            if per_voxel_count == 0 {
                warn!(target: "feagi-bdu","  ⚠️ Skipping area {} - per_voxel_neuron_cnt is 0 (will have NO neurons!)", cortical_id_str);
                continue;
            }

            // Call ConnectomeManager to create neurons (delegates to NPU)
            // CRITICAL: Minimize lock scope - only hold lock during neuron creation
            let neurons_created = {
                let manager_arc = self.connectome_manager.clone();
                let mut manager = manager_arc.write();
                manager.create_neurons_for_area(cortical_id)
            }; // Lock released immediately

            match neurons_created {
                Ok(count) => {
                    total_neurons_created += count as usize;
                    trace!(
                        target: "feagi-bdu",
                        "Created {} neurons for area {}",
                        count,
                        cortical_id_str
                    );
                }
                Err(e) => {
                    // If NPU not connected, calculate expected count
                    warn!(target: "feagi-bdu","  Failed to create neurons for {}: {} (NPU may not be connected)",
                        cortical_id_str, e);
                    let total_voxels = area.dimensions.width as usize
                        * area.dimensions.height as usize
                        * area.dimensions.depth as usize;
                    let expected = total_voxels * per_voxel_count as usize;
                    total_neurons_created += expected;
                }
            }

            processed_count += 1;
            // Update progress
            let progress_pct = (processed_count * 100 / total_areas.max(1)) as u8;
            self.update_progress(|p| {
                p.neurons_created = total_neurons_created;
                p.progress = progress_pct;
            });
        }

        // Compare with genome stats (info only - stats may count only innate neurons while we create all voxels)
        if expected_neurons > 0 && total_neurons_created != expected_neurons {
            trace!(target: "feagi-bdu",
                created_neurons = total_neurons_created,
                genome_stats_innate = expected_neurons,
                "Neuron creation complete (genome stats may only count innate neurons)"
            );
        }

        self.update_stage(DevelopmentStage::Neurogenesis, 100);
        info!(target: "feagi-bdu","  ✅ Neurogenesis complete: {} neurons created", total_neurons_created);

        Ok(())
    }

    /// Stage 4: Synaptogenesis - Form synaptic connections between neurons
    ///
    /// This uses ConnectomeManager which delegates to NPU's morphology functions.
    /// Each morphology application (`apply_projector_morphology`, etc.) processes ALL neurons
    /// from the source area and creates ALL synapses in one SIMD-optimized batch operation.
    fn synaptogenesis(&mut self, genome: &RuntimeGenome) -> BduResult<()> {
        self.update_stage(DevelopmentStage::Synaptogenesis, 0);
        info!(target: "feagi-bdu","🔗 Stage 4: Synaptogenesis - Forming synaptic connections (SIMD-optimized batches)");

        let expected_synapses = genome.stats.innate_synapse_count;
        info!(target: "feagi-bdu","  Expected innate synapses from genome: {}", expected_synapses);

        self.rebuild_memory_twin_mappings()?;
        self.connectome_manager
            .write()
            .sync_modulators_from_genome(genome)?;

        let mut total_synapses_created = 0;
        let total_areas = genome.cortical_areas.len();

        // The per-rule synapse-index rebuilds in the mapping-application path are deferred for
        // the whole loop (cost would grow with rules x synapses); the single rebuild below
        // makes the index current. The guard clears the deferral on every exit path.
        let bulk_guard = self.connectome_manager.read().begin_bulk_synapse_build();

        // Process each source area via ConnectomeManager (each mapping = one SIMD batch)
        // NOTE: Loop is over AREAS, not synapses. Each area applies all mappings in batch calls.
        for (idx, (_src_cortical_id, src_area)) in genome.cortical_areas.iter().enumerate() {
            // Check if area has mappings
            let has_dstmap = src_area
                .properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .map(|m| !m.is_empty())
                .unwrap_or(false);

            if !has_dstmap {
                trace!(target: "feagi-bdu", "No dstmap for area {}", &src_area.cortical_id);
                continue;
            }

            // Call ConnectomeManager to apply cortical mappings (delegates to NPU)
            // CRITICAL: Minimize lock scope - only hold lock during synapse creation
            // Use src_area.cortical_id (the actual ID stored in ConnectomeManager)
            let src_cortical_id = &src_area.cortical_id;
            let src_cortical_id_str = src_cortical_id.to_string(); // For logging
            let synapses_created = {
                let manager_arc = self.connectome_manager.clone();
                let mut manager = manager_arc.write();
                if let Some(dstmap) = src_area.properties.get("cortical_mapping_dst") {
                    if let Some(area) = manager.get_cortical_area_mut(src_cortical_id) {
                        area.properties
                            .insert("cortical_mapping_dst".to_string(), dstmap.clone());
                    }
                }
                manager.apply_cortical_mapping(src_cortical_id)
            }; // Lock released immediately

            match synapses_created {
                Ok(count) => {
                    total_synapses_created += count as usize;
                    trace!(
                        target: "feagi-bdu",
                        "Created {} synapses for area {}",
                        count,
                        src_cortical_id_str
                    );
                }
                Err(e) => {
                    // Synapses for destinations applied before the error already exist
                    // but are not reported by the failing call, so nothing is added here.
                    warn!(target: "feagi-bdu", "  Mappings from {} were not fully applied: {}",
                        src_cortical_id_str, e);
                }
            }

            // Update progress
            let progress_pct = ((idx + 1) * 100 / total_areas.max(1)) as u8;
            self.update_progress(|p| {
                p.synapses_created = total_synapses_created;
                p.progress = progress_pct;
            });
        }

        // Deferral ends here; the rebuild below is the one that makes the index current.
        drop(bulk_guard);

        // CRITICAL: Rebuild the NPU synapse index so newly created synapses are visible to
        // queries (e.g. get_outgoing_synapses / synapse counts) and propagation.
        //
        // The mapping-application path skipped its per-rule rebuilds while the bulk guard was
        // held, so this single rebuild (synapse index and STDP mapping index) covers them all.
        let npu_arc = {
            let manager = self.connectome_manager.read();
            manager.get_npu().cloned()
        };
        if let Some(npu_arc) = npu_arc {
            let mut npu_lock = npu_arc
                .lock()
                .map_err(|e| BduError::Internal(format!("Failed to lock NPU: {}", e)))?;
            npu_lock.rebuild_synapse_index();

            // Refresh cached counts after index rebuild.
            let manager = self.connectome_manager.read();
            manager.update_cached_synapse_count();
        }

        // CRITICAL: Register memory areas with PlasticityExecutor after all mappings are created
        // This ensures memory areas have their complete upstream_cortical_areas lists populated.
        #[cfg(feature = "plasticity")]
        {
            use feagi_evolutionary::extract_memory_properties;
            use feagi_npu_plasticity::PlasticityExecutor;

            let manager = self.connectome_manager.read();
            if let Some(executor) = manager.get_plasticity_executor() {
                let mut registered_count = 0;

                // Iterate through all cortical areas and register memory areas
                for area_id in manager.get_cortical_area_ids() {
                    if let Some(area) = manager.get_cortical_area(area_id) {
                        if let Some(mem_props) = extract_memory_properties(&area.properties) {
                            let upstream_areas =
                                manager.get_episodic_memory_upstream_cortical_areas(area_id);

                            // Ensure FireLedger tracks upstream areas with at least the required temporal depth.
                            // Dense, burst-aligned tracking is required for correct memory pattern hashing.
                            if let Some(npu_arc) = manager.get_npu() {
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
                                            if let Err(e) = npu.configure_fire_ledger_window(
                                                upstream_idx,
                                                resolved,
                                            ) {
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

                            manager.sync_memory_associative_lif_params(area_id);
                            if let Ok(exec) = executor.lock() {
                                let lifecycle_config = crate::memory_lifecycle_config(&mem_props);

                                let mp_mode =
                                    match crate::memory_mp_mode(&area.properties, &mem_props) {
                                        Ok(mode) => mode,
                                        Err(e) => {
                                            error!(
                                                target: "feagi-bdu",
                                                "Memory area {} not registered: {}",
                                                area_id.as_base_64(),
                                                e
                                            );
                                            continue;
                                        }
                                    };
                                exec.register_memory_area(
                                    area.cortical_idx,
                                    area_id.as_base_64(),
                                    mem_props.temporal_depth,
                                    upstream_areas.clone(),
                                    Some(lifecycle_config),
                                    mp_mode,
                                );
                                manager.configure_memory_scan_on_executor(&*exec, area_id);

                                registered_count += 1;
                            }
                        }
                    }
                }
                let _ = registered_count; // count retained for future metrics if needed
            }
        }

        // Mapping rules reach the manager only inside the loop above, so the eligibility of
        // reward-trained classifiers (derived from the circuit's answer delay) can only be
        // recomputed now. The earlier pass in corticogenesis finds no rules and skips.
        self.connectome_manager
            .write()
            .refresh_classifier_reward_eligibility();

        // Verify against genome stats
        if expected_synapses > 0 {
            let diff = (total_synapses_created as i64 - expected_synapses as i64).abs();
            let diff_pct = (diff as f64 / expected_synapses.max(1) as f64) * 100.0;

            if diff_pct > 10.0 {
                warn!(target: "feagi-bdu",
                    "Synapse count variance: created {} but genome stats expected {} ({:.1}% difference)",
                    total_synapses_created, expected_synapses, diff_pct
                );
            } else {
                info!(target: "feagi-bdu",
                    "Synapse count matches genome stats within {:.1}% ({} vs {})",
                    diff_pct, total_synapses_created, expected_synapses
                );
            }
        }

        self.update_stage(DevelopmentStage::Synaptogenesis, 100);
        info!(target: "feagi-bdu","  ✅ Synaptogenesis complete: {} synapses created", total_synapses_created);

        Ok(())
    }

    /// Rebuild memory twins with the same job list the connectome import rebind uses
    /// (`ConnectomeManager::rebuild_memory_twin_mappings`), so a genome load and an import of
    /// its export hold the same areas. That includes creating the twin of an episodic
    /// upstream-to-memory pair that has no saved twin. Errors propagate under one policy.
    fn rebuild_memory_twin_mappings(&mut self) -> BduResult<()> {
        let restored = self
            .connectome_manager
            .write()
            .rebuild_memory_twin_mappings()?;
        info!(
            target: "feagi-bdu",
            "Rebuilt {} memory twin mapping(s) from genome",
            restored
        );
        Ok(())
    }
}

/// Estimate synapse count for an area (fallback when NPU not connected)
///
/// This is only used when NPU is not available for actual synapse creation.
fn estimate_synapses_for_area(
    src_area: &CorticalArea,
    genome: &feagi_evolutionary::RuntimeGenome,
) -> usize {
    let dstmap = match src_area.properties.get("cortical_mapping_dst") {
        Some(serde_json::Value::Object(map)) => map,
        _ => return 0,
    };

    let mut total = 0;

    for (dst_id, rules) in dstmap {
        // Convert string dst_id to CorticalID for lookup
        let dst_cortical_id = match feagi_evolutionary::string_to_cortical_id(dst_id) {
            Ok(id) => id,
            Err(_) => continue,
        };
        let dst_area = match genome.cortical_areas.get(&dst_cortical_id) {
            Some(area) => area,
            None => continue,
        };

        let rules_array = match rules.as_array() {
            Some(arr) => arr,
            None => continue,
        };

        for rule in rules_array {
            let morphology_id = rule
                .get("morphology_id")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let scalar = rule
                .get("morphology_scalar")
                .and_then(|v| v.as_i64())
                .unwrap_or(1) as usize;

            // Simplified estimation
            let src_per_voxel = src_area
                .properties
                .get("neurons_per_voxel")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as usize;
            let dst_per_voxel = dst_area
                .properties
                .get("neurons_per_voxel")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as usize;

            let src_voxels =
                src_area.dimensions.width * src_area.dimensions.height * src_area.dimensions.depth;
            let dst_voxels =
                dst_area.dimensions.width * dst_area.dimensions.height * dst_area.dimensions.depth;

            let src_neurons = src_voxels as usize * src_per_voxel;
            let dst_neurons = dst_voxels as usize * dst_per_voxel as usize;

            // Basic estimation by morphology type
            let count = match morphology_id {
                "block_to_block" => src_neurons * dst_per_voxel * scalar,
                "projector" | "transpose_xy" | "transpose_yz" | "transpose_xz"
                | "centered_projector" => src_neurons * dst_neurons * scalar,
                _ if morphology_id.contains("lateral") => src_neurons * scalar,
                _ => (src_neurons * scalar).min(src_neurons * dst_neurons / 10),
            };

            total += count;
        }
    }

    total
}

impl Neuroembryogenesis {
    /// Calculate position for autogen region based on root region's bounding box
    fn calculate_autogen_region_position(
        root_area_ids: &[CorticalID],
        genome: &feagi_evolutionary::RuntimeGenome,
    ) -> [i32; 3] {
        if root_area_ids.is_empty() {
            return [100, 0, 0];
        }

        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        let mut min_z = i32::MAX;
        let mut max_z = i32::MIN;

        for cortical_id in root_area_ids {
            if let Some(area) = genome.cortical_areas.get(cortical_id) {
                let pos: (i32, i32, i32) = area.position.into();
                let dims = (
                    area.dimensions.width as i32,
                    area.dimensions.height as i32,
                    area.dimensions.depth as i32,
                );

                min_x = min_x.min(pos.0);
                max_x = max_x.max(pos.0 + dims.0);
                min_y = min_y.min(pos.1);
                max_y = max_y.max(pos.1 + dims.1);
                min_z = min_z.min(pos.2);
                max_z = max_z.max(pos.2 + dims.2);
            }
        }

        let bbox_width = (max_x - min_x).max(1);
        let padding = (bbox_width / 5).max(50);
        let autogen_x = max_x + padding;
        let autogen_y = (min_y + max_y) / 2;
        let autogen_z = (min_z + max_z) / 2;

        info!(target: "feagi-bdu",
              "  📐 Autogen position: ({}, {}, {}) [padding: {}]",
              autogen_x, autogen_y, autogen_z, padding);

        [autogen_x, autogen_y, autogen_z]
    }

    /// Analyze region inputs/outputs based on cortical connections
    ///
    /// Following Python's _auto_assign_region_io() logic:
    /// - OUTPUT: Any area in the region that connects to an area OUTSIDE the region
    /// - INPUT: Any area in the region that receives connection from OUTSIDE the region
    fn analyze_region_io(
        region_area_ids: &[feagi_structures::genomic::cortical_area::CorticalID],
        all_cortical_areas: &std::collections::HashMap<CorticalID, CorticalArea>,
    ) -> (Vec<String>, Vec<String>) {
        let area_set: std::collections::HashSet<_> = region_area_ids.iter().cloned().collect();
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();

        // Helper to extract destination area IDs from cortical_mapping_dst (as strings)
        let extract_destinations = |area: &CorticalArea| -> Vec<String> {
            area.properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default()
        };

        // Find OUTPUTS: areas in region that connect to areas OUTSIDE region
        for area_id in region_area_ids {
            if let Some(area) = all_cortical_areas.get(area_id) {
                let destinations = extract_destinations(area);
                // Convert destination strings to CorticalID for comparison
                let external_destinations: Vec<_> = destinations
                    .iter()
                    .filter_map(|dest| feagi_evolutionary::string_to_cortical_id(dest).ok())
                    .filter(|dest_id| !area_set.contains(dest_id))
                    .collect();

                if !external_destinations.is_empty() {
                    outputs.push(area_id.as_base_64());
                }
            }
        }

        // Find INPUTS: areas in region receiving connections from OUTSIDE region
        for (source_area_id, source_area) in all_cortical_areas.iter() {
            // Skip areas that are inside the region
            if area_set.contains(source_area_id) {
                continue;
            }

            let destinations = extract_destinations(source_area);
            for dest_str in destinations {
                if let Ok(dest_id) = feagi_evolutionary::string_to_cortical_id(&dest_str) {
                    if area_set.contains(&dest_id) {
                        let dest_string = dest_id.as_base_64();
                        if !inputs.contains(&dest_string) {
                            inputs.push(dest_string);
                        }
                    }
                }
            }
        }

        (inputs, outputs)
    }

    /// Update development stage
    fn update_stage(&self, stage: DevelopmentStage, progress: u8) {
        let mut p = self.progress.write();
        p.stage = stage;
        p.progress = progress;
        p.duration_ms = self.start_time.elapsed().as_millis() as u64;
    }

    /// Update progress with a closure
    fn update_progress<F>(&self, f: F)
    where
        F: FnOnce(&mut DevelopmentProgress),
    {
        let mut p = self.progress.write();
        f(&mut p);
        p.duration_ms = self.start_time.elapsed().as_millis() as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_evolutionary::create_genome_with_core_morphologies;
    use feagi_structures::genomic::cortical_area::CorticalAreaDimensions;

    #[test]
    fn test_neuroembryogenesis_creation() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let manager = ConnectomeManager::instance();
        let neuro = Neuroembryogenesis::new(manager);

        let progress = neuro.get_progress();
        assert_eq!(progress.stage, DevelopmentStage::Initialization);
        assert_eq!(progress.progress, 0);
    }

    #[test]
    fn autogen_subregion_display_name_uses_title_when_meaningful() {
        assert_eq!(
            autogen_subregion_display_name("My Shared Circuit"),
            "My Shared Circuit"
        );
    }

    #[test]
    fn autogen_subregion_display_name_falls_back_for_untitled() {
        assert_eq!(
            autogen_subregion_display_name("Untitled"),
            "Autogen Circuit"
        );
        assert_eq!(
            autogen_subregion_display_name("untitled"),
            "Autogen Circuit"
        );
    }

    #[test]
    fn autogen_subregion_display_name_falls_back_for_blank() {
        assert_eq!(autogen_subregion_display_name(""), "Autogen Circuit");
        assert_eq!(autogen_subregion_display_name("   "), "Autogen Circuit");
    }

    #[test]
    fn order_regions_puts_parent_before_grandchild_even_when_child_is_listed_first() {
        let root = "root".to_string();
        let parent = "look-for-people".to_string();
        let grandchild = "wave".to_string();
        let sibling = "look-for-ball".to_string();

        // HashMap-unlucky listing: grandchild before its parent.
        let remaining = vec![grandchild.clone(), sibling.clone(), parent.clone()];
        let mut parent_map = std::collections::HashMap::new();
        parent_map.insert(parent.clone(), root.clone());
        parent_map.insert(grandchild.clone(), parent.clone());
        parent_map.insert(sibling.clone(), root);

        let ordered = order_regions_parent_before_child(&remaining, &parent_map);
        let parent_idx = ordered.iter().position(|id| id == &parent).unwrap();
        let grandchild_idx = ordered.iter().position(|id| id == &grandchild).unwrap();

        assert_eq!(ordered.len(), 3);
        assert!(
            parent_idx < grandchild_idx,
            "parent must precede grandchild, got {:?}",
            ordered
        );
    }

    #[test]
    fn order_regions_keeps_flat_children_when_parent_is_already_inserted() {
        let remaining = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let mut parent_map = std::collections::HashMap::new();
        parent_map.insert("a".to_string(), "root".to_string());
        parent_map.insert("b".to_string(), "root".to_string());
        parent_map.insert("c".to_string(), "root".to_string());

        let ordered = order_regions_parent_before_child(&remaining, &parent_map);
        let mut sorted = ordered.clone();
        sorted.sort();
        assert_eq!(sorted, remaining);
    }

    #[test]
    fn order_regions_appends_cycle_members_after_acyclic_prefix() {
        let remaining = vec!["a".to_string(), "b".to_string(), "ok".to_string()];
        let mut parent_map = std::collections::HashMap::new();
        parent_map.insert("a".to_string(), "b".to_string());
        parent_map.insert("b".to_string(), "a".to_string());
        parent_map.insert("ok".to_string(), "root".to_string());

        let ordered = order_regions_parent_before_child(&remaining, &parent_map);
        assert_eq!(ordered.first().map(String::as_str), Some("ok"));
        assert_eq!(ordered.len(), 3);
        assert!(ordered.contains(&"a".to_string()));
        assert!(ordered.contains(&"b".to_string()));
    }

    #[test]
    fn test_development_from_minimal_genome() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ConnectomeManager::reset_for_testing(); // Ensure clean state
        let manager = ConnectomeManager::instance();
        {
            let runtime = feagi_npu_runtime::StdRuntime;
            let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
            let npu_result =
                feagi_npu_burst_engine::RustNPU::new(runtime, backend, 1_000_000, 10_000_000, 10)
                    .expect("Failed to create NPU");
            let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
                feagi_npu_burst_engine::DynamicNPU::F32(npu_result),
                "minimal-genome-test-npu",
            ));
            manager.write().set_npu(npu);
        }
        let mut neuro = Neuroembryogenesis::new(manager.clone());

        // Create a minimal genome with one cortical area
        let mut genome = create_genome_with_core_morphologies(
            "test_genome".to_string(),
            "Test Genome".to_string(),
        );

        let cortical_id = CorticalID::try_from_bytes(b"cst_neur").unwrap(); // Use valid custom cortical ID
        let cortical_type = cortical_id
            .as_cortical_type()
            .expect("Failed to get cortical type");
        let area = CorticalArea::new(
            cortical_id,
            0,
            "Test Area".to_string(),
            CorticalAreaDimensions::new(10, 10, 10).unwrap(),
            (0, 0, 0).into(),
            cortical_type,
        )
        .expect("Failed to create cortical area");
        genome.cortical_areas.insert(cortical_id, area);

        // Run neuroembryogenesis
        let result = neuro.develop_from_genome(&genome);
        assert!(result.is_ok(), "Development failed: {:?}", result);

        // Check progress
        let progress = neuro.get_progress();
        assert_eq!(progress.stage, DevelopmentStage::Completed);
        assert_eq!(progress.progress, 100);
        assert_eq!(progress.cortical_areas_created, 1);

        // Do not assert on ConnectomeManager::instance() contents here: other tests run in parallel
        // and share the same singleton; the progress fields above already reflect this run's outcome.

        println!("✅ Development completed in {}ms", progress.duration_ms);
    }

    /// Core area `n` must own neuron `n` on every load, however the genome map iterates.
    #[test]
    fn core_neuron_ids_equal_area_index_on_every_load() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_structures::genomic::cortical_area::{
            CoreCorticalType, CorticalAreaType, CustomCorticalType,
        };

        let core = [
            CoreCorticalType::Death,
            CoreCorticalType::Power,
            CoreCorticalType::Fatigue,
            CoreCorticalType::Pain,
            CoreCorticalType::Pleasure,
            CoreCorticalType::Fear,
            CoreCorticalType::Hope,
        ];
        for load in 0..12 {
            let runtime = feagi_npu_runtime::StdRuntime;
            let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
            let npu = feagi_npu_burst_engine::RustNPU::new(runtime, backend, 100_000, 100_000, 10)
                .expect("Failed to create NPU");
            let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
                feagi_npu_burst_engine::DynamicNPU::F32(npu),
                "core-order-test-npu",
            ));
            let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
                npu.clone(),
            )));
            let mut neuro = Neuroembryogenesis::new(manager.clone());
            let mut genome = create_genome_with_core_morphologies(
                "core_order".to_string(),
                "Core Order".to_string(),
            );
            for kind in core {
                let id = kind.to_cortical_id();
                let area = CorticalArea::new(
                    id,
                    0,
                    format!("core-{id}"),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (0, 0, 0).into(),
                    CorticalAreaType::Core(kind),
                )
                .unwrap();
                genome.cortical_areas.insert(id, area);
            }
            for n in 0..24u8 {
                let id = CorticalID::try_from_bytes(&[
                    b'c',
                    b'o',
                    b'r',
                    b'd',
                    b'0',
                    b'0',
                    b'0' + n / 10,
                    b'0' + n % 10,
                ])
                .unwrap();
                let area = CorticalArea::new(
                    id,
                    0,
                    format!("other-{n}"),
                    CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                    (n as i32, 0, 0).into(),
                    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
                )
                .unwrap();
                genome.cortical_areas.insert(id, area);
            }
            neuro
                .develop_from_genome(&genome)
                .expect("development must succeed");

            let npu = npu.lock().unwrap();
            for index in 0..7u32 {
                assert_eq!(
                    npu.get_neurons_in_cortical_area(index),
                    vec![index],
                    "load {load}: core area {index} must own neuron {index}"
                );
            }
        }
    }

    /// Other areas get the same indices on every load.
    #[test]
    fn registration_order_is_deterministic() {
        use feagi_structures::genomic::cortical_area::{CorticalAreaType, CustomCorticalType};

        let mut genome = create_genome_with_core_morphologies("o".to_string(), "o".to_string());
        for n in 0..16u8 {
            let id = CorticalID::try_from_bytes(&[
                b'o',
                b'r',
                b'd',
                b'0',
                b'0',
                b'0',
                b'0' + n / 10,
                b'0' + n % 10,
            ])
            .unwrap();
            let area = CorticalArea::new(
                id,
                0,
                format!("a{n}"),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            genome.cortical_areas.insert(id, area);
        }
        let expected: Vec<String> = ordered_genome_areas(&genome)
            .iter()
            .map(|(id, _)| id.as_base_64())
            .collect();
        let mut sorted = expected.clone();
        sorted.sort();
        assert_eq!(expected, sorted, "unindexed areas register by id");
    }

    /// Loading a genome creates the twin of an episodic upstream-to-memory pair that has no
    /// saved twin, so the rebind after an import of its export has nothing left to add.
    #[test]
    fn genome_load_creates_missing_twins_like_the_import_rebind() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, CustomCorticalType, MemoryCorticalType,
        };

        let runtime = feagi_npu_runtime::StdRuntime;
        let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
        let npu = feagi_npu_burst_engine::RustNPU::new(runtime, backend, 100_000, 100_000, 10)
            .expect("Failed to create NPU");
        let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "twin-load-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu,
        )));
        let mut neuro = Neuroembryogenesis::new(manager.clone());
        let mut genome =
            create_genome_with_core_morphologies("twin_load".to_string(), "Twin Load".to_string());
        let upstream_id = CorticalID::try_from_bytes(b"cupa0021").unwrap();
        let memory_id = CorticalID::try_from_bytes(b"mmem0021").unwrap();
        let mut upstream = CorticalArea::new(
            upstream_id,
            0,
            "upstream".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        upstream.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ memory_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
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
        memory
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        genome.cortical_areas.insert(upstream_id, upstream);
        genome.cortical_areas.insert(memory_id, memory);

        neuro
            .develop_from_genome(&genome)
            .expect("development must succeed");

        let area_count = || manager.read().get_cortical_area_ids().len();
        let after_load = area_count();
        let twin_id = {
            let guard = manager.read();
            guard
                .get_cortical_area(&memory_id)
                .and_then(|area| area.properties.get("memory_twin_areas"))
                .and_then(|value| value.get(upstream_id.as_base_64()))
                .and_then(|value| value.as_str())
                .and_then(|twin| CorticalID::try_from_base_64(twin).ok())
                .expect("load must index the twin it created")
        };
        assert!(manager.read().has_cortical_area(&twin_id));
        manager
            .write()
            .rebuild_memory_twin_mappings()
            .expect("the import rebind must succeed");
        assert_eq!(
            area_count(),
            after_load,
            "the rebind adds no area after a load"
        );
    }

    /// Loads a genome whose explicit root region holds the given stray placement, then
    /// returns the manager and the ids (upstream, memory).
    fn develop_genome_with_strays(
        place_in_root: bool,
        place_in_circuit: bool,
    ) -> (Arc<RwLock<ConnectomeManager>>, CorticalID, CorticalID) {
        use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, CustomCorticalType, MemoryCorticalType,
        };
        let runtime = feagi_npu_runtime::StdRuntime;
        let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
        let npu = feagi_npu_burst_engine::RustNPU::new(runtime, backend, 100_000, 100_000, 10)
            .expect("Failed to create NPU");
        let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "stray-load-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu,
        )));
        let mut neuro = Neuroembryogenesis::new(manager.clone());
        let mut genome =
            create_genome_with_core_morphologies("stray_load".to_string(), "Stray".to_string());
        let upstream_id = CorticalID::try_from_bytes(b"cupa0031").unwrap();
        let memory_id = CorticalID::try_from_bytes(b"mmem0031").unwrap();
        let mut upstream = CorticalArea::new(
            upstream_id,
            0,
            "upstream".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        upstream.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ memory_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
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
        memory
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        genome.cortical_areas.insert(upstream_id, upstream);
        genome.cortical_areas.insert(memory_id, memory);

        let mut root = BrainRegion::new(
            RegionID::new(),
            ROOT_BRAIN_REGION_NAME.to_string(),
            RegionType::Undefined,
        )
        .unwrap();
        if place_in_root {
            root = root.with_areas([upstream_id, memory_id]);
        }
        let root_key = root.region_id.to_string();
        genome.brain_regions.insert(root_key.clone(), root);
        if place_in_circuit {
            let mut circuit = BrainRegion::new(
                RegionID::new(),
                "circuit".to_string(),
                RegionType::Undefined,
            )
            .unwrap()
            .with_areas([upstream_id, memory_id]);
            circuit.add_property("parent_region_id".to_string(), serde_json::json!(root_key));
            genome
                .brain_regions
                .insert(circuit.region_id.to_string(), circuit);
        }
        neuro
            .develop_from_genome(&genome)
            .expect("load must repair strays instead of failing");
        (manager, upstream_id, memory_id)
    }

    fn recovered_region_ids(manager: &Arc<RwLock<ConnectomeManager>>) -> Vec<String> {
        let guard = manager.read();
        guard
            .get_brain_region_ids()
            .into_iter()
            .filter(|id| {
                guard.get_brain_region(id).is_some_and(|r| {
                    r.name == crate::connectome_manager::RECOVERED_AREAS_REGION_NAME
                })
            })
            .cloned()
            .collect()
    }

    fn assert_stray_load_repaired(
        manager: &Arc<RwLock<ConnectomeManager>>,
        upstream_id: CorticalID,
        memory_id: CorticalID,
    ) {
        let recovered = recovered_region_ids(manager);
        assert_eq!(recovered.len(), 1);
        let guard = manager.read();
        let root_id = guard.get_root_region_id().unwrap();
        let region = guard.get_brain_region(&recovered[0]).unwrap();
        assert!(region.contains_area(&upstream_id) && region.contains_area(&memory_id));
        let root = guard.get_brain_region(&root_id).unwrap();
        assert!(!root.contains_area(&upstream_id) && !root.contains_area(&memory_id));
        let twin_id = guard
            .get_cortical_area(&memory_id)
            .and_then(|area| area.properties.get("memory_twin_areas"))
            .and_then(|value| value.get(upstream_id.as_base_64()))
            .and_then(|value| value.as_str())
            .and_then(|twin| CorticalID::try_from_base_64(twin).ok())
            .expect("twin must be created");
        let twin_region = guard.get_parent_region_id_for_area(&twin_id).unwrap();
        assert_ne!(twin_region, root_id, "twin must not sit in root");
    }

    #[test]
    fn genome_load_moves_custom_and_memory_areas_out_of_root() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (manager, up, mem) = develop_genome_with_strays(true, false);
        assert_stray_load_repaired(&manager, up, mem);
    }

    #[test]
    fn genome_load_places_custom_and_memory_areas_without_a_region() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (manager, up, mem) = develop_genome_with_strays(false, false);
        assert_stray_load_repaired(&manager, up, mem);
    }

    #[test]
    fn genome_load_of_clean_regions_creates_no_recovered_areas_region() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (manager, _, _) = develop_genome_with_strays(false, true);
        assert!(recovered_region_ids(&manager).is_empty());
    }

    /// A genome with a saved memory twin must register the twin's replay route with the NPU on
    /// load, without adding or regenerating anything: replay to twins is off without the route.
    #[test]
    fn genome_load_registers_saved_twin_route_with_npu() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, CustomCorticalType, MemoryCorticalType,
        };

        let runtime = feagi_npu_runtime::StdRuntime;
        let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
        let npu = feagi_npu_burst_engine::RustNPU::new(runtime, backend, 100_000, 100_000, 10)
            .expect("Failed to create NPU");
        let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "saved-twin-load-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        let mut neuro = Neuroembryogenesis::new(manager.clone());
        let mut genome = create_genome_with_core_morphologies(
            "saved_twin".to_string(),
            "Saved Twin".to_string(),
        );
        let upstream_id = CorticalID::try_from_bytes(b"cupa0031").unwrap();
        let memory_id = CorticalID::try_from_bytes(b"mmem0031").unwrap();
        // Not the hash-derived twin id, as in a genome saved by an older build.
        let twin_id = CorticalID::try_from_bytes(b"ctwin031").unwrap();
        let lif = |id: CorticalID, name: &str| {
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
        let mut upstream = lif(upstream_id, "upstream");
        upstream.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ memory_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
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
        memory
            .properties
            .insert("is_mem_type".to_string(), serde_json::json!(true));
        memory.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ twin_id.as_base_64(): [{ "morphology_id": "episodic_memory" }] }),
        );
        let mut twin = lif(twin_id, "upstream_twin");
        twin.properties.insert(
            "memory_twin_of".to_string(),
            serde_json::json!(upstream_id.as_base_64()),
        );
        genome.cortical_areas.insert(upstream_id, upstream);
        genome.cortical_areas.insert(memory_id, memory);
        genome.cortical_areas.insert(twin_id, twin);

        neuro
            .develop_from_genome(&genome)
            .expect("development must succeed");

        let (mem_idx, up_idx, twin_idx, area_count) = {
            let guard = manager.read();
            assert!(guard.has_cortical_area(&twin_id), "the saved twin is kept");
            (
                guard.get_cortical_idx(&memory_id).unwrap(),
                guard.get_cortical_idx(&upstream_id).unwrap(),
                guard.get_cortical_idx(&twin_id).unwrap(),
                guard.get_cortical_area_ids().len(),
            )
        };
        let route = npu
            .lock()
            .unwrap()
            .get_memory_twin_mapping(mem_idx, up_idx)
            .map(|(idx, _)| idx);
        assert_eq!(
            route,
            Some(twin_idx),
            "load must register the saved twin route"
        );
        assert_eq!(
            area_count, 3,
            "the saved twin is reused, no second twin is created"
        );
    }

    /// Genome load must refresh a reward-trained classifier's stored eligibility: the mapping
    /// rules only exist once synaptogenesis has run.
    #[test]
    fn genome_load_refreshes_classifier_reward_eligibility() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use feagi_structures::genomic::classifiers::Classifier;
        use feagi_structures::genomic::cortical_area::{CorticalAreaType, MemoryCorticalType};

        let runtime = feagi_npu_runtime::StdRuntime;
        let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
        let npu = feagi_npu_burst_engine::RustNPU::new(runtime, backend, 100_000, 100_000, 10)
            .expect("Failed to create NPU");
        let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "eligibility-load-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        let mut neuro = Neuroembryogenesis::new(manager.clone());

        let mut genome = create_genome_with_core_morphologies(
            "elig_genome".to_string(),
            "Elig Genome".to_string(),
        );
        let memory_area = |bytes: &[u8; 8], name: &str| {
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
        };
        let mut sample = memory_area(b"melgsmp1", "sample");
        let class_mem = memory_area(b"melgcls1", "class");
        let (sample_id, class_id) = (sample.cortical_id, class_mem.cortical_id);
        sample.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ class_id.as_base_64(): [{
                "morphology_id": "associative_memory",
                "plasticity_flag": true,
                "plasticity_mode": "rstdp",
                "modulators": [],
                "eligibility_decay_bursts": 4,
                "plasticity_constant": 1,
                "ltp_multiplier": 1,
                "ltd_multiplier": 1,
                "plasticity_window": 4
            }]}),
        );
        genome.cortical_areas.insert(sample_id, sample);
        genome.cortical_areas.insert(class_id, class_mem);
        genome.classifiers.insert(
            "clf-elig".to_string(),
            Classifier {
                classifier_id: "clf-elig".to_string(),
                name: "elig".to_string(),
                parent_region_id: "root".to_string(),
                coordinates_3d: [0, 0, 0],
                sample_area_ids: Vec::new(),
                class_bindings: Vec::new(),
                sample_memory_id: sample_id.as_base_64(),
                class_memory_id: class_id.as_base_64(),
                error_area_id: "err".to_string(),
                reward_training: true,
                answer_feedback_area_id: None,
                correct_area_id: String::new(),
                reward_modulator_ids: Vec::new(),
                answer_latency_bursts: 0,
                learn_area_id: None,
                confidence_area_id: None,
                properties: std::collections::HashMap::new(),
            },
        );

        neuro.develop_from_genome(&genome).expect("load failed");

        let guard = manager.read();
        let stored = guard.get_mapping_rules(&sample_id, &class_id).unwrap()[0]
            ["eligibility_decay_bursts"]
            .as_u64()
            .unwrap();
        // Default circuit answer delay 3 gives eligibility 5.
        assert_eq!(stored, 5, "stored rule must follow the circuit on load");
        let params = npu.lock().unwrap().stdp_mapping_params(
            guard.get_cortical_area(&sample_id).unwrap().cortical_idx,
            guard.get_cortical_area(&class_id).unwrap().cortical_idx,
        );
        if let Some(params) = params {
            assert_eq!(params.eligibility_decay_bursts, 5);
        }
    }

    // ----------------------------------------------------------------------------------
    // Bulk synapse build: deferred index rebuilds during a full load
    // ----------------------------------------------------------------------------------

    /// Morphology kinds the neutral bulk genome cycles through (all produce synapses).
    const BULK_KINDS: [&str; 6] = [
        "projector",
        "block_to_block",
        "centered_projector",
        "transpose_xy",
        "last_to_first",
        "first_to_last",
    ];

    /// Result of one full load of the neutral bulk genome.
    struct BulkLoad {
        /// Wall time of the synaptogenesis stage alone.
        synaptogenesis: std::time::Duration,
        /// Index rebuilds in the mapping-application path, plus the stage's own final one.
        index_rebuilds: usize,
        total_synapses: usize,
        /// (src area idx, dst area idx) -> outgoing synapse count, from the index queries.
        per_pair: std::collections::BTreeMap<(u32, u32), usize>,
        /// Sorted outgoing synapses (target, weight bits, psp bits, type) per neuron.
        outgoing: std::collections::BTreeMap<u32, Vec<(u32, u32, u32, u8)>>,
        /// Registered plastic mapping parameters, by (src idx, dst idx).
        stdp_registered: Vec<(u32, u32)>,
    }

    /// Neutral multi-area genome: `areas` plain areas (`side` x `side` x `depth` voxels),
    /// each mapped to the next `fanout` areas with one rule (every fifth pair gets a second
    /// rule of another kind), plus a memory area with an upstream twin source and a plastic
    /// associative pair of memory areas. Returns the genome and its rule count.
    fn bulk_load_genome(
        areas: usize,
        fanout: usize,
        side: u32,
        depth: u32,
    ) -> (RuntimeGenome, usize) {
        use feagi_structures::genomic::cortical_area::{
            CorticalAreaType, CustomCorticalType, MemoryCorticalType,
        };
        let mut genome =
            create_genome_with_core_morphologies("bulk_load".to_string(), "Bulk Load".to_string());
        let id_of = |i: usize| {
            let bytes: [u8; 8] = format!("cn{:06}", i)
                .into_bytes()
                .try_into()
                .expect("8-byte id");
            CorticalID::try_from_bytes(&bytes).expect("valid id")
        };
        let mut rules_total = 0usize;
        let mut pair_counter = 0usize;
        for i in 0..areas {
            let mut area = CorticalArea::new(
                id_of(i),
                0,
                format!("area-{i}"),
                CorticalAreaDimensions::new(side, side, depth).unwrap(),
                (i as i32, 0, 0).into(),
                CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
            )
            .unwrap();
            let mut dst_map = serde_json::Map::new();
            for t in 0..fanout {
                let j = (i + 1 + t) % areas;
                if j == i {
                    continue;
                }
                let kind = BULK_KINDS[pair_counter % BULK_KINDS.len()];
                let rule = |kind: &str| {
                    serde_json::json!({
                        "morphology_id": kind,
                        "morphology_scalar": 1,
                        "postSynapticCurrent_multiplier": 1,
                        "synapse_attractivity": 100
                    })
                };
                let mut rules = vec![rule(kind)];
                // `is_multiple_of` needs Rust 1.87. Workspace MSRV is 1.75.
                #[allow(clippy::manual_is_multiple_of)]
                if pair_counter % 5 == 0 {
                    rules.push(rule(BULK_KINDS[(pair_counter + 1) % BULK_KINDS.len()]));
                }
                rules_total += rules.len();
                dst_map.insert(id_of(j).as_base_64(), serde_json::Value::Array(rules));
                pair_counter += 1;
            }
            area.properties.insert(
                "cortical_mapping_dst".to_string(),
                serde_json::Value::Object(dst_map),
            );
            genome.cortical_areas.insert(id_of(i), area);
        }

        // Memory area fed by an upstream area (episodic encode, twin created on load).
        let memory_area = |bytes: &[u8; 8], name: &str| {
            let mut area = CorticalArea::new(
                CorticalID::try_from_bytes(bytes).unwrap(),
                0,
                name.to_string(),
                CorticalAreaDimensions::new(1, 1, 1).unwrap(),
                (0, 1, 0).into(),
                CorticalAreaType::Memory(MemoryCorticalType::Memory),
            )
            .unwrap();
            area.properties
                .insert("is_mem_type".to_string(), serde_json::json!(true));
            area
        };
        let mem = memory_area(b"mbulk001", "memory");
        let mem_id = mem.cortical_id;
        genome
            .cortical_areas
            .get_mut(&id_of(0))
            .unwrap()
            .properties
            .get_mut("cortical_mapping_dst")
            .and_then(|v| v.as_object_mut())
            .unwrap()
            .insert(
                mem_id.as_base_64(),
                serde_json::json!([{ "morphology_id": "episodic_memory" }]),
            );
        rules_total += 1;
        genome.cortical_areas.insert(mem_id, mem);

        // One plastic associative mapping between two memory areas.
        let mut plastic_src = memory_area(b"mbulk002", "plastic-src");
        let plastic_dst = memory_area(b"mbulk003", "plastic-dst");
        let (psrc_id, pdst_id) = (plastic_src.cortical_id, plastic_dst.cortical_id);
        plastic_src.properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ pdst_id.as_base_64(): [{
                "morphology_id": "associative_memory",
                "plasticity_flag": true,
                "plasticity_mode": "rstdp",
                "modulators": [],
                "eligibility_decay_bursts": 4,
                "plasticity_constant": 1,
                "ltp_multiplier": 1,
                "ltd_multiplier": 1,
                "plasticity_window": 4
            }]}),
        );
        rules_total += 1;
        genome.cortical_areas.insert(psrc_id, plastic_src);
        genome.cortical_areas.insert(pdst_id, plastic_dst);
        (genome, rules_total)
    }

    /// Full load of `genome` into a fresh brain (stages 1-3, then a timed stage 4).
    /// `defer` false keeps the old behaviour: an index rebuild after every rule.
    fn bulk_load(genome: &RuntimeGenome, defer: bool, collect_detail: bool) -> BulkLoad {
        let runtime = feagi_npu_runtime::StdRuntime;
        let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
        let neuron_cap: usize = genome
            .cortical_areas
            .values()
            .map(|a| {
                let d = a.dimensions;
                (d.width as usize) * (d.height as usize) * (d.depth as usize)
            })
            .sum::<usize>()
            + 1024;
        let npu =
            feagi_npu_burst_engine::RustNPU::new(runtime, backend, neuron_cap * 2, 8_000_000, 10)
                .expect("Failed to create NPU");
        let npu = std::sync::Arc::new(feagi_npu_burst_engine::TracingMutex::new(
            feagi_npu_burst_engine::DynamicNPU::F32(npu),
            "bulk-load-test-npu",
        ));
        let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
            npu.clone(),
        )));
        manager
            .write()
            .set_bulk_synapse_build_disabled_for_test(!defer);
        let mut neuro = Neuroembryogenesis::new(manager.clone());
        neuro.corticogenesis(genome).expect("corticogenesis");
        neuro.voxelogenesis(genome).expect("voxelogenesis");
        neuro.neurogenesis(genome).expect("neurogenesis");

        let started = std::time::Instant::now();
        neuro.synaptogenesis(genome).expect("synaptogenesis");
        let synaptogenesis = started.elapsed();

        let guard = manager.read();
        let index_rebuilds = guard.mapping_index_rebuilds_for_test() + 1;
        let mut per_pair = std::collections::BTreeMap::new();
        let mut outgoing = std::collections::BTreeMap::new();
        let mut stdp_registered = Vec::new();
        let total_synapses = npu.lock().unwrap().get_synapse_count();
        if collect_detail {
            let idxs: Vec<u32> = genome
                .cortical_areas
                .keys()
                .filter_map(|id| guard.get_cortical_area(id).map(|a| a.cortical_idx))
                .collect();
            for &src_idx in &idxs {
                let neurons = npu.lock().unwrap().get_neurons_in_cortical_area(src_idx);
                for neuron in neurons {
                    let mut list: Vec<(u32, u32, u32, u8)> = guard
                        .get_outgoing_synapses(neuron as u64)
                        .into_iter()
                        .map(|(t, w, p, ty)| (t, w.to_bits(), p.to_bits(), ty))
                        .collect();
                    for (target, _, _, _) in &list {
                        if let Some(dst_idx) = npu.lock().unwrap().get_neuron_cortical_area(*target)
                        {
                            *per_pair.entry((src_idx, dst_idx)).or_insert(0usize) += 1;
                        }
                    }
                    list.sort();
                    if !list.is_empty() {
                        outgoing.insert(neuron, list);
                    }
                }
                for &dst_idx in &idxs {
                    if npu
                        .lock()
                        .unwrap()
                        .stdp_mapping_params(src_idx, dst_idx)
                        .is_some()
                    {
                        stdp_registered.push((src_idx, dst_idx));
                    }
                }
            }
        }
        BulkLoad {
            synaptogenesis,
            index_rebuilds,
            total_synapses,
            per_pair,
            outgoing,
            stdp_registered,
        }
    }

    /// A deferred full load must leave exactly the brain the per-rule rebuilds left: same
    /// synapse total, same per-pair counts, same outgoing-synapse query results for every
    /// neuron, same registered plastic mappings; with far fewer index rebuilds.
    #[test]
    fn deferred_index_rebuild_load_matches_per_rule_rebuild_load() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (genome, rules) = bulk_load_genome(12, 3, 4, 2);

        let eager = bulk_load(&genome, false, true);
        let deferred = bulk_load(&genome, true, true);

        println!(
            "rules={rules} synapses={} pairs_with_synapses={} plastic={} eager_rebuilds={} deferred_rebuilds={}",
            eager.total_synapses,
            eager.per_pair.len(),
            eager.stdp_registered.len(),
            eager.index_rebuilds,
            deferred.index_rebuilds
        );
        assert!(eager.total_synapses > 0, "the fixture must create synapses");
        assert!(
            !eager.outgoing.is_empty(),
            "index queries must return synapses"
        );
        assert!(
            !eager.stdp_registered.is_empty(),
            "the plastic mapping must register"
        );
        assert_eq!(deferred.total_synapses, eager.total_synapses);
        assert_eq!(deferred.per_pair, eager.per_pair);
        assert_eq!(deferred.outgoing, eager.outgoing);
        assert_eq!(deferred.stdp_registered, eager.stdp_registered);
        assert_eq!(deferred.index_rebuilds, 1, "only the end-of-stage rebuild");
        assert!(
            eager.index_rebuilds > 10,
            "the eager load rebuilds per rule (got {})",
            eager.index_rebuilds
        );
    }

    /// Timing, not a check: synaptogenesis wall time of a large synthetic brain with the
    /// per-rule index rebuilds on (old) and deferred (new). Run explicitly:
    /// `cargo test -p feagi-brain-development --release bulk_synaptogenesis_timing -- --ignored --nocapture`
    /// Size comes from BULK_TIMING_AREAS / _FANOUT / _SIDE / _DEPTH (defaults below).
    #[test]
    #[ignore]
    fn bulk_synaptogenesis_timing() {
        let _state_guard = crate::connectome_manager::tests::PREPARE_FOR_NEW_GENOME_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let env = |name: &str, default: usize| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let (genome, rules) = bulk_load_genome(
            env("BULK_TIMING_AREAS", 300),
            env("BULK_TIMING_FANOUT", 4),
            env("BULK_TIMING_SIDE", 32) as u32,
            env("BULK_TIMING_DEPTH", 2) as u32,
        );
        println!("areas={} rules={}", genome.cortical_areas.len(), rules);
        let deferred = bulk_load(&genome, true, false);
        println!(
            "DEFERRED ON : synaptogenesis {:.2}s, synapses {}, index rebuilds {}",
            deferred.synaptogenesis.as_secs_f64(),
            deferred.total_synapses,
            deferred.index_rebuilds
        );
        let eager = bulk_load(&genome, false, false);
        println!(
            "DEFERRED OFF: synaptogenesis {:.2}s, synapses {}, index rebuilds {}",
            eager.synaptogenesis.as_secs_f64(),
            eager.total_synapses,
            eager.index_rebuilds
        );
        assert_eq!(deferred.total_synapses, eager.total_synapses);
    }
}
