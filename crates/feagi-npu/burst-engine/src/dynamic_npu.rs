// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Runtime type dispatch for NPU
//!
//! Provides `DynamicNPU` enum for runtime selection between f32 and INT8 precision.

use crate::backend::{CPUBackend, ComputeBackend};
use crate::npu::RustNPU;
use feagi_npu_neural::types::*;
use feagi_npu_runtime::{NeuronStorage, Runtime, SynapseStorage};
use std::sync::Arc;

// Import StdRuntime for the default type alias
#[cfg(feature = "std")]
use feagi_npu_runtime::StdRuntime;

/// Dynamic NPU that dispatches to f32 or INT8 at runtime
///
/// This enum allows the system to choose NPU precision based on genome configuration
/// at runtime, while still using compile-time monomorphization for performance.
///
/// ## Generic Type Parameters
/// - `R: Runtime`: The runtime implementation (StdRuntime, EmbeddedRuntime, etc.)
/// - `B: ComputeBackend`: The compute backend (CPUBackend, CUDABackend, etc.)
pub enum DynamicNPUGeneric<R: Runtime, B>
where
    B: ComputeBackend<f32, R::NeuronStorage<f32>, R::SynapseStorage>
        + ComputeBackend<INT8Value, R::NeuronStorage<INT8Value>, R::SynapseStorage>,
{
    /// 32-bit floating point NPU (highest precision)
    F32(RustNPU<R, f32, B>),

    /// 8-bit integer NPU (42% memory reduction)
    INT8(RustNPU<R, INT8Value, B>),
}

/// Default DynamicNPU type alias using StdRuntime and CPUBackend
///
/// This is the most common configuration for desktop/server deployments.
/// For other platforms, use `DynamicNPUGeneric<YourRuntime, YourBackend>` directly.
#[cfg(feature = "std")]
pub type DynamicNPU = DynamicNPUGeneric<StdRuntime, CPUBackend>;

/// Type alias for fire queue sample data structure
type FireQueueSample = ahash::AHashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>;

/// Macro for dispatching methods to the correct NPU variant
macro_rules! dispatch {
    ($self:expr, $method:ident($($args:expr),*)) => {
        match $self {
            DynamicNPUGeneric::F32(npu) => npu.$method($($args),*),
            DynamicNPUGeneric::INT8(npu) => npu.$method($($args),*),
        }
    };
}

/// Macro for dispatching mutable methods
macro_rules! dispatch_mut {
    ($self:expr, $method:ident($($args:expr),*)) => {
        match $self {
            DynamicNPUGeneric::F32(npu) => npu.$method($($args),*),
            DynamicNPUGeneric::INT8(npu) => npu.$method($($args),*),
        }
    };
}

impl<R: Runtime, B> DynamicNPUGeneric<R, B>
where
    B: ComputeBackend<f32, R::NeuronStorage<f32>, R::SynapseStorage>
        + ComputeBackend<INT8Value, R::NeuronStorage<INT8Value>, R::SynapseStorage>,
{
    /// Create new f32 NPU with provided runtime and backend
    pub fn new_f32(
        runtime: R,
        backend: B,
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        let npu = RustNPU::new(
            runtime,
            backend,
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )?;
        Ok(DynamicNPUGeneric::F32(npu))
    }

    /// Create new INT8 NPU with provided runtime and backend
    pub fn new_int8(
        runtime: R,
        backend: B,
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        let npu = RustNPU::new(
            runtime,
            backend,
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )?;
        Ok(DynamicNPUGeneric::INT8(npu))
    }

    // Common NPU methods (delegate to underlying implementation)

    #[allow(clippy::too_many_arguments)]
    pub fn add_neuron(
        &mut self,
        threshold: f32,
        threshold_limit: f32,
        leak_coefficient: f32,
        constant_leak: f32,
        resting_potential: f32,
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
    ) -> Result<NeuronId> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.add_neuron(
                threshold,
                threshold_limit,
                leak_coefficient,
                constant_leak,
                resting_potential,
                neuron_type,
                refractory_period,
                excitability,
                consecutive_fire_limit,
                snooze_period,
                mp_charge_accumulation,
                cortical_area,
                x,
                y,
                z,
            ),
            DynamicNPUGeneric::INT8(npu) => {
                let neuron_id = npu.add_neuron(
                    INT8Value::split_charge(threshold).0,
                    INT8Value::from_f32(threshold_limit),
                    leak_coefficient,
                    constant_leak,
                    INT8Value::from_f32(resting_potential),
                    neuron_type,
                    refractory_period,
                    excitability,
                    consecutive_fire_limit,
                    snooze_period,
                    mp_charge_accumulation,
                    cortical_area,
                    x,
                    y,
                    z,
                )?;
                npu.write_threshold_charges(neuron_id.0 as usize, &[threshold]);
                Ok(neuron_id)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_neurons_batch(
        &mut self,
        thresholds: Vec<f32>,
        threshold_limits: Vec<f32>,
        leak_coefficients: Vec<f32>,
        constant_leaks: Vec<f32>,
        resting_potentials: Vec<f32>,
        neuron_types: Vec<i32>,
        refractory_periods: Vec<u16>,
        excitabilities: Vec<f32>,
        consecutive_fire_limits: Vec<u16>,
        snooze_periods: Vec<u16>,
        mp_charge_accumulations: Vec<bool>,
        cortical_areas: Vec<u32>,
        x_coords: Vec<u32>,
        y_coords: Vec<u32>,
        z_coords: Vec<u32>,
    ) -> (u32, Vec<usize>) {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                let exact_thresholds = thresholds.clone();
                let start_idx = npu.neuron_storage.read().unwrap().count();
                let created = npu.add_neurons_batch(
                    thresholds,
                    threshold_limits,
                    leak_coefficients,
                    constant_leaks,
                    resting_potentials,
                    neuron_types,
                    refractory_periods,
                    excitabilities,
                    consecutive_fire_limits,
                    snooze_periods,
                    mp_charge_accumulations,
                    cortical_areas,
                    x_coords,
                    y_coords,
                    z_coords,
                );
                if created.1.is_empty() {
                    npu.write_threshold_charges(start_idx, &exact_thresholds);
                }
                created
            }
            DynamicNPUGeneric::INT8(npu) => {
                let exact_thresholds = thresholds.clone();
                let start_idx = npu.neuron_storage.read().unwrap().count();
                let thresholds_int8: Vec<INT8Value> = thresholds
                    .into_iter()
                    .map(|value| INT8Value::split_charge(value).0)
                    .collect();
                let threshold_limits_int8: Vec<INT8Value> = threshold_limits
                    .into_iter()
                    .map(INT8Value::from_f32)
                    .collect();
                let resting_int8: Vec<INT8Value> = resting_potentials
                    .into_iter()
                    .map(INT8Value::from_f32)
                    .collect();
                let created = npu.add_neurons_batch(
                    thresholds_int8,
                    threshold_limits_int8,
                    leak_coefficients,
                    constant_leaks,
                    resting_int8,
                    neuron_types,
                    refractory_periods,
                    excitabilities,
                    consecutive_fire_limits,
                    snooze_periods,
                    mp_charge_accumulations,
                    cortical_areas,
                    x_coords,
                    y_coords,
                    z_coords,
                );
                if created.1.is_empty() {
                    npu.write_threshold_charges(start_idx, &exact_thresholds);
                }
                created
            }
        }
    }

    /// Batch add synapses (one storage write lock; `edge_flags` length must match the batch).
    #[allow(clippy::too_many_arguments)]
    pub fn add_synapses_batch(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
        weights: Vec<SynapticWeight>,
        postsynaptic_potentials: Vec<SynapticPsp>,
        synapse_types: Vec<SynapseType>,
        edge_flags: Option<Vec<u8>>,
        delay_bursts: Vec<u8>,
    ) -> Result<()> {
        dispatch_mut!(
            self,
            add_synapses_batch(
                sources,
                targets,
                weights,
                postsynaptic_potentials,
                synapse_types,
                edge_flags,
                delay_bursts
            )
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_synapse(
        &mut self,
        source: NeuronId,
        target: NeuronId,
        weight: SynapticWeight,
        psp: SynapticPsp,
        synapse_type: SynapseType,
        edge_flag: u8,
        delay_bursts: u8,
    ) -> Result<usize> {
        dispatch_mut!(
            self,
            add_synapse(
                source,
                target,
                weight,
                psp,
                synapse_type,
                edge_flag,
                delay_bursts
            )
        )
    }

    pub fn get_neurons_in_cortical_area(&self, cortical_idx: u32) -> Vec<u32> {
        dispatch!(self, get_neurons_in_cortical_area(cortical_idx))
    }

    pub fn get_neuron_coordinates(&self, neuron_id: u32) -> Option<(u32, u32, u32)> {
        dispatch!(self, get_neuron_coordinates(neuron_id))
    }

    pub fn get_neuron_count(&self) -> usize {
        dispatch!(self, get_neuron_count())
    }

    pub fn get_synapse_count(&self) -> usize {
        dispatch!(self, get_synapse_count())
    }

    /// `(incoming, outgoing)` valid synapse counts for one cortical area, read from storage.
    pub fn get_cortical_area_synapse_counts(&self, cortical_idx: u32) -> (usize, usize) {
        dispatch!(self, get_cortical_area_synapse_counts(cortical_idx))
    }

    /// `(incoming, outgoing)` valid synapse counts for every registered cortical area,
    /// computed in one pass over the synapse storage.
    pub fn get_all_cortical_area_synapse_counts(&self) -> ahash::AHashMap<u32, (usize, usize)> {
        dispatch!(self, get_all_cortical_area_synapse_counts())
    }

    /// Genome-expressed synapses with both ends in the given cortical areas; memory-neuron
    /// synapses and synapses leaving the set are excluded.
    pub fn count_genome_synapses_within_areas(&self, cortical_indices: &[u32]) -> usize {
        dispatch!(self, count_genome_synapses_within_areas(cortical_indices))
    }

    pub fn count_synapses_with_edge_flag_bits(&self, mask: u8) -> usize {
        dispatch!(self, count_synapses_with_edge_flag_bits(mask))
    }

    pub fn get_cortical_area_neuron_count(&self, cortical_area: u32) -> usize {
        dispatch!(self, get_cortical_area_neuron_count(cortical_area))
    }

    pub fn process_burst(&self) -> Result<crate::npu::BurstResult> {
        dispatch!(self, process_burst())
    }

    pub fn register_cortical_area(&mut self, area_id: u32, name: String) {
        dispatch_mut!(self, register_cortical_area(area_id, name))
    }

    pub fn inject_sensory_xyzp_by_id(
        &mut self,
        cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
        xyzp_data: &[(u32, u32, u32, f32)],
    ) -> usize {
        dispatch_mut!(self, inject_sensory_xyzp_by_id(cortical_id, xyzp_data))
    }

    pub fn inject_force_fire_by_coordinates(
        &mut self,
        cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
        xyzp_data: &[(u32, u32, u32, f32)],
    ) -> usize {
        dispatch_mut!(
            self,
            inject_force_fire_by_coordinates(cortical_id, xyzp_data)
        )
    }

    pub fn inject_sensory_xyzp_arrays_by_id(
        &mut self,
        cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
        x_coords: &[u32],
        y_coords: &[u32],
        z_coords: &[u32],
        potentials: &[f32],
    ) -> usize {
        dispatch_mut!(
            self,
            inject_sensory_xyzp_arrays_by_id(cortical_id, x_coords, y_coords, z_coords, potentials)
        )
    }

    pub fn clear_pending_sensory_injections(&mut self) {
        dispatch_mut!(self, clear_pending_sensory_injections())
    }

    pub fn set_power_amount(&mut self, amount: f32) {
        dispatch_mut!(self, set_power_amount(amount))
    }

    /// Replace NPU arrays from a connectome snapshot (see [`RustNPU::apply_connectome_snapshot`]).
    #[cfg(feature = "connectome-io")]
    pub fn apply_connectome_snapshot(
        &mut self,
        snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ) -> Result<()> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.apply_connectome_snapshot(snapshot),
            DynamicNPUGeneric::INT8(npu) => npu.apply_connectome_snapshot(snapshot),
        }
    }

    pub fn set_fatigue_active(&mut self, active: bool) {
        dispatch_mut!(self, set_fatigue_active(active))
    }

    pub fn set_memory_neuron_assoc_predicate(
        &self,
        pred: Option<Arc<dyn Fn(u32) -> bool + Send + Sync>>,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.set_memory_neuron_assoc_predicate(pred),
            DynamicNPUGeneric::INT8(npu) => npu.set_memory_neuron_assoc_predicate(pred),
        }
    }

    /// Forwards to `RustNPU::set_memory_neuron_longterm_predicate` on the active variant.
    pub fn set_memory_neuron_longterm_predicate(
        &self,
        pred: Option<Arc<dyn Fn(u32) -> bool + Send + Sync>>,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.set_memory_neuron_longterm_predicate(pred),
            DynamicNPUGeneric::INT8(npu) => npu.set_memory_neuron_longterm_predicate(pred),
        }
    }

    pub fn is_fatigue_active(&self) -> bool {
        dispatch!(self, is_fatigue_active())
    }

    pub fn get_burst_count(&self) -> u64 {
        dispatch!(self, get_burst_count())
    }

    /// Reset all NPU runtime state for loading a fresh genome.
    pub fn reset_for_new_genome(&mut self) -> Result<()> {
        dispatch_mut!(self, reset_for_new_genome())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_cortical_area_neurons(
        &mut self,
        cortical_idx: u32,
        width: u32,
        height: u32,
        depth: u32,
        neurons_per_voxel: u32,
        default_threshold: f32,
        threshold_increment_x: f32,
        threshold_increment_y: f32,
        threshold_increment_z: f32,
        default_threshold_limit: f32,
        default_leak_coefficient: f32,
        default_constant_leak: f32,
        default_resting_potential: f32,
        default_neuron_type: i32,
        default_refractory_period: u16,
        default_excitability: f32,
        default_consecutive_fire_limit: u16,
        default_snooze_period: u16,
        default_mp_charge_accumulation: bool,
    ) -> Result<u32> {
        // Call with z_offset=0 (default behavior)
        self.create_cortical_area_neurons_with_z_offset(
            cortical_idx,
            width,
            height,
            depth,
            neurons_per_voxel,
            default_threshold,
            threshold_increment_x,
            threshold_increment_y,
            threshold_increment_z,
            default_threshold_limit,
            default_leak_coefficient,
            default_constant_leak,
            default_resting_potential,
            default_neuron_type,
            default_refractory_period,
            default_excitability,
            default_consecutive_fire_limit,
            default_snooze_period,
            default_mp_charge_accumulation,
            0, // z_offset = 0
        )
    }

    /// Create neurons for a cortical area with optional z-offset (for batched creation)
    /// z_offset: Starting z-coordinate (allows creating neurons at specific depth layers)
    #[allow(clippy::too_many_arguments)]
    pub fn create_cortical_area_neurons_with_z_offset(
        &mut self,
        cortical_idx: u32,
        width: u32,
        height: u32,
        depth: u32,
        neurons_per_voxel: u32,
        default_threshold: f32,
        threshold_increment_x: f32,
        threshold_increment_y: f32,
        threshold_increment_z: f32,
        default_threshold_limit: f32,
        default_leak_coefficient: f32,
        default_constant_leak: f32,
        default_resting_potential: f32,
        default_neuron_type: i32,
        default_refractory_period: u16,
        default_excitability: f32,
        default_consecutive_fire_limit: u16,
        default_snooze_period: u16,
        default_mp_charge_accumulation: bool,
        z_offset: u32,
    ) -> Result<u32> {
        // Call with y_offset=0 (default behavior)
        self.create_cortical_area_neurons_with_offsets(
            cortical_idx,
            width,
            height,
            depth,
            neurons_per_voxel,
            default_threshold,
            threshold_increment_x,
            threshold_increment_y,
            threshold_increment_z,
            default_threshold_limit,
            default_leak_coefficient,
            default_constant_leak,
            default_resting_potential,
            default_neuron_type,
            default_refractory_period,
            default_excitability,
            default_consecutive_fire_limit,
            default_snooze_period,
            default_mp_charge_accumulation,
            0, // y_offset = 0
            z_offset,
        )
    }

    /// Create neurons for a cortical area with optional y and z offsets (for batched creation)
    /// y_offset: Starting y-coordinate (allows creating neurons at specific row ranges)
    /// z_offset: Starting z-coordinate (allows creating neurons at specific depth layers)
    #[allow(clippy::too_many_arguments)]
    pub fn create_cortical_area_neurons_with_offsets(
        &mut self,
        cortical_idx: u32,
        width: u32,
        height: u32,
        depth: u32,
        neurons_per_voxel: u32,
        default_threshold: f32,
        threshold_increment_x: f32,
        threshold_increment_y: f32,
        threshold_increment_z: f32,
        default_threshold_limit: f32,
        default_leak_coefficient: f32,
        default_constant_leak: f32,
        default_resting_potential: f32,
        default_neuron_type: i32,
        default_refractory_period: u16,
        default_excitability: f32,
        default_consecutive_fire_limit: u16,
        default_snooze_period: u16,
        default_mp_charge_accumulation: bool,
        y_offset: u32,
        z_offset: u32,
    ) -> Result<u32> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.create_cortical_area_neurons_with_offsets(
                cortical_idx,
                width,
                height,
                depth,
                neurons_per_voxel,
                default_threshold,
                threshold_increment_x,
                threshold_increment_y,
                threshold_increment_z,
                default_threshold_limit,
                default_leak_coefficient,
                default_constant_leak,
                default_resting_potential,
                default_neuron_type,
                default_refractory_period,
                default_excitability,
                default_consecutive_fire_limit,
                default_snooze_period,
                default_mp_charge_accumulation,
                y_offset,
                z_offset,
            ),
            DynamicNPUGeneric::INT8(npu) => npu.create_cortical_area_neurons_with_offsets(
                cortical_idx,
                width,
                height,
                depth,
                neurons_per_voxel,
                default_threshold,
                threshold_increment_x,
                threshold_increment_y,
                threshold_increment_z,
                default_threshold_limit,
                default_leak_coefficient,
                default_constant_leak,
                default_resting_potential,
                default_neuron_type,
                default_refractory_period,
                default_excitability,
                default_consecutive_fire_limit,
                default_snooze_period,
                default_mp_charge_accumulation,
                y_offset,
                z_offset,
            ),
        }
    }

    pub fn get_neuron_state(&self, neuron_id: NeuronId) -> Option<(u16, u16, u16, f32, f32, u16)> {
        dispatch!(self, get_neuron_state(neuron_id))
    }

    pub fn get_neuron_id_at_coordinate(
        &self,
        cortical_area: u32,
        x: u32,
        y: u32,
        z: u32,
    ) -> Option<u32> {
        dispatch!(self, get_neuron_id_at_coordinate(cortical_area, x, y, z))
    }

    pub fn get_neuron_cortical_area(&self, neuron_id: u32) -> Option<u32> {
        dispatch!(self, get_neuron_cortical_area(neuron_id))
    }

    pub fn delete_neuron(&mut self, neuron_id: u32) -> bool {
        dispatch_mut!(self, delete_neuron(neuron_id))
    }

    /// Delete many neurons with one synapse-storage pass. See `RustNPU::delete_neurons`.
    pub fn delete_neurons(&mut self, neuron_ids: &[u32]) -> usize {
        dispatch_mut!(self, delete_neurons(neuron_ids))
    }

    /// Cortical area index for each neuron id. See `RustNPU::cortical_area_indices_for`.
    pub fn cortical_area_indices_for(&self, neuron_ids: &[u32]) -> Vec<Option<u32>> {
        dispatch!(self, cortical_area_indices_for(neuron_ids))
    }

    pub fn is_neuron_valid(&self, neuron_id: u32) -> bool {
        let idx = neuron_id as usize;
        match self {
            DynamicNPUGeneric::F32(npu) => {
                let storage = npu.neuron_storage.read().unwrap();
                idx < storage.count() && storage.valid_mask()[idx]
            }
            DynamicNPUGeneric::INT8(npu) => {
                let storage = npu.neuron_storage.read().unwrap();
                idx < storage.count() && storage.valid_mask()[idx]
            }
        }
    }

    pub fn update_neuron_threshold(&mut self, neuron_id: u32, threshold: f32) -> bool {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.update_neuron_threshold_charge(neuron_id, threshold),
            DynamicNPUGeneric::INT8(npu) => {
                npu.update_neuron_threshold_charge(neuron_id, threshold)
            }
        }
    }

    pub fn update_cortical_area_leak(&mut self, cortical_area: u32, leak: f32) -> usize {
        dispatch_mut!(self, update_cortical_area_leak(cortical_area, leak))
    }

    pub fn update_cortical_area_constant_leak(
        &mut self,
        cortical_area: u32,
        constant_leak: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_constant_leak(cortical_area, constant_leak)
        )
    }

    /// See [`crate::rate_modulated_leak`].
    pub fn sync_rate_modulated_leak_from_cortical_property(
        &mut self,
        cortical_idx: u32,
        value: &serde_json::Value,
        base_leak: f32,
        neuron_global_indices: Vec<usize>,
    ) {
        dispatch_mut!(
            self,
            sync_rate_modulated_leak_from_cortical_property(
                cortical_idx,
                value,
                base_leak,
                neuron_global_indices
            )
        );
    }

    /// Remove a cortical area from the homeostat registry.
    pub fn remove_rate_modulated_leak(&mut self, cortical_idx: u32) {
        dispatch_mut!(self, remove_rate_modulated_leak(cortical_idx));
    }

    /// Whether a cortical area is registered with the homeostat.
    pub fn has_rate_modulated_leak(&self, cortical_idx: u32) -> bool {
        dispatch!(self, has_rate_modulated_leak(cortical_idx))
    }

    /// Bulk read of per-neuron runtime state for one cortical area.
    pub fn read_neuron_state_columns(
        &self,
        cortical_idx: u32,
        fields: &[crate::neuron_state::NeuronStateField],
    ) -> crate::neuron_state::NeuronStateColumns {
        dispatch!(self, read_neuron_state_columns(cortical_idx, fields))
    }

    /// Whether the modulator engine treats a cortical area as a homeostatic leak area.
    pub fn is_homeostatic_leak_area(&self, cortical_idx: u32) -> bool {
        dispatch!(self, is_homeostatic_leak_area(cortical_idx))
    }

    /// Clear the whole homeostat registry.
    pub fn clear_rate_modulated_leak(&mut self) {
        dispatch_mut!(self, clear_rate_modulated_leak());
    }

    pub fn update_cortical_area_excitability(
        &mut self,
        cortical_area: u32,
        excitability: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_excitability(cortical_area, excitability)
        )
    }

    // Single neuron update methods (by neuron_id)
    pub fn update_neuron_leak(&mut self, neuron_id: u32, leak: f32) -> bool {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.update_neuron_leak(neuron_id, leak),
            DynamicNPUGeneric::INT8(npu) => npu.update_neuron_leak(neuron_id, leak),
        }
    }

    pub fn update_neuron_excitability(&mut self, neuron_id: u32, excitability: f32) -> bool {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.update_neuron_excitability(neuron_id, excitability),
            DynamicNPUGeneric::INT8(npu) => npu.update_neuron_excitability(neuron_id, excitability),
        }
    }

    pub fn update_neuron_resting_potential(
        &mut self,
        neuron_id: u32,
        resting_potential: f32,
    ) -> bool {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.update_neuron_resting_potential(neuron_id, resting_potential)
            }
            DynamicNPUGeneric::INT8(npu) => npu
                .update_neuron_resting_potential(neuron_id, INT8Value::from_f32(resting_potential)),
        }
    }

    pub fn remove_synapses_touching_neuron_ids(&mut self, neuron_ids: &[u32]) -> usize {
        dispatch_mut!(self, remove_synapses_touching_neuron_ids(neuron_ids))
    }

    pub fn clear_memory_replay_frames(&mut self, neuron_ids: &[u32]) {
        dispatch_mut!(self, clear_memory_replay_frames(neuron_ids));
    }

    pub fn clear_sparse_memory_associative_state(&mut self, neuron_ids: &[u32]) {
        dispatch_mut!(self, clear_sparse_memory_associative_state(neuron_ids));
    }

    pub fn dynamic_memory_neuron_ids_in_area(&self, cortical_idx: u32) -> Vec<u32> {
        dispatch!(self, dynamic_memory_neuron_ids_in_area(cortical_idx))
    }

    pub fn forget_dynamic_memory_neuron_mappings(&mut self, cortical_idx: u32) -> usize {
        dispatch_mut!(self, forget_dynamic_memory_neuron_mappings(cortical_idx))
    }

    pub fn remove_memory_neuron_runtime_state(&mut self, removals: &[(u32, u32)]) -> usize {
        dispatch_mut!(self, remove_memory_neuron_runtime_state(removals))
    }

    pub fn drain_reward_consolidated_memory_neurons(&self) -> Vec<u32> {
        dispatch!(self, drain_reward_consolidated_memory_neurons())
    }

    pub fn clear_memory_area_activation_records(&mut self, cortical_idx: u32, neuron_ids: &[u32]) {
        dispatch_mut!(
            self,
            clear_memory_area_activation_records(cortical_idx, neuron_ids)
        );
    }

    pub fn remove_synapse(&mut self, source: NeuronId, target: NeuronId) -> bool {
        dispatch_mut!(self, remove_synapse(source, target))
    }

    pub fn remove_synapses_from_sources_to_targets(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
    ) -> usize {
        dispatch_mut!(
            self,
            remove_synapses_from_sources_to_targets(sources, targets)
        )
    }

    pub fn count_synapses_between_areas(&self, source_area: u32, target_area: u32) -> usize {
        dispatch!(self, count_synapses_between_areas(source_area, target_area))
    }

    pub fn remove_synapses_between(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
    ) -> usize {
        dispatch_mut!(self, remove_synapses_between(sources, targets))
    }

    pub fn update_synapse_weight(
        &mut self,
        source: NeuronId,
        target: NeuronId,
        new_weight: SynapticWeight,
    ) -> bool {
        dispatch_mut!(self, update_synapse_weight(source, target, new_weight))
    }

    pub fn get_synapse_eligibility_trace(&self, synapse_idx: usize) -> Option<f32> {
        dispatch!(self, get_synapse_eligibility_trace(synapse_idx))
    }

    /// Set eligibility traces for the contiguous synapse indices `start..start + traces.len()`.
    pub fn set_synapse_eligibility_traces_from(&mut self, start: usize, traces: &[f32]) -> bool {
        dispatch_mut!(self, set_synapse_eligibility_traces_from(start, traces))
    }

    pub fn set_synapse_eligibility_trace(&mut self, synapse_idx: usize, trace: f32) -> bool {
        dispatch_mut!(self, set_synapse_eligibility_trace(synapse_idx, trace))
    }

    pub fn rebuild_synapse_index(&mut self) {
        dispatch_mut!(self, rebuild_synapse_index())
    }

    pub fn set_modulator_bindings(&self, bindings: Vec<crate::modulator_engine::ModulatorBinding>) {
        dispatch!(self, set_modulator_bindings(bindings))
    }

    pub fn set_modulator_area_subscriptions(
        &self,
        subscriptions: ahash::AHashMap<u32, Vec<String>>,
    ) {
        dispatch!(self, set_modulator_area_subscriptions(subscriptions))
    }

    /// Restore and free modulator baselines that no longer have a subscription.
    pub fn release_unused_modulator_baselines(&self) {
        dispatch!(self, release_unused_modulator_baselines())
    }

    pub fn set_spike_train_areas(&self, areas: ahash::AHashSet<u32>) {
        dispatch!(self, set_spike_train_areas(areas))
    }

    pub fn memory_formation_suppressed(&self, cortical_idx: u32) -> bool {
        dispatch!(self, memory_formation_suppressed(cortical_idx))
    }

    pub fn memory_freeze_active(&self, cortical_idx: u32) -> bool {
        dispatch!(self, memory_freeze_active(cortical_idx))
    }

    pub fn memory_forget_commit(
        &self,
        cortical_idx: u32,
    ) -> Option<crate::modulator_engine::MemoryForgetCommit> {
        dispatch!(self, memory_forget_commit(cortical_idx))
    }

    pub fn forget_recall_ids(
        &self,
        cortical_idx: u32,
        timestep: u64,
    ) -> std::result::Result<Vec<u32>, crate::fire_ledger::ForgetRecallRead> {
        dispatch!(self, forget_recall_ids(cortical_idx, timestep))
    }

    /// Same mark reward-gated LTP writes, so a plasticity pass can promote the neuron.
    pub fn mark_reward_consolidated_memory_neuron(&self, neuron_id: u32) {
        dispatch!(self, mark_reward_consolidated_memory_neuron(neuron_id))
    }

    pub fn memory_capture_active(&self, cortical_idx: u32) -> bool {
        dispatch!(self, memory_capture_active(cortical_idx))
    }

    pub fn memory_area_learning_frozen(&self, cortical_idx: u32) -> bool {
        dispatch!(self, memory_area_learning_frozen(cortical_idx))
    }

    pub fn set_area_learning_frozen(&self, cortical_idx: u32, frozen: bool) {
        dispatch!(self, set_area_learning_frozen(cortical_idx, frozen))
    }

    pub fn learning_frozen_area_switches(&self) -> Vec<u32> {
        dispatch!(self, learning_frozen_area_switches())
    }

    pub fn learning_frozen_mapping_switches(&self) -> Vec<(u32, u32)> {
        dispatch!(self, learning_frozen_mapping_switches())
    }

    pub fn restore_learning_frozen(&self, areas: Vec<u32>, mappings: Vec<(u32, u32)>) {
        dispatch!(self, restore_learning_frozen(areas, mappings))
    }

    pub fn clear_learning_frozen_for_area(&self, cortical_idx: u32) {
        dispatch!(self, clear_learning_frozen_for_area(cortical_idx))
    }

    pub fn clear_learning_frozen_for_mapping(&self, src_cortical_idx: u32, dst_cortical_idx: u32) {
        dispatch!(
            self,
            clear_learning_frozen_for_mapping(src_cortical_idx, dst_cortical_idx)
        )
    }

    pub fn modulator_area_subscriptions(&self, cortical_idx: u32) -> Vec<String> {
        dispatch!(self, modulator_area_subscriptions(cortical_idx))
    }

    pub fn set_homeostatic_leak_areas(&self, areas: ahash::AHashSet<u32>) {
        dispatch!(self, set_homeostatic_leak_areas(areas))
    }

    pub fn allocate_modulation_group(&self, instance_ids: &[String]) -> u16 {
        dispatch!(self, allocate_modulation_group(instance_ids))
    }

    pub fn rename_modulator_instance(&self, old_id: &str, new_id: &str) {
        dispatch!(self, rename_modulator_instance(old_id, new_id))
    }

    pub fn remove_modulator_instance(&self, id: &str) {
        dispatch!(self, remove_modulator_instance(id))
    }

    pub fn modulation_group_instance_ids(&self, group: u16) -> Vec<String> {
        dispatch!(self, modulation_group_instance_ids(group))
    }

    pub fn modulator_ids_include_reward(&self, instance_ids: &[String]) -> bool {
        dispatch!(self, modulator_ids_include_reward(instance_ids))
    }

    pub fn authored_reward_signal(&self, driver_cortical_idx: u32) -> Option<f32> {
        dispatch!(self, authored_reward_signal(driver_cortical_idx))
    }

    pub fn stamp_synapse_modulation_group(&self, start: usize, end: usize, group: u16) {
        dispatch!(self, stamp_synapse_modulation_group(start, end, group))
    }

    pub fn synapse_count(&self) -> usize {
        dispatch!(self, synapse_count())
    }

    pub fn set_memory_capture_max_bursts(&self, area_idx: u32, max_bursts: Option<u32>) {
        dispatch!(self, set_memory_capture_max_bursts(area_idx, max_bursts))
    }

    pub fn register_sequential_loop(
        &self,
        area_idx: u32,
        params: crate::memory_capture::SequentialLoopParams,
    ) {
        dispatch!(self, register_sequential_loop(area_idx, params))
    }

    pub fn unregister_sequential_loop(&self, area_idx: u32) -> bool {
        dispatch!(self, unregister_sequential_loop(area_idx))
    }

    pub fn sequential_loop_params(
        &self,
        area_idx: u32,
    ) -> Option<crate::memory_capture::SequentialLoopParams> {
        dispatch!(self, sequential_loop_params(area_idx))
    }

    pub fn memory_capture_recording(&self, area_idx: u32) -> bool {
        dispatch!(self, memory_capture_recording(area_idx))
    }

    pub fn take_capture_work(&self) -> crate::memory_capture::CaptureWork {
        dispatch!(self, take_capture_work())
    }

    pub fn add_sequential_links(&self, area_idx: u32, pairs: &[(u32, u32)]) -> usize {
        dispatch!(self, add_sequential_links(area_idx, pairs))
    }

    pub fn add_sequential_links_inserted(
        &self,
        area_idx: u32,
        pairs: &[(u32, u32)],
    ) -> Vec<(u32, u32)> {
        dispatch!(self, add_sequential_links_inserted(area_idx, pairs))
    }

    pub fn set_successor_order(&self, ranked: Vec<(u32, Vec<u32>)>) {
        dispatch!(self, set_successor_order(ranked))
    }

    pub fn sequential_edges(&self, area_idx: u32) -> Vec<(u32, u32)> {
        dispatch!(self, sequential_edges(area_idx))
    }

    pub fn set_episode_members(&self, upserts: Vec<(u32, Vec<u32>)>, removed: &[u32]) {
        dispatch!(self, set_episode_members(upserts, removed))
    }

    pub fn episode_members_known(&self) -> Vec<(u32, Vec<u32>)> {
        dispatch!(self, episode_members_known())
    }

    pub fn chain_replay_active(&self, area_idx: u32) -> bool {
        dispatch!(self, chain_replay_active(area_idx))
    }

    pub fn memory_replay_blocked_counts(&self) -> (u64, u64) {
        dispatch!(self, memory_replay_blocked_counts())
    }

    pub fn memory_replay_blocked_counts_for_area(&self, area_idx: u32) -> (u64, u64) {
        dispatch!(self, memory_replay_blocked_counts_for_area(area_idx))
    }

    pub fn restamp_sequential_links(&self) -> usize {
        dispatch!(self, restamp_sequential_links())
    }

    pub fn remove_sequential_links(&self, area_idx: u32) -> usize {
        dispatch!(self, remove_sequential_links(area_idx))
    }

    pub fn remove_synapses_between_sparing(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
        spare_flags: u8,
    ) -> usize {
        dispatch_mut!(
            self,
            remove_synapses_between_sparing(sources, targets, spare_flags)
        )
    }

    /// Rebuild power neuron cache (useful after major structural changes)
    pub fn rebuild_power_neuron_cache(&mut self) {
        dispatch_mut!(self, rebuild_power_neuron_cache())
    }

    pub fn register_stdp_mapping(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        params: crate::npu::StdpMappingParams,
    ) -> Result<()> {
        dispatch_mut!(
            self,
            register_stdp_mapping(src_cortical_idx, dst_cortical_idx, params)
        )
    }

    pub fn stdp_mapping_params(
        &self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> Option<crate::npu::StdpMappingParams> {
        dispatch!(
            self,
            stdp_mapping_params(src_cortical_idx, dst_cortical_idx)
        )
    }

    pub fn unregister_stdp_mapping(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> bool {
        dispatch_mut!(
            self,
            unregister_stdp_mapping(src_cortical_idx, dst_cortical_idx)
        )
    }

    pub fn set_stdp_mapping_frozen(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        frozen: bool,
    ) -> bool {
        dispatch_mut!(
            self,
            set_stdp_mapping_frozen(src_cortical_idx, dst_cortical_idx, frozen)
        )
    }

    pub fn is_stdp_mapping_frozen(
        &self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> Option<bool> {
        dispatch!(
            self,
            is_stdp_mapping_frozen(src_cortical_idx, dst_cortical_idx)
        )
    }

    pub fn get_neuron_capacity(&self) -> usize {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                let storage = npu.neuron_storage.read().unwrap();
                NeuronStorage::capacity(&*storage)
            }
            DynamicNPUGeneric::INT8(npu) => {
                let storage = npu.neuron_storage.read().unwrap();
                NeuronStorage::capacity(&*storage)
            }
        }
    }

    pub fn get_synapse_capacity(&self) -> usize {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                let storage = npu.synapse_storage.read().unwrap();
                SynapseStorage::capacity(&*storage)
            }
            DynamicNPUGeneric::INT8(npu) => {
                let storage = npu.synapse_storage.read().unwrap();
                SynapseStorage::capacity(&*storage)
            }
        }
    }

    pub fn get_neuron_property_by_index(&self, idx: usize, property: &str) -> Option<f32> {
        dispatch!(self, get_neuron_property_by_index(idx, property))
    }

    pub fn get_neuron_property_u16_by_index(&self, idx: usize, property: &str) -> Option<u16> {
        dispatch!(self, get_neuron_property_u16_by_index(idx, property))
    }

    pub fn get_mp_charge_accumulation_at(&self, idx: usize) -> Option<bool> {
        dispatch!(self, get_mp_charge_accumulation_at(idx))
    }

    pub fn get_neuron_type_at(&self, idx: usize) -> Option<i32> {
        dispatch!(self, get_neuron_type_at(idx))
    }

    pub fn get_mp_driven_psp_for_cortical(
        &self,
        cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
    ) -> bool {
        dispatch!(self, get_mp_driven_psp_for_cortical(cortical_id))
    }

    pub fn get_psp_uniform_distribution_for_cortical(
        &self,
        cortical_id: &feagi_structures::genomic::cortical_area::CorticalID,
    ) -> bool {
        dispatch!(self, get_psp_uniform_distribution_for_cortical(cortical_id))
    }

    pub fn get_incoming_synapses(&self, _neuron_id: u32) -> Vec<(u32, f32, f32, u8)> {
        dispatch!(self, get_incoming_synapses(_neuron_id))
    }

    pub fn get_outgoing_synapses(&self, _neuron_id: u32) -> Vec<(u32, f32, f32, u8)> {
        dispatch!(self, get_outgoing_synapses(_neuron_id))
    }

    pub fn get_incoming_synapses_detailed(
        &self,
        neuron_id: u32,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        dispatch!(self, get_incoming_synapses_detailed(neuron_id))
    }

    pub fn get_incoming_synapses_detailed_batch(
        &self,
        neuron_ids: &[u32],
    ) -> crate::npu::IncomingSynapsesByTarget {
        dispatch!(self, get_incoming_synapses_detailed_batch(neuron_ids))
    }

    pub fn get_outgoing_synapses_detailed(
        &self,
        neuron_id: u32,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        dispatch!(self, get_outgoing_synapses_detailed(neuron_id))
    }

    pub fn get_cortical_area_name(&self, area_id: u32) -> Option<String> {
        dispatch!(self, get_cortical_area_name(area_id))
    }

    /// Resolve registered cortical name (typically `CorticalID::as_base_64()`) to runtime `cortical_idx`.
    pub fn get_cortical_area_id(&self, cortical_name: &str) -> Option<u32> {
        dispatch!(self, get_cortical_area_id(cortical_name))
    }

    pub fn update_cortical_area_threshold(&mut self, cortical_area: u32, threshold: f32) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_threshold(cortical_area, threshold)
        )
    }

    pub fn update_cortical_area_threshold_limit(
        &mut self,
        cortical_area: u32,
        limit: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_threshold_limit(cortical_area, limit)
        )
    }

    pub fn update_cortical_area_threshold_with_gradient(
        &mut self,
        cortical_area: u32,
        base_threshold: f32,
        increment_x: f32,
        increment_y: f32,
        increment_z: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_threshold_with_gradient(
                cortical_area,
                base_threshold,
                increment_x,
                increment_y,
                increment_z
            )
        )
    }

    pub fn update_cortical_area_refractory_period(
        &mut self,
        cortical_area: u32,
        period: u16,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_refractory_period(cortical_area, period)
        )
    }

    pub fn update_cortical_area_snooze_period(&mut self, cortical_area: u32, period: u16) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_snooze_period(cortical_area, period)
        )
    }

    pub fn update_cortical_area_consecutive_fire_limit(
        &mut self,
        cortical_area: u32,
        limit: u16,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_consecutive_fire_limit(cortical_area, limit)
        )
    }

    pub fn update_cortical_area_mp_charge_accumulation(
        &mut self,
        cortical_area: u32,
        accumulation: bool,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_mp_charge_accumulation(cortical_area, accumulation)
        )
    }

    /// Reset membrane potentials to zero for all neurons in one cortical area (sparse vs whole brain).
    pub fn reset_membrane_potentials_for_cortical_area(&mut self, cortical_area: u32) -> usize {
        dispatch_mut!(
            self,
            reset_membrane_potentials_for_cortical_area(cortical_area)
        )
    }

    /// Clear FCL entries and reset membrane / refractory / consecutive-fire state for one cortical area.
    pub fn reset_cortical_area_runtime_state(&mut self, cortical_area: u32) -> usize {
        dispatch_mut!(self, reset_cortical_area_runtime_state(cortical_area))
    }

    /// Reset learned synapse weights of mapping `src -> dst` to `weight` and clear eligibility traces.
    /// Returns the number of synapses reset.
    pub fn reset_mapping_synapse_weights(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        weight: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            reset_mapping_synapse_weights(src_cortical_idx, dst_cortical_idx, weight)
        )
    }

    /// Remove pending delayed synaptic PSP and associative-memory schedule entries for these targets.
    pub fn scrub_synaptic_arrival_schedule_for_neuron_targets(
        &mut self,
        neuron_ids: &ahash::AHashSet<u32>,
    ) {
        dispatch_mut!(
            self,
            scrub_synaptic_arrival_schedule_for_neuron_targets(neuron_ids)
        )
    }

    /// Update postsynaptic potential (PSP) for all existing outgoing synapses
    /// from neurons in a given cortical area.
    ///
    /// Returns number of synapses updated.
    pub fn update_cortical_area_postsynaptic_current(
        &mut self,
        cortical_area: u32,
        postsynaptic_potential: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_cortical_area_postsynaptic_current(cortical_area, postsynaptic_potential)
        )
    }

    pub fn update_stdp_mapping_psp_for_source(
        &mut self,
        src_cortical_idx: u32,
        new_psp: f32,
    ) -> usize {
        dispatch_mut!(
            self,
            update_stdp_mapping_psp_for_source(src_cortical_idx, new_psp)
        )
    }

    pub fn sample_fire_queue(&mut self) -> Option<FireQueueSample> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.sample_fire_queue(),
            DynamicNPUGeneric::INT8(npu) => npu.sample_fire_queue(),
        }
    }

    pub fn force_sample_fire_queue(&mut self) -> Option<FireQueueSample> {
        dispatch_mut!(self, force_sample_fire_queue())
    }

    pub fn get_last_fcl_snapshot(&self) -> Vec<(feagi_npu_neural::types::NeuronId, f32)> {
        dispatch!(self, get_last_fcl_snapshot())
    }

    pub fn get_last_fcl_snapshot_with_cortical_idx(
        &self,
    ) -> core::result::Result<Vec<(feagi_npu_neural::types::NeuronId, u32, f32)>, FeagiError> {
        dispatch!(self, get_last_fcl_snapshot_with_cortical_idx())
    }

    pub fn inject_sensory_with_potentials(
        &mut self,
        neurons: &[(feagi_npu_neural::types::NeuronId, f32)],
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.inject_sensory_with_potentials(neurons),
            DynamicNPUGeneric::INT8(npu) => npu.inject_sensory_with_potentials(neurons),
        }
    }

    /// Stage a memory neuron injection (50_000_000+ IDs) to the next burst’s FCL.
    pub fn inject_memory_neuron_to_fcl(
        &mut self,
        neuron_id: u32,
        cortical_idx: u32,
        potential: f32,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.inject_memory_neuron_to_fcl(neuron_id, cortical_idx, potential)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.inject_memory_neuron_to_fcl(neuron_id, cortical_idx, potential)
            }
        }
    }

    pub fn inject_memory_neuron_to_fcl_with_kind(
        &mut self,
        neuron_id: u32,
        cortical_idx: u32,
        potential: f32,
        fire_kind: u8,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.inject_memory_neuron_to_fcl_with_kind(
                neuron_id,
                cortical_idx,
                potential,
                fire_kind,
            ),
            DynamicNPUGeneric::INT8(npu) => npu.inject_memory_neuron_to_fcl_with_kind(
                neuron_id,
                cortical_idx,
                potential,
                fire_kind,
            ),
        }
    }

    /// Register a dynamic (non-storage-backed) neuron’s cortical mapping (needed for memory neurons).
    pub fn register_dynamic_neuron_mapping(
        &mut self,
        neuron_id: u32,
        cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.register_dynamic_neuron_mapping(neuron_id, cortical_id)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.register_dynamic_neuron_mapping(neuron_id, cortical_id)
            }
        }
    }

    /// Register replay frames for a memory neuron (used when it fires via synapses).
    pub fn register_memory_replay_frames(
        &mut self,
        neuron_id: u32,
        frames: Vec<crate::npu::MemoryReplayFrame>,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.register_memory_replay_frames(neuron_id, frames),
            DynamicNPUGeneric::INT8(npu) => npu.register_memory_replay_frames(neuron_id, frames),
        }
    }

    /// Get stored replay frames for a memory neuron (for EMA averaging on reactivation).
    pub fn get_memory_replay_frames(
        &self,
        neuron_id: u32,
    ) -> Option<std::sync::Arc<Vec<crate::npu::MemoryReplayFrame>>> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.get_memory_replay_frames(neuron_id),
            DynamicNPUGeneric::INT8(npu) => npu.get_memory_replay_frames(neuron_id),
        }
    }

    /// Export all stored replay frames. The service layer keeps LTM ids only.
    pub fn export_memory_replay_frames(&self) -> Vec<(u32, Vec<crate::npu::MemoryReplayFrame>)> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.export_memory_replay_frames(),
            DynamicNPUGeneric::INT8(npu) => npu.export_memory_replay_frames(),
        }
    }

    /// Restore replay frames after connectome apply.
    pub fn restore_memory_replay_frames(
        &mut self,
        frames: &[(u32, Vec<crate::npu::MemoryReplayFrame>)],
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.restore_memory_replay_frames(frames),
            DynamicNPUGeneric::INT8(npu) => npu.restore_memory_replay_frames(frames),
        }
    }

    /// Query the replay twin registered for one memory/upstream pair.
    pub fn get_memory_twin_mapping(
        &self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
    ) -> Option<(u32, f32)> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.get_memory_twin_mapping(memory_area_idx, upstream_area_idx)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.get_memory_twin_mapping(memory_area_idx, upstream_area_idx)
            }
        }
    }

    /// Register the twin cortical area mapping for memory replay.
    pub fn register_memory_twin_mapping(
        &mut self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
        twin_area_idx: u32,
        potential: f32,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.register_memory_twin_mapping(
                memory_area_idx,
                upstream_area_idx,
                twin_area_idx,
                potential,
            ),
            DynamicNPUGeneric::INT8(npu) => npu.register_memory_twin_mapping(
                memory_area_idx,
                upstream_area_idx,
                twin_area_idx,
                potential,
            ),
        }
    }

    /// Queue a class-map stamp onto a twin for a future burst.
    pub fn schedule_replay_injection(
        &self,
        target_burst: u64,
        twin_area_idx: u32,
        coords: Vec<(u32, u32, u32)>,
        membrane_potentials: Option<Vec<f32>>,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.schedule_replay_injection(
                target_burst,
                twin_area_idx,
                coords,
                membrane_potentials,
            ),
            DynamicNPUGeneric::INT8(npu) => npu.schedule_replay_injection(
                target_burst,
                twin_area_idx,
                coords,
                membrane_potentials,
            ),
        }
    }

    /// Queue coords that fire on `target_burst` with exactly the given potentials.
    pub fn schedule_valued_force_fire(
        &self,
        target_burst: u64,
        area_idx: u32,
        coords: Vec<(u32, u32, u32)>,
        potentials: Vec<f32>,
    ) -> Result<()> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.schedule_valued_force_fire(target_burst, area_idx, coords, potentials)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.schedule_valued_force_fire(target_burst, area_idx, coords, potentials)
            }
        }
    }

    /// Answer delay (bursts) of each registered classifier error watch.
    pub fn classifier_error_watch_answer_delays(&self) -> Vec<u32> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.classifier_error_watch_answer_delays(),
            DynamicNPUGeneric::INT8(npu) => npu.classifier_error_watch_answer_delays(),
        }
    }

    /// Replace classifier error watches on the active NPU.
    pub fn set_classifier_error_watches(&self, watches: Vec<crate::npu::ClassifierErrorWatch>) {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.set_classifier_error_watches(watches),
            DynamicNPUGeneric::INT8(npu) => npu.set_classifier_error_watches(watches),
        }
    }

    /// Remove the replay target owned by one memory/upstream cortical-area pair.
    ///
    /// Returns `true` when a runtime replay route was present.
    pub fn unregister_memory_twin_mapping(
        &mut self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
    ) -> bool {
        dispatch_mut!(
            self,
            unregister_memory_twin_mapping(memory_area_idx, upstream_area_idx)
        )
    }

    pub fn configure_fire_ledger_window(
        &mut self,
        cortical_idx: u32,
        window_size: usize,
    ) -> Result<()> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.configure_fire_ledger_window(cortical_idx, window_size)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.configure_fire_ledger_window(cortical_idx, window_size)
            }
        }
    }

    pub fn get_all_fire_ledger_configs(&self) -> Vec<(u32, usize)> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.get_all_fire_ledger_configs(),
            DynamicNPUGeneric::INT8(npu) => npu.get_all_fire_ledger_configs(),
        }
    }

    pub fn enable_fire_ledger_mp_archival(&mut self, cortical_idx: u32) -> Result<()> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.enable_fire_ledger_mp_archival(cortical_idx),
            DynamicNPUGeneric::INT8(npu) => npu.enable_fire_ledger_mp_archival(cortical_idx),
        }
    }

    pub fn get_fire_ledger_dense_window_mp(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, ahash::AHashMap<u32, f32>)>> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.get_fire_ledger_dense_window_mp(cortical_idx, end_timestep, depth)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.get_fire_ledger_dense_window_mp(cortical_idx, end_timestep, depth)
            }
        }
    }

    pub fn configure_episodic_memory_fire_ledger_window(
        &mut self,
        cortical_idx: u32,
        window_size: usize,
    ) -> Result<()> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.configure_episodic_memory_fire_ledger_window(cortical_idx, window_size)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.configure_episodic_memory_fire_ledger_window(cortical_idx, window_size)
            }
        }
    }

    pub fn get_episodic_memory_fire_ledger_recent_frames(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<(u64, roaring::RoaringBitmap)>> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.get_episodic_memory_fire_ledger_recent_frames(cortical_idx, max_depth)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.get_episodic_memory_fire_ledger_recent_frames(cortical_idx, max_depth)
            }
        }
    }

    pub fn get_episodic_memory_fire_ledger_window_size(&self, cortical_idx: u32) -> Result<usize> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.get_episodic_memory_fire_ledger_window_size(cortical_idx)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.get_episodic_memory_fire_ledger_window_size(cortical_idx)
            }
        }
    }

    pub fn get_episodic_memory_fire_ledger_dense_window_bitmaps(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, roaring::RoaringBitmap)>> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu
                .get_episodic_memory_fire_ledger_dense_window_bitmaps(
                    cortical_idx,
                    end_timestep,
                    depth,
                ),
            DynamicNPUGeneric::INT8(npu) => npu
                .get_episodic_memory_fire_ledger_dense_window_bitmaps(
                    cortical_idx,
                    end_timestep,
                    depth,
                ),
        }
    }

    pub fn get_all_episodic_memory_fire_ledger_configs(&self) -> Vec<(u32, usize)> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.get_all_episodic_memory_fire_ledger_configs(),
            DynamicNPUGeneric::INT8(npu) => npu.get_all_episodic_memory_fire_ledger_configs(),
        }
    }

    pub fn set_memory_associative_lif_params(
        &mut self,
        cortical_idx: u32,
        params: crate::MemoryAssociativeLifParams,
    ) {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.set_memory_associative_lif_params(cortical_idx, params)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.set_memory_associative_lif_params(cortical_idx, params)
            }
        }
    }

    pub fn get_memory_associative_lif_params(
        &self,
        cortical_idx: u32,
    ) -> Option<crate::MemoryAssociativeLifParams> {
        match self {
            DynamicNPUGeneric::F32(npu) => npu.get_memory_associative_lif_params(cortical_idx),
            DynamicNPUGeneric::INT8(npu) => npu.get_memory_associative_lif_params(cortical_idx),
        }
    }

    /// See [`crate::npu::RustNPU::fired_neuron_ids_if_queue_timestep`].
    pub fn fired_neuron_ids_if_queue_timestep(
        &self,
        cortical_idx: u32,
        timestep: u64,
    ) -> Option<Vec<u32>> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.fired_neuron_ids_if_queue_timestep(cortical_idx, timestep)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.fired_neuron_ids_if_queue_timestep(cortical_idx, timestep)
            }
        }
    }

    /// Most recent FireLedger frames of a tracked area (oldest first, at most `max_depth`).
    pub fn get_fire_ledger_recent_frames(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<(u64, roaring::RoaringBitmap)>> {
        dispatch!(self, get_fire_ledger_recent_frames(cortical_idx, max_depth))
    }

    /// Most recent FireLedger frames with each fired id's stored fire kind (oldest first).
    pub fn get_fire_ledger_recent_frames_with_kinds(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<crate::fire_ledger::LedgerFrame>> {
        dispatch!(
            self,
            get_fire_ledger_recent_frames_with_kinds(cortical_idx, max_depth)
        )
    }

    /// Stop tracking a cortical area in the FireLedger. Returns whether it was tracked.
    pub fn untrack_fire_ledger_area(&mut self, cortical_idx: u32) -> bool {
        dispatch_mut!(self, untrack_fire_ledger_area(cortical_idx))
    }

    /// Tracked FireLedger window of one area; error when untracked.
    pub fn get_fire_ledger_window_size(&self, cortical_idx: u32) -> Result<usize> {
        dispatch!(self, get_fire_ledger_window_size(cortical_idx))
    }

    /// Get a dense, burst-aligned window of firing history as RoaringBitmaps.
    pub fn get_fire_ledger_dense_window_bitmaps(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, roaring::RoaringBitmap)>> {
        match self {
            DynamicNPUGeneric::F32(npu) => {
                npu.get_fire_ledger_dense_window_bitmaps(cortical_idx, end_timestep, depth)
            }
            DynamicNPUGeneric::INT8(npu) => {
                npu.get_fire_ledger_dense_window_bitmaps(cortical_idx, end_timestep, depth)
            }
        }
    }

    pub fn batch_get_neuron_ids_from_coordinates(
        &self,
        area_id: u32,
        coords: &[(u32, u32, u32)],
    ) -> Vec<feagi_npu_neural::types::NeuronId> {
        dispatch!(self, batch_get_neuron_ids_from_coordinates(area_id, coords))
    }

    /// Batch coordinate lookup preserving indices - returns Option<NeuronId> for each input coordinate
    /// This preserves the index mapping (None if neuron not found at that coordinate)
    pub fn batch_get_neuron_ids_from_coordinates_with_none(
        &self,
        area_id: u32,
        coords: &[(u32, u32, u32)],
    ) -> Vec<Option<feagi_npu_neural::types::NeuronId>> {
        dispatch!(
            self,
            batch_get_neuron_ids_from_coordinates_with_none(area_id, coords)
        )
    }

    pub fn get_registered_cortical_area_count(&self) -> usize {
        dispatch!(self, get_registered_cortical_area_count())
    }

    pub fn is_genome_loaded(&self) -> bool {
        dispatch!(self, is_genome_loaded())
    }

    pub fn get_power_amount(&self) -> f32 {
        dispatch!(self, get_power_amount())
    }

    /// Rename cortical areas in place (see `RustNPU::rename_cortical_areas`).
    pub fn rename_cortical_areas(
        &mut self,
        renames: &[(
            feagi_structures::genomic::cortical_area::CorticalID,
            feagi_structures::genomic::cortical_area::CorticalID,
        )],
    ) -> std::result::Result<(), String> {
        dispatch_mut!(self, rename_cortical_areas(renames))
    }

    pub fn neuron_count(&self) -> usize {
        dispatch!(self, get_neuron_count())
    }

    pub fn set_psp_uniform_distribution_flags(
        &mut self,
        flags: ahash::AHashMap<feagi_structures::genomic::cortical_area::CorticalID, bool>,
    ) {
        dispatch_mut!(self, set_psp_uniform_distribution_flags(flags))
    }

    pub fn set_psp_uniform_distribution_flag(
        &mut self,
        cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        enabled: bool,
    ) {
        dispatch_mut!(
            self,
            set_psp_uniform_distribution_flag(cortical_id, enabled)
        )
    }

    pub fn set_postsynaptic_current_flags(
        &mut self,
        flags: ahash::AHashMap<feagi_structures::genomic::cortical_area::CorticalID, f32>,
    ) {
        dispatch_mut!(self, set_postsynaptic_current_flags(flags))
    }

    pub fn set_postsynaptic_current_flag(
        &mut self,
        cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        postsynaptic: f32,
    ) {
        dispatch_mut!(
            self,
            set_postsynaptic_current_flag(cortical_id, postsynaptic)
        )
    }

    pub fn set_mp_driven_psp_flags(
        &mut self,
        flags: ahash::AHashMap<feagi_structures::genomic::cortical_area::CorticalID, bool>,
    ) {
        dispatch_mut!(self, set_mp_driven_psp_flags(flags))
    }

    pub fn set_mp_driven_psp_flag(
        &mut self,
        cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        enabled: bool,
    ) {
        dispatch_mut!(self, set_mp_driven_psp_flag(cortical_id, enabled))
    }

    pub fn set_degeneration_flags(
        &mut self,
        flags: ahash::AHashMap<feagi_structures::genomic::cortical_area::CorticalID, f32>,
    ) {
        dispatch_mut!(self, set_degeneration_flags(flags))
    }

    pub fn set_degeneration_flag(
        &mut self,
        cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        degeneration: f32,
    ) {
        dispatch_mut!(self, set_degeneration_flag(cortical_id, degeneration))
    }
}

// ============================================================================
// Backward Compatibility: StdRuntime + CPUBackend Convenience Methods
// ============================================================================

#[cfg(test)]
impl DynamicNPUGeneric<feagi_npu_runtime::StdRuntime, CPUBackend> {
    /// Create new f32 NPU with StdRuntime and CPUBackend (backward compatible)
    ///
    /// # Deprecation Notice
    /// This is a convenience method for backward compatibility.
    /// New code should use the generic `DynamicNPUGeneric::new_f32()` and pass runtime/backend explicitly.
    pub fn new_f32_std_cpu(
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        Self::new_f32(
            StdRuntime::new(),
            CPUBackend::new(),
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )
    }

    /// Create new INT8 NPU with StdRuntime and CPUBackend (backward compatible)
    ///
    /// # Deprecation Notice
    /// This is a convenience method for backward compatibility.
    /// New code should use the generic `DynamicNPUGeneric::new_int8()` and pass runtime/backend explicitly.
    pub fn new_int8_std_cpu(
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        Self::new_int8(
            StdRuntime::new(),
            CPUBackend::new(),
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )
    }
}
