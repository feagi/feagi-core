// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Runtime abstraction traits for cross-platform neural processing
//!
//! This module defines the core traits that enable FEAGI to run on different platforms:
//! - Desktop/Server (Vec-based, dynamic allocation)
//! - Embedded (fixed arrays, no_std)
//! - GPU (CUDA VRAM, GPU memory)
//! - WASM (WebAssembly.Memory, typed arrays)
//!
//! ## Design Philosophy
//!
//! - **Storage Abstraction**: Separate "what" from "how" (types vs storage)
//! - **Zero-Cost**: Traits compile to direct calls (no runtime overhead)
//! - **Platform-Agnostic**: Same burst engine code works everywhere
//! - **Type-Safe**: Compile-time guarantees for platform compatibility

use crate::traits::error::Result;
use crate::traits::NeuralValue;

#[cfg(any(feature = "std", feature = "alloc"))]
extern crate alloc;

#[cfg(feature = "std")]
use std::vec::Vec;

#[cfg(all(not(feature = "std"), feature = "alloc"))]
use alloc::vec::Vec;

/// Runtime trait: Abstracts storage implementation and platform capabilities
///
/// This is the primary trait that platforms implement to provide neural storage.
/// Each runtime provides its own storage implementations (Vec, fixed arrays, GPU buffers).
///
/// # Example
///
/// ```ignore
/// // Desktop runtime with dynamic allocation
/// pub struct StdRuntime;
///
/// impl Runtime for StdRuntime {
///     type NeuronStorage<T: NeuralValue> = StdNeuronArray<T>;
///     type SynapseStorage = StdSynapseArray;
///
///     fn create_neuron_storage<T: NeuralValue>(&self, capacity: usize) -> Result<Self::NeuronStorage<T>> {
///         Ok(StdNeuronArray::new(capacity))
///     }
///
///     fn supports_parallel(&self) -> bool { true }
///     fn memory_limit(&self) -> Option<usize> { None }
/// }
/// ```
pub trait Runtime: Send + Sync {
    /// Neuron storage type (generic over value type T)
    type NeuronStorage<T>: NeuronStorage<Value = T>
    where
        T: NeuralValue;

    /// Synapse storage type
    type SynapseStorage: SynapseStorage;

    /// Create neuron storage with specified capacity
    fn create_neuron_storage<T: NeuralValue>(
        &self,
        capacity: usize,
    ) -> Result<Self::NeuronStorage<T>>;

    /// Create synapse storage with specified capacity
    fn create_synapse_storage(&self, capacity: usize) -> Result<Self::SynapseStorage>;

    /// Platform supports parallel processing (multi-threading, SIMD)
    fn supports_parallel(&self) -> bool;

    /// Platform supports SIMD vectorization
    fn supports_simd(&self) -> bool {
        true // Most platforms do
    }

    /// Platform memory limit (None = unlimited)
    fn memory_limit(&self) -> Option<usize>;

    /// Platform name for logging/debugging
    fn platform_name(&self) -> &'static str {
        "Generic Runtime"
    }
}

/// Neuron storage trait: Abstracts System-of-Arrays (SoA) for neurons
///
/// This trait provides access to neuron properties stored in a platform-specific way.
/// Implementations might use Vec (std), fixed arrays (embedded), or GPU buffers (CUDA).
///
/// # Design Notes
///
/// - Uses slice-based API for zero-copy access
/// - All properties return slices for efficient batch operations
/// - Mutations are explicit via `_mut()` methods
pub trait NeuronStorage: Send + Sync {
    /// Numeric type for membrane potentials (f32, INT8Value, etc.)
    type Value: NeuralValue;

    // === Neuron Properties (Read-Only) ===

    /// Membrane potentials slice
    fn membrane_potentials(&self) -> &[Self::Value];

    /// Fractional charge in `[0, 1)` kept beside each membrane byte.
    ///
    /// `f32` storage keeps this at 0 because the level already holds the full value.
    fn membrane_fractions(&self) -> &[f32];

    /// Burst index at which each neuron's membrane potential was last written.
    ///
    /// The stored membrane value is the charge *as of* this burst. The leak of the idle
    /// stretch since then is applied lazily: at burst `t` the effective charge is
    /// `V * (1 - leak) ^ (t - last_update_burst)`. Readers use the same rule without mutating.
    fn last_update_bursts(&self) -> &[u64];

    /// Firing thresholds slice (minimum MP to fire)
    fn thresholds(&self) -> &[Self::Value];

    /// Fractional part of each firing threshold, in `[0, 1)`.
    fn threshold_fractions(&self) -> &[f32];

    /// Firing threshold limits slice (maximum MP to fire, 0 = no limit)
    fn threshold_limits(&self) -> &[Self::Value];

    /// Leak coefficients slice (0.0-1.0)
    fn leak_coefficients(&self) -> &[f32];

    /// Constant leak slice: charge removed from the membrane each burst, independent of its level
    /// (same units as threshold and PSP); never drives the membrane below 0. 0 disables it.
    fn constant_leaks(&self) -> &[f32];

    /// Homeostat-driven leak current slice (charge per burst, >= 0), added to the constant leak
    /// in the LIF step. Its own slot: modulators and constant-leak edits never touch it, and it
    /// is not persisted (the homeostat restarts on import).
    fn homeostatic_leak_currents(&self) -> &[f32];

    /// Resting potentials slice
    fn resting_potentials(&self) -> &[Self::Value];

    /// Neuron types slice (0=excitatory, 1=inhibitory, etc.)
    fn neuron_types(&self) -> &[i32];

    /// Refractory periods slice (burst counts)
    fn refractory_periods(&self) -> &[u16];

    /// Refractory countdowns slice (current state)
    fn refractory_countdowns(&self) -> &[u16];

    /// Excitability factors slice (0.0-1.0)
    fn excitabilities(&self) -> &[f32];

    /// Consecutive fire counts slice
    fn consecutive_fire_counts(&self) -> &[u16];

    /// Consecutive fire limits slice (0 = unlimited)
    fn consecutive_fire_limits(&self) -> &[u16];

    /// Snooze periods slice (extended refractory)
    fn snooze_periods(&self) -> &[u16];

    /// Membrane potential charge accumulation flags
    fn mp_charge_accumulation(&self) -> &[bool];

    /// Cortical area IDs slice
    fn cortical_areas(&self) -> &[u32];

    /// 3D coordinates slice (flat array: [x0, y0, z0, x1, y1, z1, ...])
    fn coordinates(&self) -> &[u32];

    /// Valid neuron mask
    fn valid_mask(&self) -> &[bool];

    // === Neuron Properties (Mutable) ===

    /// Mutable membrane potentials slice
    fn membrane_potentials_mut(&mut self) -> &mut [Self::Value];

    /// Mutable membrane fractions slice
    fn membrane_fractions_mut(&mut self) -> &mut [f32];

    /// Mutable last-update burst indices (see [`NeuronStorage::last_update_bursts`])
    fn last_update_bursts_mut(&mut self) -> &mut [u64];

    /// Mutable firing thresholds slice
    fn thresholds_mut(&mut self) -> &mut [Self::Value];

    /// Mutable threshold fractions slice
    fn threshold_fractions_mut(&mut self) -> &mut [f32];

    /// Mutable firing threshold limits slice
    fn threshold_limits_mut(&mut self) -> &mut [Self::Value];

    /// Mutable leak coefficients slice
    fn leak_coefficients_mut(&mut self) -> &mut [f32];

    /// Mutable constant leak slice (see [`NeuronStorage::constant_leaks`])
    fn constant_leaks_mut(&mut self) -> &mut [f32];

    /// Mutable homeostatic leak current slice (see [`NeuronStorage::homeostatic_leak_currents`])
    fn homeostatic_leak_currents_mut(&mut self) -> &mut [f32];

    /// Mutable resting potentials slice
    fn resting_potentials_mut(&mut self) -> &mut [Self::Value];

    /// Mutable neuron types slice
    fn neuron_types_mut(&mut self) -> &mut [i32];

    /// Mutable refractory periods slice
    fn refractory_periods_mut(&mut self) -> &mut [u16];

    /// Mutable refractory countdowns slice
    fn refractory_countdowns_mut(&mut self) -> &mut [u16];

    /// Mutable excitability factors slice
    fn excitabilities_mut(&mut self) -> &mut [f32];

    /// Mutable consecutive fire counts slice
    fn consecutive_fire_counts_mut(&mut self) -> &mut [u16];

    /// Mutable consecutive fire limits slice
    fn consecutive_fire_limits_mut(&mut self) -> &mut [u16];

    /// Mutable snooze periods slice
    fn snooze_periods_mut(&mut self) -> &mut [u16];

    /// Mutable membrane potential charge accumulation flags
    fn mp_charge_accumulation_mut(&mut self) -> &mut [bool];

    /// Mutable valid mask
    fn valid_mask_mut(&mut self) -> &mut [bool];

    /// Drop cached coordinate and per-area neuron indexes for these cortical indices.
    ///
    /// Neuron deletion marks slots invalid. Leaving the caches in place makes later
    /// sensory injection resolve coordinates to neurons that no longer exist.
    fn invalidate_lookup_caches_for_areas(&mut self, _cortical_areas: &[u32]) {}

    // === Metadata ===

    /// Number of neurons currently stored
    fn count(&self) -> usize;

    /// Maximum capacity
    fn capacity(&self) -> usize;

    // === Neuron Creation ===

    /// Add a single neuron
    #[allow(clippy::too_many_arguments)] // Trait method - cannot refactor without breaking API
    fn add_neuron(
        &mut self,
        threshold: Self::Value,
        threshold_limit: Self::Value,
        leak: f32,
        constant_leak: f32,
        resting: Self::Value,
        neuron_type: i32,
        refractory_period: u16,
        excitability: f32,
        consecutive_fire_limit: u16,
        snooze_period: u16,
        mp_charge_accumulation: bool,
        cortical_area: u32,
        x: u32,
        y: u32,
        z: u32,
    ) -> Result<usize>;

    /// Batch add neurons (SIMD-optimized)
    ///
    /// Note: Return type uses Vec which requires either std or alloc feature.
    /// For no_std without alloc, implementations should use a fixed-size approach.
    #[allow(clippy::too_many_arguments)] // Trait method - cannot refactor without breaking API
    fn add_neurons_batch(
        &mut self,
        thresholds: &[Self::Value],
        threshold_limits: &[Self::Value],
        leak_coefficients: &[f32],
        constant_leaks: &[f32],
        resting_potentials: &[Self::Value],
        neuron_types: &[i32],
        refractory_periods: &[u16],
        excitabilities: &[f32],
        consecutive_fire_limits: &[u16],
        snooze_periods: &[u16],
        mp_charge_accumulations: &[bool],
        cortical_areas: &[u32],
        x_coords: &[u32],
        y_coords: &[u32],
        z_coords: &[u32],
    ) -> Result<()>; // Changed to Result<()> to avoid Vec requirement

    // === Query Methods ===

    /// Get neuron at specific 3D coordinate in a cortical area
    fn get_neuron_at_coordinate(&self, cortical_area: u32, x: u32, y: u32, z: u32)
        -> Option<usize>;

    /// Get all neuron indices in a cortical area
    #[cfg(any(feature = "std", feature = "alloc"))]
    fn get_neurons_in_cortical_area(&self, cortical_area: u32) -> Vec<usize>;

    /// Get count of neurons in a cortical area
    fn get_neuron_count(&self, cortical_area: u32) -> usize;

    /// Get cortical area ID for a neuron
    fn get_cortical_area(&self, neuron_idx: usize) -> Option<u32>;

    /// Get 3D coordinates for a neuron
    fn get_coordinates(&self, neuron_idx: usize) -> Option<(u32, u32, u32)>;

    /// Batch lookup neurons by coordinates
    #[cfg(any(feature = "std", feature = "alloc"))]
    fn batch_coordinate_lookup(
        &self,
        cortical_area: u32,
        coords: &[(u32, u32, u32)],
    ) -> Vec<Option<usize>>;

    /// Optimized batch lookup neurons by coordinates from separate slices
    /// This avoids allocating a Vec of tuples when coordinates are already in separate arrays
    /// Performance: Eliminates one Vec allocation per frame (significant for high-frequency sensory streams)
    #[cfg(any(feature = "std", feature = "alloc"))]
    fn batch_coordinate_lookup_from_slices(
        &self,
        cortical_area: u32,
        x_coords: &[u32],
        y_coords: &[u32],
        z_coords: &[u32],
    ) -> Vec<Option<usize>> {
        // Default implementation: build tuples and call the standard method
        // Implementations should override this for better performance
        let coords: Vec<(u32, u32, u32)> = x_coords
            .iter()
            .zip(y_coords.iter())
            .zip(z_coords.iter())
            .map(|((&x, &y), &z)| (x, y, z))
            .collect();
        self.batch_coordinate_lookup(cortical_area, &coords)
    }
}

/// Synapse storage trait: Abstracts System-of-Arrays (SoA) for synapses
///
/// Provides access to synaptic connections stored in a platform-specific way.
pub trait SynapseStorage: Send + Sync {
    // === Synapse Properties (Read-Only) ===

    /// Source neuron IDs slice
    fn source_neurons(&self) -> &[u32];

    /// Target neuron IDs slice
    fn target_neurons(&self) -> &[u32];

    /// Synaptic weights slice (`f32`, no fixed quantization)
    fn weights(&self) -> &[f32];

    /// Postsynaptic potentials slice (`f32`)
    fn postsynaptic_potentials(&self) -> &[f32];

    /// Synapse types slice (0=excitatory, 1=inhibitory)
    fn types(&self) -> &[u8];

    /// Per-synapse packed flags (same length as [`SynapseStorage::count`] active rows).
    /// Semantics: `feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY`, etc.
    fn edge_flags(&self) -> &[u8];

    /// Per-synapse delay in whole bursts (`>= 1`). Contribution from a fire at burst `T` is
    /// applied at burst `T + delay_bursts`.
    fn delay_bursts(&self) -> &[u8];

    /// Valid synapse mask
    fn valid_mask(&self) -> &[bool];

    /// Per-synapse R-STDP eligibility trace `e_ij` (`f32`).
    ///
    /// Updated by the burst engine each burst with the same windowed correlation rule used
    /// for STDP (LTP on co-fire, LTD on uncorrelated firing), but committed to weights only
    /// when modulated by `R(t)` (the reward/punishment density). For `PlasticityMode::Stdp`
    /// the trace is fully reset each burst (`R(t)=1`), preserving legacy STDP numerics.
    ///
    /// Length must equal [`SynapseStorage::count`]; entries for invalid synapses are unused.
    fn eligibility_traces(&self) -> &[f32];

    // === Synapse Properties (Mutable) ===

    /// Mutable weights slice
    fn weights_mut(&mut self) -> &mut [f32];

    /// Mutable postsynaptic potentials slice
    fn postsynaptic_potentials_mut(&mut self) -> &mut [f32];

    /// Mutable valid mask
    fn valid_mask_mut(&mut self) -> &mut [bool];

    /// Mutable eligibility traces slice (R-STDP). See [`SynapseStorage::eligibility_traces`].
    fn eligibility_traces_mut(&mut self) -> &mut [f32];

    /// Modulation group per synapse. Empty means the column is not allocated.
    fn modulation_groups(&self) -> &[u16] {
        &[]
    }

    /// Allocate the modulation-group column when the first synaptic modulator is used.
    fn ensure_modulation_groups(&mut self) {}

    /// Write one synapse's modulation group. No-op until the column is allocated.
    fn set_modulation_group(&mut self, _index: usize, _group: u16) {}

    // === Metadata ===

    /// Number of synapses currently stored
    fn count(&self) -> usize;

    /// Maximum capacity
    fn capacity(&self) -> usize;

    // === Synapse Creation ===

    /// Index of the first valid synapse from `source` to `target`, if any.
    ///
    /// Default is a linear scan; implementations with a per-source index override it with an
    /// O(out-degree) lookup.
    fn find_synapse(&self, source: u32, target: u32) -> Option<usize> {
        let valid = self.valid_mask();
        self.source_neurons()
            .iter()
            .zip(self.target_neurons().iter())
            .enumerate()
            .find(|(i, (&s, &t))| s == source && t == target && valid[*i])
            .map(|(i, _)| i)
    }

    /// Add a single synapse (`edge_flag`: see `feagi_npu_neural::synapse::edge_flags`;
    /// `delay_bursts`: `>= 1` whole bursts until PSP is applied to the target).
    #[allow(clippy::too_many_arguments)]
    fn add_synapse(
        &mut self,
        source: u32,
        target: u32,
        weight: f32,
        psp: f32,
        synapse_type: u8,
        edge_flag: u8,
        delay_bursts: u8,
    ) -> Result<usize>;

    // === Batch Operations ===

    /// Batch add synapses. When `edge_flags` is `Some`, its length must match the batch size;
    /// each row sets the packed flag for that synapse (`None` = all zeros).
    /// `delays` must match the batch size; each entry is `>= 1` bursts.
    #[cfg(any(feature = "std", feature = "alloc"))]
    #[allow(clippy::too_many_arguments)]
    fn add_synapses_batch(
        &mut self,
        sources: &[u32],
        targets: &[u32],
        weights: &[f32],
        psps: &[f32],
        types: &[u8],
        edge_flags: Option<&[u8]>,
        delays: &[u8],
    ) -> Result<()>;

    // === Synapse Removal ===

    /// Remove a single synapse by index
    fn remove_synapse(&mut self, idx: usize) -> Result<()>;

    /// Remove all synapses from specific source neurons
    fn remove_synapses_from_sources(&mut self, source_neurons: &[u32]) -> Result<usize>;

    /// Remove every incoming and outgoing synapse touching one neuron.
    fn remove_synapses_touching_neuron(&mut self, neuron_id: u32) -> Result<usize>;

    /// Remove every incoming and outgoing synapse of memory-neuron ids.
    ///
    /// Memory-neuron ids sit in a reserved range outside the dense neuron array.
    /// Implementations that keep a per-endpoint index can answer in time
    /// proportional to the removed synapses; the default scans once per id.
    /// Returns how many synapses were invalidated.
    fn remove_synapses_touching_memory_neurons(&mut self, neuron_ids: &[u32]) -> Result<usize> {
        let mut removed = 0;
        for &neuron_id in neuron_ids {
            removed += self.remove_synapses_touching_neuron(neuron_id)?;
        }
        Ok(removed)
    }

    /// Remove every synapse whose source or target is marked.
    ///
    /// `neuron_marked[neuron_id]` is true for a neuron being deleted. One pass
    /// over synapse storage keeps a structural rebuild from scanning the whole
    /// synapse array once per neuron.
    fn remove_synapses_touching_marked_neurons(&mut self, neuron_marked: &[bool]) -> Result<usize>;

    /// Remove synapses between specific source and target
    fn remove_synapses_between(&mut self, source: u32, target: u32) -> Result<usize>;

    // === Synapse Updates ===

    /// Update weight of a synapse
    fn update_weight(&mut self, idx: usize, new_weight: f32) -> Result<()>;

    // === Query Methods ===

    /// Get count of valid (non-deleted) synapses
    fn valid_count(&self) -> usize;
}

#[cfg(test)]
mod tests {
    use super::*;

    // These are trait contract tests to ensure the traits are well-defined

    // Test that traits have required bounds
    #[allow(dead_code)] // Compile-time assertions for trait bounds
    fn assert_runtime_bounds<R: Runtime>() {}

    #[allow(dead_code)] // Compile-time assertions for trait bounds
    fn assert_neuron_storage_bounds<T: NeuralValue, N: NeuronStorage<Value = T>>() {}

    #[allow(dead_code)] // Compile-time assertions for trait bounds
    fn assert_synapse_storage_bounds<S: SynapseStorage>() {}

    #[test]
    fn test_trait_bounds_compile() {
        // This test ensures the traits compile and have correct bounds
        // Actual implementations will be tested in runtime-specific crates
    }
}
