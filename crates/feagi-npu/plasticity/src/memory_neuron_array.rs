// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*
 * Copyright 2025 Neuraville Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 */

//! Memory Neuron Array - Structure of Arrays for memory neurons with lifecycle management
//!
//! High-performance SoA implementation optimized for:
//! - SIMD-friendly vectorized operations
//! - Rust/RTOS compatibility
//! - Thread-safe operations
//! - Efficient memory management with index reuse

use crate::neuron_id_manager::{AllocationStats, NeuronIdManager};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// What a memory area does when it cannot get a slot for a new neuron.
///
/// A slot is missing when the area is at its `memory_neuron_cap` or the shared pool is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LtmEviction {
    /// Free a slot by evicting one neuron (lowest-lifespan short-term first, otherwise the
    /// least recently activated long-term neuron), then create.
    #[default]
    Lru,
    /// Never evict for this area: creation fails when no slot is free, and the area's own
    /// neurons are never chosen as victims for other areas.
    None,
}

impl LtmEviction {
    /// Genome / REST spelling: `"lru"` or `"none"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            LtmEviction::Lru => "lru",
            LtmEviction::None => "none",
        }
    }

    /// Parse the genome / REST spelling (case-insensitive). Unknown text is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "lru" => Some(LtmEviction::Lru),
            "none" => Some(LtmEviction::None),
            _ => None,
        }
    }
}

/// Memory neuron lifecycle configuration
#[derive(Debug, Clone, Copy)]
pub struct MemoryNeuronLifecycleConfig {
    /// Initial lifespan in bursts
    pub initial_lifespan: u32,

    /// Lifespan growth per reactivation
    pub lifespan_growth_rate: f32,

    /// Lifespan threshold for long-term memory conversion
    pub longterm_threshold: u32,

    /// Maximum reactivations before forced LTM
    pub max_reactivations: u32,

    /// Most memory neurons (short-term plus long-term) this area may hold. `0` means no
    /// per-area cap; only the shared pool limits the area.
    ///
    /// Lowering the cap below the area's current neuron count does not evict anything
    /// immediately. Each later creation evicts one neuron (when `ltm_eviction` is `Lru`),
    /// so the count falls toward the cap only as new patterns arrive.
    pub memory_neuron_cap: u32,

    /// Behavior when the area cap or the shared pool leaves no free slot for a new neuron.
    pub ltm_eviction: LtmEviction,
}

impl Default for MemoryNeuronLifecycleConfig {
    fn default() -> Self {
        Self {
            initial_lifespan: 20,
            lifespan_growth_rate: 3.0,
            longterm_threshold: 100,
            max_reactivations: 1000,
            memory_neuron_cap: 0,
            ltm_eviction: LtmEviction::Lru,
        }
    }
}

/// Result of [`MemoryNeuronArray::boost_lifespan_by_id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifespanBoost {
    /// The id is unknown or the neuron expired.
    NotActive,
    /// The neuron was already long-term; nothing changed.
    AlreadyLongTerm,
    /// The lifespan grew; the usual conversion applies when it reaches the threshold.
    Boosted,
    /// The neuron (slot index) became long-term now.
    BecameLongTerm(usize),
}

/// Why a memory neuron left the array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryNeuronRemovalReason {
    /// Short-term lifespan reached zero.
    Expired,
    /// Evicted to make room for a new neuron (area cap or full pool).
    Evicted,
    /// Removed because its area's pattern shape (temporal depth, episodic upstream set or MP
    /// encoding mode) changed and the neuron no longer fits.
    ShapeChanged,
    /// Removed on explicit request (delete by id), not by the lifecycle.
    Requested,
    /// An episode neuron removed because one of its member states left the array.
    MemberRemoved,
}

/// A memory neuron that left the array and whose NPU-side footprint still has to be removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedMemoryNeuron {
    pub neuron_id: u32,
    pub area_idx: u32,
    pub was_longterm: bool,
    pub reason: MemoryNeuronRemovalReason,
    /// False for a record dropped during an LTM restore: it never entered the per-area
    /// stats, so removing it must not subtract from them.
    pub counted_in_stats: bool,
}

/// Per-area eviction policy the array applies when it picks a victim in that area.
#[derive(Debug, Clone, Copy)]
struct AreaEvictionPolicy {
    eviction: LtmEviction,
}

/// One bucketed MP change of an upstream neuron: `(neuron id, bucket)`.
pub type ChangeEntry = (u32, i64);

/// The MP changes that formed a change-encoded memory neuron, by upstream neuron id.
///
/// Pattern hashes of change-encoded memories are over `(upstream neuron id, bucket)` pairs.
/// The ids are taken as encoded, with no lookup, at neuron creation. A connectome export
/// resolves them to voxel position and in-voxel ordinal, because ids do not survive a lite
/// rebuild. This is not a replay frame: change-encoded memories never replay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryChangeRecord {
    /// Upstream cortical indexes in the order they were hashed (ascending).
    pub upstream_areas: Vec<u32>,
    /// `steps[step][upstream position]`, oldest step first. Empty entries are kept.
    pub steps: Vec<Vec<Vec<ChangeEntry>>>,
}

/// Snapshot of a single memory neuron for API / inspection (plasticity array only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryNeuronDetail {
    pub neuron_id: u32,
    pub cortical_area_idx: u32,
    pub pattern_hash: Option<u64>,
    pub is_longterm_memory: bool,
    pub is_active: bool,
    pub lifespan_current: u32,
    pub lifespan_initial: u32,
    pub lifespan_growth_rate: f32,
    pub creation_burst: u64,
    pub last_activation_burst: u64,
    pub activation_count: u32,
    /// Local occupancy hash used by `episodic_scan`. Independent of `pattern_hash`.
    #[serde(default)]
    pub spatial_signature: Option<u64>,
    /// Class channels bound from the partner class memory area.
    #[serde(default)]
    pub class_channels: Vec<u32>,
    /// Associative weight of each bound class channel. Absent weights are unset.
    #[serde(default)]
    pub class_channel_weights: Vec<(u32, f32)>,
    /// Change record (by neuron id) of a change-encoded neuron that has one.
    #[serde(default)]
    pub change_record: Option<MemoryChangeRecord>,
    /// Ordered member states of an episode neuron (`memory.capture`); empty for a state.
    #[serde(default)]
    pub episode_members: Vec<u32>,
}

impl MemoryNeuronDetail {
    /// An episode neuron has an ordered member list; a state has none.
    pub fn is_episode(&self) -> bool {
        !self.episode_members.is_empty()
    }
}

/// Seed of the hash that identifies an episode neuron (its ordered member ids). It differs from
/// the seed of window pattern hashes, which share `pattern_hash_to_index`.
pub const EPISODE_HASH_SEED: u64 = 0x4550_4953_4f44_4531;

/// Identity hash of an episode: its ordered member neuron ids under [`EPISODE_HASH_SEED`].
pub fn episode_pattern_hash(members: &[u32]) -> u64 {
    let mut bytes = Vec::with_capacity(members.len() * 4);
    for id in members {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    xxhash_rust::xxh64::xxh64(&bytes, EPISODE_HASH_SEED)
}

/// What creating an episode neuron did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodeCreate {
    /// A new episode neuron (slot index).
    Created(usize),
    /// The same member list already had one: it was reactivated (slot index).
    Reactivated(usize),
    /// The hash matched a neuron with a different member list (or no list): nothing was made.
    HashMismatch,
    /// A member is not an active memory neuron of the area: nothing was made.
    MemberGone,
    /// No room, and the only victims would be the episode's own members: nothing was made.
    NoRoom,
}

/// Memory neuron array statistics
#[derive(Debug, Clone, Default)]
pub struct MemoryNeuronStats {
    pub total_capacity: usize,
    pub active_neurons: usize,
    pub longterm_neurons: usize,
    pub dead_neurons: usize,
    pub reusable_indices: usize,
    pub memory_usage_bytes: usize,
    pub avg_lifespan: f64,
    pub avg_activation_count: f64,
}

/// Strength of a memory neuron as the next step of a replayed episode; `Ord` compares the
/// fields in the order of the successor rule, so the strongest successor sorts last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SuccessorStrength {
    pub long_term: bool,
    pub lifespan_current: u32,
    pub activation_count: u32,
    pub last_activation_burst: u64,
}

/// High-performance Structure of Arrays for memory neurons
pub struct MemoryNeuronArray {
    capacity: usize,

    // Core neuron properties (SoA layout)
    neuron_ids: Vec<u32>,
    /// Global neuron id -> slot index, for active neurons only. Kept exact on every
    /// path that assigns or frees a slot.
    neuron_id_to_index: HashMap<u32, usize>,
    cortical_area_ids: Vec<u32>,
    is_active: Vec<bool>,

    // Lifecycle management
    lifespan_current: Vec<u32>,
    lifespan_initial: Vec<u32>,
    lifespan_growth_rate: Vec<f32>,
    is_longterm_memory: Vec<bool>,

    // Temporal tracking
    creation_burst: Vec<u64>,
    last_activation_burst: Vec<u64>,
    /// Burst of the last chain or associative recall. Forget is the only reader.
    /// Writers run only while some area subscribes to `memory.forget`. Filled with 0.
    last_recall_burst: Vec<u64>,
    activation_count: Vec<u32>,

    // Pattern association (xxHash64 for fast, deterministic pattern identification).
    // Keyed by (cortical_area_id, hash): memory areas fed the same upstream pattern
    // compute the same hash but each owns an independent neuron.
    pattern_hash_to_index: HashMap<(u32, u64), usize>,
    index_to_pattern_hash: HashMap<usize, u64>,

    // Index management
    next_available_index: usize,
    reusable_indices: HashSet<usize>,

    // Area-specific tracking
    area_neuron_indices: HashMap<u32, HashSet<usize>>,

    // Scan sidecar: local occupancy hash and bound class channels.
    spatial_signature: HashMap<usize, u64>,
    class_channels: HashMap<usize, HashSet<u32>>,
    /// Associative weight for each bound class channel while reward training is on.
    class_channel_weights: HashMap<usize, HashMap<u32, f32>>,
    /// Change records (by upstream neuron id) of change-encoded neurons.
    change_records: HashMap<usize, MemoryChangeRecord>,
    /// Ordered member ids of each episode neuron slot (`memory.capture`).
    episode_members: HashMap<usize, Vec<u32>>,
    /// Episode neuron ids that list a member id, so a member's death finds them at once.
    episodes_of_member: HashMap<u32, Vec<u32>>,
    /// Decisions waiting for a later answer, and which pattern was already corrected.
    presentation_ledger: crate::classifier_reward::PresentationLedger,
    /// LTM-only index: (cortical_area_idx, spatial_signature) -> neuron indices.
    spatial_ltm_index: HashMap<(u32, u64), Vec<usize>>,

    // Neuron ID manager
    id_manager: NeuronIdManager,

    // ---- Eviction bookkeeping ----
    /// Eviction policy per area, set by the service when an area is registered.
    area_policies: HashMap<u32, AreaEvictionPolicy>,
    /// Per-area `memory_neuron_cap` known to the array; used only to trim an LTM restore.
    area_caps: HashMap<u32, u32>,
    /// Short-term neurons per area ordered by `(lifespan_current + age_epoch, slot)`.
    /// `age_epoch` rises by one per aging pass, so a neuron that ages in step keeps a
    /// constant key and only neurons skipped by a pass are re-keyed.
    stm_order: HashMap<u32, BTreeSet<(u64, usize)>>,
    /// Long-term neurons per area ordered by `(last_activation_burst, slot)`.
    ltm_order: HashMap<u32, BTreeSet<(u64, usize)>>,
    /// Key under which each slot sits in `stm_order` / `ltm_order`.
    order_key: Vec<u64>,
    age_epoch: u64,
    /// Active neurons across all areas (pool occupancy).
    active_count: usize,
    /// Active long-term neurons across all areas.
    ltm_count: usize,
    /// Neurons removed since the last drain, waiting for NPU-side cleanup.
    removed: Vec<RemovedMemoryNeuron>,
    /// Reactivations per area index since the last drain (every match of an existing neuron).
    reactivated: HashMap<u32, usize>,
}

/// One area's `memory.forget` for this plasticity pass.
///
/// `demoted` is filled by the age pass. The map that carries these values is the only counter.
#[derive(Debug, Clone, Copy)]
pub struct ForgetAreaApply {
    pub signal: f32,
    pub window: u32,
    pub demoted: usize,
}

impl MemoryNeuronArray {
    /// Create a new memory neuron array
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            neuron_ids: vec![0; capacity],
            neuron_id_to_index: HashMap::new(),
            cortical_area_ids: vec![0; capacity],
            is_active: vec![false; capacity],
            lifespan_current: vec![0; capacity],
            lifespan_initial: vec![0; capacity],
            lifespan_growth_rate: vec![0.0; capacity],
            is_longterm_memory: vec![false; capacity],
            creation_burst: vec![0; capacity],
            last_activation_burst: vec![0; capacity],
            last_recall_burst: vec![0; capacity],
            activation_count: vec![0; capacity],
            pattern_hash_to_index: HashMap::new(),
            index_to_pattern_hash: HashMap::new(),
            next_available_index: 0,
            reusable_indices: HashSet::new(),
            area_neuron_indices: HashMap::new(),
            spatial_signature: HashMap::new(),
            class_channels: HashMap::new(),
            class_channel_weights: HashMap::new(),
            change_records: HashMap::new(),
            episode_members: HashMap::new(),
            episodes_of_member: HashMap::new(),
            presentation_ledger: crate::classifier_reward::PresentationLedger::default(),
            spatial_ltm_index: HashMap::new(),
            id_manager: NeuronIdManager::new(),
            area_policies: HashMap::new(),
            area_caps: HashMap::new(),
            stm_order: HashMap::new(),
            ltm_order: HashMap::new(),
            order_key: vec![0; capacity],
            age_epoch: 0,
            active_count: 0,
            ltm_count: 0,
            removed: Vec::new(),
            reactivated: HashMap::new(),
        }
    }

    /// Set the eviction policy used when this array picks a victim inside `area_idx`.
    pub fn set_area_eviction(&mut self, area_idx: u32, eviction: LtmEviction) {
        self.area_policies
            .insert(area_idx, AreaEvictionPolicy { eviction });
    }

    /// Record an area's `memory_neuron_cap` (0 = none) so an LTM restore can honor it.
    /// Creation reads the cap from the config passed to [`Self::create_memory_neuron`].
    pub fn set_area_cap(&mut self, area_idx: u32, cap: u32) {
        self.area_caps.insert(area_idx, cap);
    }

    /// Forget every area's eviction policy and cap (registrations cleared).
    pub fn clear_all_area_policies(&mut self) {
        self.area_policies.clear();
        self.area_caps.clear();
    }

    /// Forget the eviction policy and cap for an area (area unregistered).
    pub fn clear_area_eviction(&mut self, area_idx: u32) {
        self.area_policies.remove(&area_idx);
        self.area_caps.remove(&area_idx);
    }

    fn area_eviction(&self, area_idx: u32) -> LtmEviction {
        self.area_policies
            .get(&area_idx)
            .map(|policy| policy.eviction)
            .unwrap_or_default()
    }

    /// Slots in the shared pool.
    pub fn pool_capacity(&self) -> usize {
        self.capacity
    }

    /// Active memory neurons across all areas.
    pub fn pool_in_use(&self) -> usize {
        self.active_count
    }

    /// Active long-term memory neurons across all areas.
    pub fn pool_ltm(&self) -> usize {
        self.ltm_count
    }

    /// Active neurons (short-term plus long-term) in one area.
    pub fn area_neuron_count(&self, area_idx: u32) -> usize {
        self.area_neuron_indices
            .get(&area_idx)
            .map_or(0, |indices| indices.len())
    }

    /// Take the neurons removed (expired or evicted) since the last call.
    ///
    /// The caller removes each neuron's NPU-side footprint (synapses, dynamic mapping,
    /// replay frames, activation records) and tells downstream consumers.
    pub fn drain_removed_neurons(&mut self) -> Vec<RemovedMemoryNeuron> {
        std::mem::take(&mut self.removed)
    }

    /// Take the per-area reactivation tallies recorded since the last call.
    pub fn drain_reactivations(&mut self) -> HashMap<u32, usize> {
        std::mem::take(&mut self.reactivated)
    }

    /// Area index of an active memory neuron, or `None` when the id is not an active one.
    pub fn active_neuron_area_idx(&self, neuron_id: u32) -> Option<u32> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        (self.is_valid_index(idx) && self.is_active[idx]).then(|| self.cortical_area_ids[idx])
    }

    fn pool_full(&self) -> bool {
        self.reusable_indices.is_empty() && self.next_available_index >= self.capacity
    }

    /// Put an active slot into its area's ordered index (short-term or long-term).
    fn order_insert(&mut self, idx: usize) {
        let area = self.cortical_area_ids[idx];
        if self.is_longterm_memory[idx] {
            let key = self.last_activation_burst[idx];
            self.order_key[idx] = key;
            self.ltm_order.entry(area).or_default().insert((key, idx));
        } else {
            let key = u64::from(self.lifespan_current[idx]).saturating_add(self.age_epoch);
            self.order_key[idx] = key;
            self.stm_order.entry(area).or_default().insert((key, idx));
        }
    }

    /// Take a slot out of its ordered index. Call before changing the fields the key uses.
    fn order_remove(&mut self, idx: usize) {
        let area = self.cortical_area_ids[idx];
        let key = self.order_key[idx];
        let table = if self.is_longterm_memory[idx] {
            &mut self.ltm_order
        } else {
            &mut self.stm_order
        };
        if let Some(set) = table.get_mut(&area) {
            set.remove(&(key, idx));
            if set.is_empty() {
                table.remove(&area);
            }
        }
    }

    /// Mark an active short-term slot long-term and move it between indexes.
    fn convert_to_longterm(&mut self, idx: usize) {
        self.order_remove(idx);
        self.is_longterm_memory[idx] = true;
        self.ltm_count += 1;
        self.order_insert(idx);
        self.index_spatial_ltm(idx);
    }

    /// The lru-policy area holding the most neurons; ties go to the lowest area idx.
    /// `creator` uses `creator_policy` because the stored policy may lag its config.
    fn most_populated_lru_area(
        &self,
        creator: u32,
        creator_policy: LtmEviction,
        frozen_areas: &HashSet<u32>,
    ) -> Option<u32> {
        let mut best: Option<(usize, u32)> = None;
        for (&area, indices) in &self.area_neuron_indices {
            let count = indices.len();
            if count == 0 || frozen_areas.contains(&area) {
                continue;
            }
            let policy = if area == creator {
                creator_policy
            } else {
                self.area_eviction(area)
            };
            if policy != LtmEviction::Lru {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_count, best_area)) => {
                    count > best_count || (count == best_count && area < best_area)
                }
            };
            if better {
                best = Some((count, area));
            }
        }
        best.map(|(_, area)| area)
    }

    /// Victim inside one area: lowest-lifespan short-term first, otherwise the least
    /// recently activated long-term neuron. Neurons created or reactivated in
    /// `current_burst` are never chosen.
    fn pick_victim(&self, area: u32, current_burst: u64) -> Option<usize> {
        let evictable = |idx: usize| self.last_activation_burst[idx] != current_burst;
        if let Some(set) = self.stm_order.get(&area) {
            if let Some(&(_, idx)) = set.iter().find(|&&(_, idx)| evictable(idx)) {
                return Some(idx);
            }
        }
        self.ltm_order
            .get(&area)?
            .iter()
            .find(|&&(_, idx)| evictable(idx))
            .map(|&(_, idx)| idx)
    }

    /// Like [`Self::pick_victim`], but never a neuron whose id is in `protected`.
    fn pick_victim_except(
        &self,
        area: u32,
        current_burst: u64,
        protected: &HashSet<u32>,
    ) -> Option<usize> {
        let evictable = |idx: usize| {
            self.last_activation_burst[idx] != current_burst
                && !protected.contains(&self.neuron_ids[idx])
        };
        if let Some(set) = self.stm_order.get(&area) {
            if let Some(&(_, idx)) = set.iter().find(|&&(_, idx)| evictable(idx)) {
                return Some(idx);
            }
        }
        self.ltm_order
            .get(&area)?
            .iter()
            .find(|&&(_, idx)| evictable(idx))
            .map(|&(_, idx)| idx)
    }

    /// Remove an active neuron to free its slot and record it for NPU-side cleanup.
    fn evict_neuron(&mut self, idx: usize) {
        self.remove_neuron(idx, MemoryNeuronRemovalReason::Evicted);
    }

    /// Remove active neurons by id and record each for NPU-side cleanup. Returns how many were
    /// removed; ids that are not active memory neurons are ignored.
    pub fn remove_neurons_by_id(
        &mut self,
        neuron_ids: &[u32],
        reason: MemoryNeuronRemovalReason,
    ) -> usize {
        let mut removed = 0;
        for &neuron_id in neuron_ids {
            if let Some(idx) = self.find_neuron_index_by_global_id(neuron_id) {
                if self.is_valid_index(idx) && self.is_active[idx] {
                    self.remove_neuron(idx, reason);
                    removed += 1;
                }
            }
        }
        removed
    }

    fn remove_neuron(&mut self, idx: usize, reason: MemoryNeuronRemovalReason) {
        let record = RemovedMemoryNeuron {
            neuron_id: self.neuron_ids[idx],
            area_idx: self.cortical_area_ids[idx],
            was_longterm: self.is_longterm_memory[idx],
            reason,
            counted_in_stats: true,
        };
        self.is_active[idx] = false;
        self.cleanup_dead_neuron_internal(idx);
        self.removed.push(record);
    }

    /// Create a new memory neuron.
    ///
    /// A pattern the area already holds reactivates its neuron. A new pattern needs a free
    /// slot. When the area is at `config.memory_neuron_cap` (cap > 0) the area's own
    /// neuron is evicted; when the shared pool is full the victim is the `Lru` area holding
    /// the most neurons (ties: lowest area idx; the creating area may be chosen). With
    /// `config.ltm_eviction == None`, or when no victim exists, nothing is evicted and the
    /// call returns `None`. Evicted neurons are recorded for [`Self::drain_removed_neurons`].
    pub fn create_memory_neuron(
        &mut self,
        pattern_hash: u64,
        cortical_area_id: u32,
        current_burst: u64,
        config: &MemoryNeuronLifecycleConfig,
    ) -> Option<usize> {
        self.create_memory_neuron_except(
            pattern_hash,
            cortical_area_id,
            current_burst,
            config,
            &HashSet::new(),
        )
    }

    /// Like [`Self::create_memory_neuron`], but neurons in `frozen_areas` are never evicted
    /// (neither as the pool-full victim area nor as the creating area's own cap victim), and
    /// a reactivation inside a frozen area only counts, it does not change the neuron.
    pub fn create_memory_neuron_except(
        &mut self,
        pattern_hash: u64,
        cortical_area_id: u32,
        current_burst: u64,
        config: &MemoryNeuronLifecycleConfig,
        frozen_areas: &HashSet<u32>,
    ) -> Option<usize> {
        // Check if pattern already exists in this area
        if let Some(&existing_idx) = self
            .pattern_hash_to_index
            .get(&(cortical_area_id, pattern_hash))
        {
            if self.is_active[existing_idx] {
                // Reactivate existing neuron instead
                if frozen_areas.contains(&cortical_area_id) {
                    return self
                        .note_frozen_reactivation(existing_idx)
                        .then_some(existing_idx);
                }
                return self.reactivate_memory_neuron_internal(existing_idx, current_burst);
            }
        }

        // Free a slot by eviction when the area is at its cap or the pool is full.
        let area_at_cap = config.memory_neuron_cap > 0
            && self.area_neuron_count(cortical_area_id) >= config.memory_neuron_cap as usize;
        if area_at_cap || self.pool_full() {
            if config.ltm_eviction == LtmEviction::None {
                return None;
            }
            let victim_area = if area_at_cap {
                cortical_area_id
            } else {
                self.most_populated_lru_area(cortical_area_id, config.ltm_eviction, frozen_areas)?
            };
            if frozen_areas.contains(&victim_area) {
                return None;
            }
            let victim = self.pick_victim(victim_area, current_burst)?;
            self.evict_neuron(victim);
        }

        self.allocate_slot(pattern_hash, cortical_area_id, current_burst, config)
    }

    /// Take a slot and an id for a new neuron of `pattern_hash` and initialise its lifecycle.
    /// The caller has already made room.
    fn allocate_slot(
        &mut self,
        pattern_hash: u64,
        cortical_area_id: u32,
        current_burst: u64,
        config: &MemoryNeuronLifecycleConfig,
    ) -> Option<usize> {
        // Get neuron index (reuse or allocate new)
        let neuron_idx = self.get_available_index_internal()?;

        // Allocate global neuron ID. A failure returns the slot instead of leaking it.
        let Some(neuron_id) = self.id_manager.allocate_memory_neuron_id() else {
            self.reusable_indices.insert(neuron_idx);
            return None;
        };

        // Initialize neuron properties
        self.neuron_ids[neuron_idx] = neuron_id;
        self.neuron_id_to_index.insert(neuron_id, neuron_idx);
        self.cortical_area_ids[neuron_idx] = cortical_area_id;
        self.is_active[neuron_idx] = true;

        // Initialize lifecycle
        self.lifespan_current[neuron_idx] = config.initial_lifespan;
        self.lifespan_initial[neuron_idx] = config.initial_lifespan;
        self.lifespan_growth_rate[neuron_idx] = config.lifespan_growth_rate;
        self.is_longterm_memory[neuron_idx] = false;

        // Initialize temporal tracking
        self.creation_burst[neuron_idx] = current_burst;
        self.last_activation_burst[neuron_idx] = current_burst;
        self.last_recall_burst[neuron_idx] = 0;
        self.activation_count[neuron_idx] = 1;

        // Register pattern association
        self.pattern_hash_to_index
            .insert((cortical_area_id, pattern_hash), neuron_idx);
        self.index_to_pattern_hash.insert(neuron_idx, pattern_hash);

        // Add to area tracking
        self.area_neuron_indices
            .entry(cortical_area_id)
            .or_default()
            .insert(neuron_idx);
        self.active_count += 1;
        self.order_insert(neuron_idx);

        Some(neuron_idx)
    }

    /// Count a reactivation in a frozen area without changing the neuron: its activation
    /// count, last-activation burst and lifespan stay as they are. Returns `false` when the
    /// index is not an active neuron.
    pub fn note_frozen_reactivation(&mut self, neuron_idx: usize) -> bool {
        if !self.is_valid_index(neuron_idx) || !self.is_active[neuron_idx] {
            return false;
        }
        *self
            .reactivated
            .entry(self.cortical_area_ids[neuron_idx])
            .or_default() += 1;
        true
    }

    /// Reactivate an existing memory neuron
    pub fn reactivate_memory_neuron(&mut self, neuron_idx: usize, current_burst: u64) -> bool {
        self.reactivate_memory_neuron_internal(neuron_idx, current_burst)
            .is_some()
    }

    /// Internal reactivate that returns Option<usize> for compatibility
    fn reactivate_memory_neuron_internal(
        &mut self,
        neuron_idx: usize,
        current_burst: u64,
    ) -> Option<usize> {
        if !self.is_valid_index(neuron_idx) || !self.is_active[neuron_idx] {
            return None;
        }

        // Both ordered indexes key on fields this call changes.
        self.order_remove(neuron_idx);

        // Update activation tracking
        self.last_activation_burst[neuron_idx] = current_burst;
        self.activation_count[neuron_idx] += 1;
        *self
            .reactivated
            .entry(self.cortical_area_ids[neuron_idx])
            .or_default() += 1;

        // Grow lifespan if not long-term memory
        if !self.is_longterm_memory[neuron_idx] {
            let current_lifespan = self.lifespan_current[neuron_idx];
            let growth = self.lifespan_growth_rate[neuron_idx] as u32;
            self.lifespan_current[neuron_idx] = current_lifespan.saturating_add(growth);
        }

        self.order_insert(neuron_idx);
        Some(neuron_idx)
    }

    /// Age short-term memory neurons that were not created or reactivated in `current_burst`.
    ///
    /// A neuron matched this burst keeps its full lifespan, so `init_lifespan` is the
    /// number of later bursts it survives unseen and each repeat adds the growth rate.
    pub fn age_memory_neurons(&mut self, current_burst: u64) -> Vec<usize> {
        self.age_memory_neurons_except(current_burst, &HashSet::new())
    }

    /// Like [`Self::age_memory_neurons`], but neurons in `frozen_areas` do not age: their
    /// lifespans, order keys and survival are left exactly as they are.
    pub fn age_memory_neurons_except(
        &mut self,
        current_burst: u64,
        frozen_areas: &HashSet<u32>,
    ) -> Vec<usize> {
        let n = self.next_available_index;
        if n == 0 {
            return Vec::new();
        }

        let mut died_indices = Vec::new();
        // Neurons matched this burst keep their lifespan while the epoch moves on.
        let mut skipped = Vec::new();

        // Age eligible neurons
        for i in 0..n {
            if self.is_active[i] && !self.is_longterm_memory[i] && self.lifespan_current[i] > 0 {
                // Frozen neurons do not age; like matched ones, their key rises with the epoch.
                if self.last_activation_burst[i] == current_burst
                    || (!frozen_areas.is_empty()
                        && frozen_areas.contains(&self.cortical_area_ids[i]))
                {
                    skipped.push(i);
                    continue;
                }
                self.lifespan_current[i] -= 1;

                // Check if neuron died
                if self.lifespan_current[i] == 0 {
                    self.is_active[i] = false;
                    died_indices.push(i);
                }
            }
        }

        // Clean up dead neurons after iteration
        for &i in &died_indices {
            self.removed.push(RemovedMemoryNeuron {
                neuron_id: self.neuron_ids[i],
                area_idx: self.cortical_area_ids[i],
                was_longterm: false,
                reason: MemoryNeuronRemovalReason::Expired,
                counted_in_stats: true,
            });
            self.cleanup_dead_neuron_internal(i);
        }

        // Every neuron that aged kept its key (lifespan fell as the epoch rose). The
        // skipped ones did not age, so their key rises with the epoch.
        for &i in &skipped {
            self.order_remove(i);
        }
        self.age_epoch += 1;
        for &i in &skipped {
            self.order_insert(i);
        }

        died_indices
    }

    /// Age like [`Self::age_memory_neurons_except`], and where `signal > 0` replace the −1 with
    /// forget loss and demote recently recalled long-term neurons.
    ///
    /// `signal <= 0` keeps the −1 path and does not demote, and does not read `last_recall_burst`.
    /// A neuron in `protected_ids` (promoted this pass, an open capture piece, an episode created
    /// this burst and its members) takes no loss and is not demoted.
    pub fn age_memory_neurons_with_forget(
        &mut self,
        current_burst: u64,
        frozen_areas: &HashSet<u32>,
        forget_by_area: &mut HashMap<u32, ForgetAreaApply>,
        protected_ids: &HashSet<u32>,
    ) -> Vec<usize> {
        let n = self.next_available_index;
        if n == 0 {
            return Vec::new();
        }
        let mut died_indices = Vec::new();
        let mut skipped = Vec::new();
        let mut demoted_areas: Vec<u32> = Vec::new();

        for i in 0..n {
            if !self.is_active[i] {
                continue;
            }
            let area = self.cortical_area_ids[i];
            let (signal, window) = forget_by_area
                .get(&area)
                .map(|apply| (apply.signal, apply.window))
                .unwrap_or((0.0, 0));
            let forget_on = signal > 0.0;
            let frozen = !frozen_areas.is_empty() && frozen_areas.contains(&area);

            if self.is_longterm_memory[i] {
                if !forget_on || frozen {
                    continue;
                }
                let neuron_id = self.neuron_ids[i];
                if protected_ids.contains(&neuron_id)
                    || self.last_activation_burst[i] == current_burst
                {
                    continue;
                }
                let recalled = self.last_recall_burst[i];
                // 0 is the prefilled "never recalled" column, not a recall on burst 0.
                let inside =
                    recalled > 0 && current_burst.saturating_sub(recalled) <= u64::from(window);
                if !inside {
                    continue;
                }
                let lifespan = feagi_structures::genomic::memory_forget_demoted_lifespan(
                    signal,
                    self.lifespan_initial[i],
                );
                self.demote_longterm_to_stm(i, lifespan);
                demoted_areas.push(area);
                skipped.push(i);
                continue;
            }

            if self.lifespan_current[i] == 0 {
                continue;
            }
            if self.last_activation_burst[i] == current_burst || frozen {
                skipped.push(i);
                continue;
            }
            if forget_on && protected_ids.contains(&self.neuron_ids[i]) {
                skipped.push(i);
                continue;
            }
            if forget_on {
                let loss =
                    feagi_structures::genomic::memory_forget_loss(signal, self.lifespan_current[i]);
                if loss != 1 {
                    self.order_remove(i);
                    self.lifespan_current[i] = self.lifespan_current[i].saturating_sub(loss);
                    if self.lifespan_current[i] == 0 {
                        self.is_active[i] = false;
                        died_indices.push(i);
                    } else {
                        skipped.push(i);
                    }
                    continue;
                }
            }
            self.lifespan_current[i] -= 1;
            if self.lifespan_current[i] == 0 {
                self.is_active[i] = false;
                died_indices.push(i);
            }
        }

        for &i in &died_indices {
            self.removed.push(RemovedMemoryNeuron {
                neuron_id: self.neuron_ids[i],
                area_idx: self.cortical_area_ids[i],
                was_longterm: false,
                reason: MemoryNeuronRemovalReason::Expired,
                counted_in_stats: true,
            });
            self.cleanup_dead_neuron_internal(i);
        }
        for &i in &skipped {
            self.order_remove(i);
        }
        self.age_epoch += 1;
        for &i in &skipped {
            self.order_insert(i);
        }
        for area in demoted_areas {
            if let Some(apply) = forget_by_area.get_mut(&area) {
                apply.demoted += 1;
            }
        }
        died_indices
    }

    /// Leave long-term memory. The caller re-keys the short-term order after the age epoch moves.
    fn demote_longterm_to_stm(&mut self, idx: usize, lifespan: u32) {
        self.order_remove(idx);
        if let Some(signature) = self.spatial_signature.get(&idx).copied() {
            self.remove_spatial_ltm_index(idx, signature);
        }
        self.is_longterm_memory[idx] = false;
        self.ltm_count = self.ltm_count.saturating_sub(1);
        self.lifespan_current[idx] = lifespan;
    }

    /// Stamp a chain or associative recall. No-op for an id that is not an active memory neuron.
    /// Does not touch lifespan or order keys.
    pub fn stamp_last_recall_burst(&mut self, neuron_id: u32, burst: u64) -> bool {
        let Some(idx) = self.find_neuron_index_by_global_id(neuron_id) else {
            return false;
        };
        if !self.is_valid_index(idx) || !self.is_active[idx] {
            return false;
        }
        self.last_recall_burst[idx] = burst;
        true
    }

    /// Last chain or associative recall burst, if `neuron_id` is an active memory neuron.
    pub fn last_recall_burst_of(&self, neuron_id: u32) -> Option<u64> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        (self.is_valid_index(idx) && self.is_active[idx]).then_some(self.last_recall_burst[idx])
    }

    /// Episode neurons created on `burst`, and their member ids.
    pub fn protect_fresh_episodes(&self, burst: u64, into: &mut HashSet<u32>) {
        for (&idx, members) in &self.episode_members {
            if self.is_valid_index(idx) && self.is_active[idx] && self.creation_burst[idx] == burst
            {
                into.insert(self.neuron_ids[idx]);
                into.extend(members.iter().copied());
            }
        }
    }

    /// Promote an active short-term neuron to long-term memory by global id.
    ///
    /// Uses the same conversion as `check_longterm_conversion`, so ordering indexes and
    /// long-term counts stay consistent. Returns the slot index when promoted, `None` when the
    /// id is not an active short-term memory neuron (unknown, expired, placeholder, or already
    /// long-term).
    pub fn promote_to_longterm_by_id(&mut self, neuron_id: u32) -> Option<usize> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        if !self.is_valid_index(idx) || !self.is_active[idx] || self.is_longterm_memory[idx] {
            return None;
        }
        if !self.episode_may_convert(idx) {
            return None;
        }
        self.convert_to_longterm(idx);
        Some(idx)
    }

    /// Boost an active short-term neuron's lifespan toward the long-term threshold by
    /// `magnitude_percent` of the remaining gap (rounded up). At 100 or more the neuron becomes
    /// long-term at once, through the same conversion as the lifespan path. A long-term neuron
    /// and an unknown or expired id are left alone.
    pub fn boost_lifespan_by_id(
        &mut self,
        neuron_id: u32,
        magnitude_percent: f32,
        longterm_threshold: u32,
    ) -> LifespanBoost {
        let Some(idx) = self.find_neuron_index_by_global_id(neuron_id) else {
            return LifespanBoost::NotActive;
        };
        if !self.is_valid_index(idx) || !self.is_active[idx] {
            return LifespanBoost::NotActive;
        }
        if self.is_longterm_memory[idx] {
            return LifespanBoost::AlreadyLongTerm;
        }
        let magnitude = magnitude_percent.clamp(0.0, 100.0);
        let current = self.lifespan_current[idx];
        let target = if magnitude >= 100.0 {
            current.max(longterm_threshold)
        } else {
            let gap = longterm_threshold.saturating_sub(current) as f64;
            current.saturating_add((gap * f64::from(magnitude) / 100.0).ceil() as u32)
        };
        // The ordered indexes key on the lifespan: take the slot out, change it, put it back.
        self.order_remove(idx);
        self.lifespan_current[idx] = target;
        self.order_insert(idx);
        if magnitude >= 100.0 && self.episode_may_convert(idx) {
            self.convert_to_longterm(idx);
            return LifespanBoost::BecameLongTerm(idx);
        }
        LifespanBoost::Boosted
    }

    /// Check for neurons ready for long-term memory conversion
    pub fn check_longterm_conversion(&mut self, longterm_threshold: u32) -> Vec<usize> {
        let n = self.next_available_index;
        if n == 0 {
            return Vec::new();
        }

        let mut converted_indices = Vec::new();
        let mut episodes = Vec::new();

        for i in 0..n {
            if self.is_active[i]
                && !self.is_longterm_memory[i]
                && self.lifespan_current[i] >= longterm_threshold
            {
                if self.episode_members.contains_key(&i) {
                    episodes.push(i);
                    continue;
                }
                self.convert_to_longterm(i);
                converted_indices.push(i);
            }
        }
        // An episode neuron becomes long-term only once all its members are, so it is judged
        // after the states of this pass.
        for i in episodes {
            if self.episode_may_convert(i) {
                self.convert_to_longterm(i);
                converted_indices.push(i);
            }
        }

        converted_indices
    }

    /// An episode neuron may become long-term only when every member is long-term. A state may
    /// always convert.
    fn episode_may_convert(&self, idx: usize) -> bool {
        match self.episode_members.get(&idx) {
            None => true,
            Some(members) => members.iter().all(|id| {
                self.find_neuron_index_by_global_id(*id).is_some_and(|m| {
                    self.is_valid_index(m) && self.is_active[m] && self.is_longterm_memory[m]
                })
            }),
        }
    }

    /// Check for neurons ready for long-term conversion using per-area thresholds.
    ///
    /// Areas without an explicit lifecycle config use `default_threshold`.
    pub fn check_longterm_conversion_by_area(
        &mut self,
        lifecycle_configs: &HashMap<u32, MemoryNeuronLifecycleConfig>,
        default_threshold: u32,
    ) -> Vec<usize> {
        self.check_longterm_conversion_by_area_except(
            lifecycle_configs,
            default_threshold,
            &HashSet::new(),
        )
    }

    /// Like [`Self::check_longterm_conversion_by_area`], but areas in `frozen_areas` convert
    /// nothing.
    pub fn check_longterm_conversion_by_area_except(
        &mut self,
        lifecycle_configs: &HashMap<u32, MemoryNeuronLifecycleConfig>,
        default_threshold: u32,
        frozen_areas: &HashSet<u32>,
    ) -> Vec<usize> {
        let n = self.next_available_index;
        if n == 0 {
            return Vec::new();
        }

        let area_indices: Vec<(u32, Vec<usize>)> = self
            .area_neuron_indices
            .iter()
            .map(|(&area, indices)| (area, indices.iter().copied().collect()))
            .collect();

        let mut converted_indices = Vec::new();
        let mut episodes = Vec::new();
        for (area_id, indices) in area_indices {
            if frozen_areas.contains(&area_id) {
                continue;
            }
            let threshold = lifecycle_configs
                .get(&area_id)
                .map(|config| config.longterm_threshold)
                .unwrap_or(default_threshold);

            for neuron_idx in indices {
                if self.is_active[neuron_idx]
                    && !self.is_longterm_memory[neuron_idx]
                    && self.lifespan_current[neuron_idx] >= threshold
                {
                    if self.episode_members.contains_key(&neuron_idx) {
                        episodes.push(neuron_idx);
                        continue;
                    }
                    self.convert_to_longterm(neuron_idx);
                    converted_indices.push(neuron_idx);
                }
            }
        }
        // An episode neuron is judged after the states of the pass: it needs all of them.
        for neuron_idx in episodes {
            if self.episode_may_convert(neuron_idx) {
                self.convert_to_longterm(neuron_idx);
                converted_indices.push(neuron_idx);
            }
        }

        converted_indices
    }

    /// Get all active neuron IDs for a cortical area
    pub fn get_active_neurons_by_area(&self, cortical_area_id: u32) -> Vec<u32> {
        if let Some(indices) = self.area_neuron_indices.get(&cortical_area_id) {
            indices
                .iter()
                .filter(|&&idx| self.is_valid_index(idx) && self.is_active[idx])
                .map(|&idx| self.neuron_ids[idx])
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Active short-term neurons (not marked LTM) in the area.
    pub fn count_short_term_in_area(&self, cortical_area_id: u32) -> usize {
        self.area_neuron_indices
            .get(&cortical_area_id)
            .map(|indices| {
                indices
                    .iter()
                    .filter(|&&idx| {
                        self.is_valid_index(idx)
                            && self.is_active[idx]
                            && !self.is_longterm_memory[idx]
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    /// Active long-term memory neurons in the area.
    pub fn count_long_term_in_area(&self, cortical_area_id: u32) -> usize {
        self.area_neuron_indices
            .get(&cortical_area_id)
            .map(|indices| {
                indices
                    .iter()
                    .filter(|&&idx| {
                        self.is_valid_index(idx)
                            && self.is_active[idx]
                            && self.is_longterm_memory[idx]
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    /// Stable-sorted active neuron IDs for the area, with pagination `(page_ids, total_count)`.
    pub fn paginated_neuron_ids_in_area(
        &self,
        cortical_area_id: u32,
        offset: usize,
        limit: usize,
    ) -> (Vec<u32>, usize) {
        let mut ids = self.get_active_neurons_by_area(cortical_area_id);
        ids.sort_unstable();
        let total = ids.len();
        let page = ids.into_iter().skip(offset).take(limit).collect();
        (page, total)
    }

    /// One page of full neuron detail for an area (same order as [`Self::paginated_neuron_ids_in_area`]).
    pub fn paginated_neuron_details_in_area(
        &self,
        cortical_area_id: u32,
        offset: usize,
        limit: usize,
    ) -> (Vec<MemoryNeuronDetail>, usize) {
        let (ids, total) = self.paginated_neuron_ids_in_area(cortical_area_id, offset, limit);
        let details = ids
            .into_iter()
            .filter_map(|id| self.get_memory_neuron_detail(id))
            .collect();
        (details, total)
    }

    fn find_neuron_index_by_global_id(&self, neuron_id: u32) -> Option<usize> {
        self.neuron_id_to_index.get(&neuron_id).copied()
    }

    /// How strong a state is as the next step of a replayed episode (a field order that sorts
    /// strongest last): long-term beats short-term, then the larger `lifespan_current`, then
    /// the larger `activation_count`, then the state that fired most recently
    /// (`last_activation_burst`). `None` for an id that is not an active memory neuron.
    pub fn successor_strength(&self, neuron_id: u32) -> Option<SuccessorStrength> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        if !self.is_valid_index(idx) || !self.is_active[idx] {
            return None;
        }
        Some(SuccessorStrength {
            long_term: self.is_longterm_memory[idx],
            lifespan_current: self.lifespan_current[idx],
            activation_count: self.activation_count[idx],
            last_activation_burst: self.last_activation_burst[idx],
        })
    }

    /// True when `neuron_id` is an active memory neuron. No allocation; equivalent to
    /// `get_memory_neuron_detail(neuron_id).is_some()`.
    pub fn is_active_memory_neuron(&self, neuron_id: u32) -> bool {
        match self.find_neuron_index_by_global_id(neuron_id) {
            Some(idx) => self.is_valid_index(idx) && self.is_active[idx],
            None => false,
        }
    }

    /// Full detail for an active memory neuron by global neuron id, if present.
    pub fn get_memory_neuron_detail(&self, neuron_id: u32) -> Option<MemoryNeuronDetail> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        if !self.is_valid_index(idx) || !self.is_active[idx] {
            return None;
        }
        Some(MemoryNeuronDetail {
            neuron_id: self.neuron_ids[idx],
            cortical_area_idx: self.cortical_area_ids[idx],
            pattern_hash: self.index_to_pattern_hash.get(&idx).copied(),
            is_longterm_memory: self.is_longterm_memory[idx],
            is_active: self.is_active[idx],
            lifespan_current: self.lifespan_current[idx],
            lifespan_initial: self.lifespan_initial[idx],
            lifespan_growth_rate: self.lifespan_growth_rate[idx],
            creation_burst: self.creation_burst[idx],
            last_activation_burst: self.last_activation_burst[idx],
            activation_count: self.activation_count[idx],
            spatial_signature: self.spatial_signature.get(&idx).copied(),
            class_channels: self
                .class_channels
                .get(&idx)
                .map(|set| {
                    let mut channels: Vec<u32> = set.iter().copied().collect();
                    channels.sort_unstable();
                    channels
                })
                .unwrap_or_default(),
            class_channel_weights: self
                .class_channel_weights
                .get(&idx)
                .map(|weights| {
                    let mut pairs: Vec<(u32, f32)> =
                        weights.iter().map(|(&c, &w)| (c, w)).collect();
                    pairs.sort_unstable_by_key(|(channel, _)| *channel);
                    pairs
                })
                .unwrap_or_default(),
            change_record: self.change_records.get(&idx).cloned(),
            episode_members: self.episode_members.get(&idx).cloned().unwrap_or_default(),
        })
    }

    /// Ordered member list of an active episode neuron, `None` for a state or an unknown id.
    pub fn episode_members_of(&self, neuron_id: u32) -> Option<&[u32]> {
        let idx = self.find_neuron_index_by_global_id(neuron_id)?;
        if !self.is_valid_index(idx) || !self.is_active[idx] {
            return None;
        }
        self.episode_members.get(&idx).map(|list| list.as_slice())
    }

    /// Every active episode neuron with its member list, `(area, episode id, members)`.
    pub fn episode_lists(&self) -> Vec<(u32, u32, Vec<u32>)> {
        let mut out: Vec<(u32, u32, Vec<u32>)> = self
            .episode_members
            .iter()
            .filter(|(idx, _)| self.is_valid_index(**idx) && self.is_active[**idx])
            .map(|(idx, members)| {
                (
                    self.cortical_area_ids[*idx],
                    self.neuron_ids[*idx],
                    members.clone(),
                )
            })
            .collect();
        out.sort_unstable_by_key(|(_, id, _)| *id);
        out
    }

    /// Number of active episode neurons in an area.
    pub fn episode_count_in_area(&self, area_idx: u32) -> usize {
        self.episode_members
            .keys()
            .filter(|idx| {
                self.is_valid_index(**idx)
                    && self.is_active[**idx]
                    && self.cortical_area_ids[**idx] == area_idx
            })
            .count()
    }

    /// Create the episode neuron of an ordered member list, or reactivate the one it has.
    ///
    /// Identity is the ordered member ids under a separate hash seed; on a hash hit the member
    /// lists are compared and a difference creates nothing. Every member must be an active
    /// memory neuron of the area. Making room never evicts a member; with no other victim the
    /// episode is skipped. A frozen area records nothing.
    pub fn create_episode_neuron(
        &mut self,
        members: &[u32],
        cortical_area_id: u32,
        current_burst: u64,
        config: &MemoryNeuronLifecycleConfig,
        frozen_areas: &HashSet<u32>,
    ) -> EpisodeCreate {
        if members.is_empty() {
            return EpisodeCreate::MemberGone;
        }
        let all_present = members.iter().all(|id| {
            self.find_neuron_index_by_global_id(*id).is_some_and(|idx| {
                self.is_valid_index(idx)
                    && self.is_active[idx]
                    && self.cortical_area_ids[idx] == cortical_area_id
            })
        });
        if !all_present {
            return EpisodeCreate::MemberGone;
        }
        let hash = episode_pattern_hash(members);
        if let Some(&existing_idx) = self.pattern_hash_to_index.get(&(cortical_area_id, hash)) {
            if self.is_active[existing_idx] {
                if self
                    .episode_members
                    .get(&existing_idx)
                    .map(|l| l.as_slice())
                    != Some(members)
                {
                    return EpisodeCreate::HashMismatch;
                }
                if frozen_areas.contains(&cortical_area_id) {
                    return if self.note_frozen_reactivation(existing_idx) {
                        EpisodeCreate::Reactivated(existing_idx)
                    } else {
                        EpisodeCreate::NoRoom
                    };
                }
                return match self.reactivate_memory_neuron_internal(existing_idx, current_burst) {
                    Some(idx) => EpisodeCreate::Reactivated(idx),
                    None => EpisodeCreate::NoRoom,
                };
            }
        }
        if frozen_areas.contains(&cortical_area_id) {
            return EpisodeCreate::NoRoom;
        }

        let protected: HashSet<u32> = members.iter().copied().collect();
        let area_at_cap = config.memory_neuron_cap > 0
            && self.area_neuron_count(cortical_area_id) >= config.memory_neuron_cap as usize;
        if area_at_cap || self.pool_full() {
            if config.ltm_eviction == LtmEviction::None {
                return EpisodeCreate::NoRoom;
            }
            let victim_area = if area_at_cap {
                cortical_area_id
            } else {
                match self.most_populated_lru_area(
                    cortical_area_id,
                    config.ltm_eviction,
                    frozen_areas,
                ) {
                    Some(area) => area,
                    None => return EpisodeCreate::NoRoom,
                }
            };
            if frozen_areas.contains(&victim_area) {
                return EpisodeCreate::NoRoom;
            }
            let Some(victim) = self.pick_victim_except(victim_area, current_burst, &protected)
            else {
                return EpisodeCreate::NoRoom;
            };
            self.evict_neuron(victim);
        }
        // The victim's death may have taken other episodes of the area with it, never ours:
        // its members are protected and it does not exist yet.
        let Some(neuron_idx) = self.allocate_slot(hash, cortical_area_id, current_burst, config)
        else {
            return EpisodeCreate::NoRoom;
        };
        self.episode_members.insert(neuron_idx, members.to_vec());
        let episode_id = self.neuron_ids[neuron_idx];
        for member in members {
            let list = self.episodes_of_member.entry(*member).or_default();
            if !list.contains(&episode_id) {
                list.push(episode_id);
            }
        }
        EpisodeCreate::Created(neuron_idx)
    }

    /// Active long-term memory neurons only. Short-term memory is never included.
    pub fn export_long_term_memory_neurons(&self) -> Vec<MemoryNeuronDetail> {
        (0..self.next_available_index)
            .filter_map(|idx| {
                if !self.is_valid_index(idx)
                    || !self.is_active[idx]
                    || !self.is_longterm_memory[idx]
                {
                    return None;
                }
                self.get_memory_neuron_detail(self.neuron_ids[idx])
            })
            .collect()
    }

    /// Replace the array with the given long-term memory neurons, restoring original IDs.
    ///
    /// Short-term entries in `neurons` are ignored. Existing STM/LTM state is discarded.
    ///
    /// When there are more records than an area's `memory_neuron_cap` (see
    /// [`Self::set_area_cap`]) or than the pool holds, the most recently activated records
    /// are kept (ties: higher neuron id). Dropped records keep their ids reserved, so a
    /// later creation cannot reuse one and inherit the NPU synapses or mappings that were
    /// restored for it, and each is queued as an evicted removal so downstream consumers
    /// clean up what they hold for it. Records with an out-of-range or duplicate id are
    /// skipped. One summary line reports everything dropped or skipped, and the call
    /// returns `Ok` with the number restored.
    pub fn restore_long_term_memory_neurons(
        &mut self,
        neurons: &[MemoryNeuronDetail],
    ) -> Result<usize, String> {
        self.reset();
        let mut candidates: Vec<&MemoryNeuronDetail> = neurons
            .iter()
            .filter(|detail| detail.is_longterm_memory && detail.is_active)
            .collect();
        let offered = candidates.len();

        // Newest first, so truncation below keeps the most recently activated records.
        candidates.sort_by(|a, b| {
            b.last_activation_burst
                .cmp(&a.last_activation_burst)
                .then(b.neuron_id.cmp(&a.neuron_id))
        });

        // Out-of-range and duplicate ids cannot be restored. Drop them before ranking so
        // they do not take a pool slot from a good record; the newest duplicate wins.
        let mut skipped_invalid = 0usize;
        let mut seen_ids: HashSet<u32> = HashSet::new();
        candidates.retain(|detail| {
            let usable = NeuronIdManager::is_memory_neuron_id(detail.neuron_id)
                && seen_ids.insert(detail.neuron_id);
            if !usable {
                skipped_invalid += 1;
            }
            usable
        });

        let mut dropped: Vec<&MemoryNeuronDetail> = Vec::new();
        let mut dropped_by_area_cap = 0usize;
        let mut kept_per_area: HashMap<u32, usize> = HashMap::new();
        let mut kept: Vec<&MemoryNeuronDetail> = Vec::with_capacity(candidates.len());
        for detail in candidates {
            let cap = self
                .area_caps
                .get(&detail.cortical_area_idx)
                .copied()
                .unwrap_or(0) as usize;
            let in_area = kept_per_area.entry(detail.cortical_area_idx).or_insert(0);
            if cap > 0 && *in_area >= cap {
                dropped_by_area_cap += 1;
                dropped.push(detail);
                continue;
            }
            *in_area += 1;
            kept.push(detail);
        }
        let dropped_by_pool = kept.len().saturating_sub(self.capacity);
        dropped.extend(kept.split_off(self.capacity.min(kept.len())));

        // Hold every dropped id so it is never handed out again.
        for detail in dropped {
            if self.id_manager.reserve_memory_neuron_id(detail.neuron_id) {
                self.removed.push(RemovedMemoryNeuron {
                    neuron_id: detail.neuron_id,
                    area_idx: detail.cortical_area_idx,
                    was_longterm: true,
                    reason: MemoryNeuronRemovalReason::Evicted,
                    counted_in_stats: false,
                });
            } else {
                skipped_invalid += 1;
            }
        }

        // Restore oldest first so slot order follows activation order.
        let mut restored = 0;
        for detail in kept.into_iter().rev() {
            match self.restore_long_term_memory_neuron(detail) {
                Ok(_) => restored += 1,
                Err(_) => skipped_invalid += 1,
            }
        }
        // An episode whose member did not come back is dropped: its list would name a stranger.
        let broken: Vec<u32> = self
            .episode_members
            .iter()
            .filter(|(idx, members)| {
                self.is_active[**idx]
                    && !members.iter().all(|id| {
                        self.find_neuron_index_by_global_id(*id)
                            .is_some_and(|m| self.is_active[m])
                    })
            })
            .map(|(idx, _)| self.neuron_ids[*idx])
            .collect();
        if !broken.is_empty() {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] LTM restore dropped {} episode neuron(s) whose member states were not restored",
                broken.len()
            );
            self.remove_neurons_by_id(&broken, MemoryNeuronRemovalReason::MemberRemoved);
        }
        let dropped_total = dropped_by_area_cap + dropped_by_pool;
        if dropped_total + skipped_invalid > 0 {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] LTM restore kept {} of {} records (most recently activated first): {} over an area memory_neuron_cap, {} over the pool capacity {}, {} skipped for an out-of-range or duplicate id",
                restored,
                offered,
                dropped_by_area_cap,
                dropped_by_pool,
                self.capacity,
                skipped_invalid
            );
        }
        Ok(restored)
    }

    fn restore_long_term_memory_neuron(
        &mut self,
        detail: &MemoryNeuronDetail,
    ) -> Result<usize, String> {
        if !NeuronIdManager::is_memory_neuron_id(detail.neuron_id) {
            return Err(format!(
                "Cannot restore LTM neuron {}: id is outside the memory range",
                detail.neuron_id
            ));
        }
        if !self.id_manager.reserve_memory_neuron_id(detail.neuron_id) {
            return Err(format!(
                "Cannot restore LTM neuron {}: id is already reserved",
                detail.neuron_id
            ));
        }
        let neuron_idx = self.get_available_index_internal().ok_or_else(|| {
            format!(
                "Cannot restore LTM neuron {}: memory array is at capacity {}",
                detail.neuron_id, self.capacity
            )
        })?;

        self.neuron_ids[neuron_idx] = detail.neuron_id;
        self.neuron_id_to_index.insert(detail.neuron_id, neuron_idx);
        self.cortical_area_ids[neuron_idx] = detail.cortical_area_idx;
        self.is_active[neuron_idx] = true;
        self.lifespan_current[neuron_idx] = detail.lifespan_current;
        self.lifespan_initial[neuron_idx] = detail.lifespan_initial;
        self.lifespan_growth_rate[neuron_idx] = detail.lifespan_growth_rate;
        self.is_longterm_memory[neuron_idx] = true;
        self.creation_burst[neuron_idx] = detail.creation_burst;
        self.last_activation_burst[neuron_idx] = detail.last_activation_burst;
        self.last_recall_burst[neuron_idx] = 0;
        self.activation_count[neuron_idx] = detail.activation_count;

        if let Some(pattern_hash) = detail.pattern_hash {
            self.pattern_hash_to_index
                .insert((detail.cortical_area_idx, pattern_hash), neuron_idx);
            self.index_to_pattern_hash.insert(neuron_idx, pattern_hash);
        }
        if let Some(spatial_signature) = detail.spatial_signature {
            self.spatial_signature.insert(neuron_idx, spatial_signature);
        }
        if !detail.class_channels.is_empty() {
            self.class_channels
                .insert(neuron_idx, detail.class_channels.iter().copied().collect());
        }
        if !detail.class_channel_weights.is_empty() {
            self.class_channel_weights.insert(
                neuron_idx,
                detail.class_channel_weights.iter().copied().collect(),
            );
        }
        if let Some(record) = &detail.change_record {
            self.change_records.insert(neuron_idx, record.clone());
        }
        if !detail.episode_members.is_empty() {
            self.episode_members
                .insert(neuron_idx, detail.episode_members.clone());
            for member in &detail.episode_members {
                let list = self.episodes_of_member.entry(*member).or_default();
                if !list.contains(&detail.neuron_id) {
                    list.push(detail.neuron_id);
                }
            }
        }
        if detail.is_longterm_memory {
            self.index_spatial_ltm(neuron_idx);
        }

        self.area_neuron_indices
            .entry(detail.cortical_area_idx)
            .or_default()
            .insert(neuron_idx);
        self.active_count += 1;
        self.ltm_count += 1;
        self.order_insert(neuron_idx);

        Ok(neuron_idx)
    }

    /// Find the active neuron a memory area holds for a pattern hash
    pub fn find_neuron_by_pattern(
        &self,
        cortical_area_id: u32,
        pattern_hash: &u64,
    ) -> Option<usize> {
        self.pattern_hash_to_index
            .get(&(cortical_area_id, *pattern_hash))
            .copied()
            .filter(|&idx| self.is_valid_index(idx) && self.is_active[idx])
    }

    /// Get neuron ID at index
    pub fn get_neuron_id(&self, neuron_idx: usize) -> Option<u32> {
        if self.is_valid_index(neuron_idx) {
            Some(self.neuron_ids[neuron_idx])
        } else {
            None
        }
    }

    /// Activations since creation. One means the neuron was created on this call.
    pub fn get_activation_count(&self, neuron_idx: usize) -> Option<u32> {
        if self.is_valid_index(neuron_idx) && self.is_active[neuron_idx] {
            Some(self.activation_count[neuron_idx])
        } else {
            None
        }
    }

    /// Get cortical area ID at index
    pub fn get_cortical_area_id(&self, neuron_idx: usize) -> Option<u32> {
        if self.is_valid_index(neuron_idx) {
            Some(self.cortical_area_ids[neuron_idx])
        } else {
            None
        }
    }

    pub fn get_pattern_hash(&self, neuron_idx: usize) -> Option<u64> {
        self.index_to_pattern_hash.get(&neuron_idx).copied()
    }

    /// Store the scan occupancy hash. Indexed for LTM lookup only after conversion.
    pub fn set_spatial_signature(&mut self, neuron_idx: usize, spatial_signature: u64) {
        if !self.is_valid_index(neuron_idx) || !self.is_active[neuron_idx] {
            return;
        }
        if let Some(previous) = self.spatial_signature.insert(neuron_idx, spatial_signature) {
            if previous != spatial_signature {
                self.remove_spatial_ltm_index(neuron_idx, previous);
            }
        }
        if self.is_longterm_memory[neuron_idx] {
            self.index_spatial_ltm(neuron_idx);
        }
    }

    /// Bind a class channel onto a memory neuron (OR with existing channels).
    pub fn bind_class_channel(&mut self, neuron_idx: usize, class_channel: u32) {
        if !self.is_valid_index(neuron_idx) || !self.is_active[neuron_idx] {
            return;
        }
        self.class_channels
            .entry(neuron_idx)
            .or_default()
            .insert(class_channel);
    }

    /// Drop one class channel and its associative weight.
    pub fn unbind_class_channel(&mut self, neuron_idx: usize, class_channel: u32) {
        if let Some(channels) = self.class_channels.get_mut(&neuron_idx) {
            channels.remove(&class_channel);
            if channels.is_empty() {
                self.class_channels.remove(&neuron_idx);
            }
        }
        if let Some(weights) = self.class_channel_weights.get_mut(&neuron_idx) {
            weights.remove(&class_channel);
            if weights.is_empty() {
                self.class_channel_weights.remove(&neuron_idx);
            }
        }
    }

    /// Record the starting associative weight the first time reward training sees a channel.
    pub fn ensure_class_channel_weight(
        &mut self,
        neuron_idx: usize,
        class_channel: u32,
        initial: f32,
    ) {
        if initial <= 0.0 {
            return;
        }
        self.class_channel_weights
            .entry(neuron_idx)
            .or_default()
            .entry(class_channel)
            .or_insert(initial);
    }

    /// Move one class-channel associative weight. A result at or below zero unbinds the channel.
    ///
    /// A channel that has no stored weight starts from `initial` before `delta` is applied.
    pub fn apply_class_channel_delta(
        &mut self,
        neuron_idx: usize,
        class_channel: u32,
        delta: f32,
        max_weight: f32,
        initial: f32,
    ) -> f32 {
        let current = self
            .class_channel_weights
            .get(&neuron_idx)
            .and_then(|weights| weights.get(&class_channel).copied())
            .unwrap_or(initial);
        let mut next = current + delta;
        if next < 0.0 {
            next = 0.0;
        }
        if max_weight.is_finite() {
            next = next.min(max_weight);
        }
        if next <= 0.0 {
            self.unbind_class_channel(neuron_idx, class_channel);
            return 0.0;
        }
        self.bind_class_channel(neuron_idx, class_channel);
        self.class_channel_weights
            .entry(neuron_idx)
            .or_default()
            .insert(class_channel, next);
        next
    }

    pub fn presentation_ledger_mut(&mut self) -> &mut crate::classifier_reward::PresentationLedger {
        &mut self.presentation_ledger
    }

    pub fn class_channel_weight(&self, neuron_idx: usize, class_channel: u32) -> Option<f32> {
        self.class_channel_weights
            .get(&neuron_idx)
            .and_then(|weights| weights.get(&class_channel).copied())
    }

    pub fn get_class_channels(&self, neuron_idx: usize) -> Vec<u32> {
        self.class_channels
            .get(&neuron_idx)
            .map(|set| {
                let mut channels: Vec<u32> = set.iter().copied().collect();
                channels.sort_unstable();
                channels
            })
            .unwrap_or_default()
    }

    /// Active long-term memory neuron indices in an area.
    pub fn active_ltm_indices_in_area(&self, cortical_area_id: u32) -> Vec<usize> {
        self.area_neuron_indices
            .get(&cortical_area_id)
            .map(|indices| {
                indices
                    .iter()
                    .copied()
                    .filter(|&idx| {
                        self.is_valid_index(idx)
                            && self.is_active[idx]
                            && self.is_longterm_memory[idx]
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// LTM neurons in `cortical_area_id` whose spatial signature matches.
    pub fn find_ltm_by_spatial_signature(
        &self,
        cortical_area_id: u32,
        spatial_signature: u64,
    ) -> Vec<usize> {
        self.spatial_ltm_index
            .get(&(cortical_area_id, spatial_signature))
            .map(|indices| {
                indices
                    .iter()
                    .copied()
                    .filter(|&idx| {
                        self.is_valid_index(idx)
                            && self.is_active[idx]
                            && self.is_longterm_memory[idx]
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn index_spatial_ltm(&mut self, neuron_idx: usize) {
        let Some(&spatial_signature) = self.spatial_signature.get(&neuron_idx) else {
            return;
        };
        let area_id = self.cortical_area_ids[neuron_idx];
        let key = (area_id, spatial_signature);
        let entries = self.spatial_ltm_index.entry(key).or_default();
        if !entries.contains(&neuron_idx) {
            entries.push(neuron_idx);
        }
    }

    fn remove_spatial_ltm_index(&mut self, neuron_idx: usize, spatial_signature: u64) {
        let area_id = self.cortical_area_ids[neuron_idx];
        let key = (area_id, spatial_signature);
        if let Some(entries) = self.spatial_ltm_index.get_mut(&key) {
            entries.retain(|&idx| idx != neuron_idx);
            if entries.is_empty() {
                self.spatial_ltm_index.remove(&key);
            }
        }
    }

    fn clear_scan_sidecars(&mut self, neuron_idx: usize) {
        if let Some(spatial_signature) = self.spatial_signature.remove(&neuron_idx) {
            self.remove_spatial_ltm_index(neuron_idx, spatial_signature);
        }
        self.class_channels.remove(&neuron_idx);
        self.class_channel_weights.remove(&neuron_idx);
        self.change_records.remove(&neuron_idx);
    }

    /// Attach the change record of a change-encoded neuron.
    pub fn set_change_record(&mut self, neuron_idx: usize, record: MemoryChangeRecord) {
        if self.is_valid_index(neuron_idx) && self.is_active[neuron_idx] {
            self.change_records.insert(neuron_idx, record);
        }
    }

    /// Change record of an active neuron slot, when it has one.
    pub fn change_record(&self, neuron_idx: usize) -> Option<&MemoryChangeRecord> {
        self.change_records.get(&neuron_idx)
    }

    /// Get comprehensive statistics
    pub fn get_stats(&self) -> MemoryNeuronStats {
        let n = self.next_available_index;

        if n == 0 {
            return MemoryNeuronStats {
                total_capacity: self.capacity,
                ..Default::default()
            };
        }

        let active_count = self.is_active[..n].iter().filter(|&&x| x).count();
        let longterm_count = (0..n)
            .filter(|&i| self.is_active[i] && self.is_longterm_memory[i])
            .count();
        let dead_count = n - active_count;

        // Calculate averages for active neurons
        let (avg_lifespan, avg_activation_count) = if active_count > 0 {
            let total_lifespan: u32 = (0..n)
                .filter(|&i| self.is_active[i])
                .map(|i| self.lifespan_current[i])
                .sum();
            let total_activations: u32 = (0..n)
                .filter(|&i| self.is_active[i])
                .map(|i| self.activation_count[i])
                .sum();

            (
                total_lifespan as f64 / active_count as f64,
                total_activations as f64 / active_count as f64,
            )
        } else {
            (0.0, 0.0)
        };

        // Estimate memory usage
        let memory_usage = self.capacity * (
            std::mem::size_of::<u32>() * 4 +  // uint32 arrays
            std::mem::size_of::<f32>() +       // float32 array
            std::mem::size_of::<u64>() * 2 +   // uint64 arrays
            std::mem::size_of::<bool>() * 2    // bool arrays
        ) + self.pattern_hash_to_index.len() * (4 + 8 + 8)  // Pattern mappings ((u32, u64) + usize)
          + self.area_neuron_indices.len() * 64; // Area tracking overhead

        MemoryNeuronStats {
            total_capacity: self.capacity,
            active_neurons: active_count,
            longterm_neurons: longterm_count,
            dead_neurons: dead_count,
            reusable_indices: self.reusable_indices.len(),
            memory_usage_bytes: memory_usage,
            avg_lifespan,
            avg_activation_count,
        }
    }

    /// Get ID manager allocation statistics
    pub fn get_id_allocation_stats(&self) -> AllocationStats {
        self.id_manager.get_allocation_stats()
    }

    /// Get available index (reuse or allocate new)
    fn get_available_index_internal(&mut self) -> Option<usize> {
        // Try to reuse a dead neuron index first
        if let Some(&idx) = self.reusable_indices.iter().next() {
            self.reusable_indices.remove(&idx);
            return Some(idx);
        }

        // Allocate new index if capacity allows
        if self.next_available_index < self.capacity {
            let idx = self.next_available_index;
            self.next_available_index += 1;
            Some(idx)
        } else {
            None
        }
    }

    /// Clean up associations for a dead neuron
    fn cleanup_dead_neuron_internal(&mut self, neuron_idx: usize) {
        // Leave the ordered indexes while the flags and key they depend on are intact.
        self.order_remove(neuron_idx);
        if self.is_longterm_memory[neuron_idx] {
            self.ltm_count = self.ltm_count.saturating_sub(1);
            self.is_longterm_memory[neuron_idx] = false;
        }
        self.active_count = self.active_count.saturating_sub(1);

        // Deallocate global neuron ID
        let neuron_id = self.neuron_ids[neuron_idx];
        if self.neuron_id_to_index.get(&neuron_id) == Some(&neuron_idx) {
            self.neuron_id_to_index.remove(&neuron_id);
        }
        self.id_manager.deallocate_memory_neuron_id(neuron_id);

        let area_id = self.cortical_area_ids[neuron_idx];

        // An episode neuron leaves its members' index. Its members stay.
        if let Some(members) = self.episode_members.remove(&neuron_idx) {
            for member in members {
                if let Some(list) = self.episodes_of_member.get_mut(&member) {
                    list.retain(|episode| *episode != neuron_id);
                    if list.is_empty() {
                        self.episodes_of_member.remove(&member);
                    }
                }
            }
        }
        // A member state takes its episode neurons with it. Ids are reused, so an episode that
        // outlived a member would name a stranger.
        if let Some(episodes) = self.episodes_of_member.remove(&neuron_id) {
            for episode_id in episodes {
                let Some(&episode_idx) = self.neuron_id_to_index.get(&episode_id) else {
                    continue;
                };
                if !self.is_valid_index(episode_idx) || !self.is_active[episode_idx] {
                    continue;
                }
                self.removed.push(RemovedMemoryNeuron {
                    neuron_id: episode_id,
                    area_idx: self.cortical_area_ids[episode_idx],
                    was_longterm: self.is_longterm_memory[episode_idx],
                    reason: MemoryNeuronRemovalReason::MemberRemoved,
                    counted_in_stats: true,
                });
                self.is_active[episode_idx] = false;
                self.cleanup_dead_neuron_internal(episode_idx);
            }
        }

        // Remove pattern association
        if let Some(pattern_hash) = self.index_to_pattern_hash.remove(&neuron_idx) {
            self.pattern_hash_to_index.remove(&(area_id, pattern_hash));
        }
        self.clear_scan_sidecars(neuron_idx);

        // Remove from area tracking
        if let Some(indices) = self.area_neuron_indices.get_mut(&area_id) {
            indices.remove(&neuron_idx);
        }

        // Add to reusable indices
        self.reusable_indices.insert(neuron_idx);
    }

    /// Check if neuron index is valid
    fn is_valid_index(&self, neuron_idx: usize) -> bool {
        neuron_idx < self.next_available_index
    }

    /// Reset array state (for testing)
    /// Deactivate all memory neurons in a specific cortical area
    pub fn reset_cortical_area(&mut self, cortical_area_id: u32) -> usize {
        let Some(neuron_indices) = self.area_neuron_indices.get(&cortical_area_id) else {
            return 0;
        };

        let indices_to_reset: Vec<usize> = neuron_indices.iter().copied().collect();
        let mut reset_count = 0;

        for neuron_idx in indices_to_reset {
            if !self.is_valid_index(neuron_idx) || !self.is_active[neuron_idx] {
                continue;
            }

            self.is_active[neuron_idx] = false;
            self.cleanup_dead_neuron_internal(neuron_idx);
            self.is_longterm_memory[neuron_idx] = false;
            self.lifespan_current[neuron_idx] = 0;
            self.lifespan_initial[neuron_idx] = 0;
            self.lifespan_growth_rate[neuron_idx] = 0.0;
            self.activation_count[neuron_idx] = 0;
            self.creation_burst[neuron_idx] = 0;
            self.last_activation_burst[neuron_idx] = 0;
            self.last_recall_burst[neuron_idx] = 0;

            reset_count += 1;
        }

        // Remove area tracking
        self.area_neuron_indices.remove(&cortical_area_id);

        reset_count
    }

    pub fn reset(&mut self) {
        self.neuron_ids.fill(0);
        self.neuron_id_to_index.clear();
        self.cortical_area_ids.fill(0);
        self.is_active.fill(false);
        self.lifespan_current.fill(0);
        self.lifespan_initial.fill(0);
        self.lifespan_growth_rate.fill(0.0);
        self.is_longterm_memory.fill(false);
        self.creation_burst.fill(0);
        self.last_activation_burst.fill(0);
        self.last_recall_burst.fill(0);
        self.activation_count.fill(0);

        self.pattern_hash_to_index.clear();
        self.index_to_pattern_hash.clear();
        self.area_neuron_indices.clear();
        self.spatial_signature.clear();
        self.class_channels.clear();
        self.class_channel_weights.clear();
        self.change_records.clear();
        self.episode_members.clear();
        self.episodes_of_member.clear();
        self.presentation_ledger = crate::classifier_reward::PresentationLedger::default();
        self.spatial_ltm_index.clear();

        self.next_available_index = 0;
        self.reusable_indices.clear();

        self.stm_order.clear();
        self.ltm_order.clear();
        self.order_key.fill(0);
        self.age_epoch = 0;
        self.active_count = 0;
        self.ltm_count = 0;
        self.removed.clear();

        self.id_manager.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lifecycle_config_default() {
        let config = MemoryNeuronLifecycleConfig::default();
        assert_eq!(config.initial_lifespan, 20);
        assert_eq!(config.lifespan_growth_rate, 3.0);
        assert_eq!(config.longterm_threshold, 100);
        assert_eq!(config.max_reactivations, 1000);
    }

    #[test]
    fn test_create_memory_neuron() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let pattern_hash = 0x0101010101010101u64;
        let neuron_idx = array.create_memory_neuron(pattern_hash, 100, 0, &config);

        assert!(neuron_idx.is_some());
        let idx = neuron_idx.unwrap();
        assert!(array.is_active[idx]);
        assert_eq!(array.cortical_area_ids[idx], 100);
        assert_eq!(array.lifespan_current[idx], config.initial_lifespan);
        assert_eq!(array.activation_count[idx], 1);
        assert_eq!(array.creation_burst[idx], 0);
    }

    #[test]
    fn reward_consolidation_promotes_and_survives_expiry() {
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 3,
            ..Default::default()
        };
        let promoted = array.create_memory_neuron(1, 100, 0, &config).unwrap();
        let control = array.create_memory_neuron(2, 100, 0, &config).unwrap();
        let promoted_id = array.neuron_ids[promoted];

        assert_eq!(array.promote_to_longterm_by_id(promoted_id), Some(promoted));
        assert!(array.is_longterm_memory[promoted]);
        // Already long-term, and a placeholder (unknown) id, are not promoted again.
        assert_eq!(array.promote_to_longterm_by_id(promoted_id), None);
        assert_eq!(array.promote_to_longterm_by_id(7), None);

        let mut died = Vec::new();
        for burst in 1..=10 {
            died.extend(array.age_memory_neurons(burst));
        }
        assert!(died.contains(&control), "unpromoted neuron expires");
        assert!(
            !died.contains(&promoted),
            "promoted neuron outlives init_lifespan"
        );
        assert!(array.is_active[promoted]);
    }

    #[test]
    fn test_create_duplicate_pattern() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let pattern_hash = 0x0101010101010101u64;
        let idx1 = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        // Creating with same pattern should reactivate existing neuron
        let idx2 = array
            .create_memory_neuron(pattern_hash, 100, 1, &config)
            .unwrap();

        assert_eq!(idx1, idx2);
        assert_eq!(array.activation_count[idx1], 2); // Should have been reactivated
    }

    #[test]
    fn test_multiple_neurons() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let mut neurons = Vec::new();
        for i in 0..10 {
            let pattern_hash = i as u64;
            let idx = array
                .create_memory_neuron(pattern_hash, 100, 0, &config)
                .unwrap();
            neurons.push(idx);
        }

        assert_eq!(neurons.len(), 10);
        assert_eq!(array.next_available_index, 10);

        let stats = array.get_stats();
        assert_eq!(stats.active_neurons, 10);
    }

    #[test]
    fn test_reactivate_memory_neuron() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        let initial_count = array.activation_count[idx];
        let initial_lifespan = array.lifespan_current[idx];

        assert!(array.reactivate_memory_neuron(idx, 1));

        assert_eq!(array.activation_count[idx], initial_count + 1);
        assert_eq!(array.last_activation_burst[idx], 1);

        // Lifespan should have grown
        let expected_lifespan = initial_lifespan + config.lifespan_growth_rate as u32;
        assert_eq!(array.lifespan_current[idx], expected_lifespan);
    }

    #[test]
    fn test_reactivate_invalid_neuron() {
        let mut array = MemoryNeuronArray::new(1000);

        // Try to reactivate non-existent neuron
        assert!(!array.reactivate_memory_neuron(0, 1));
        assert!(!array.reactivate_memory_neuron(999, 1));
    }

    #[test]
    fn test_age_memory_neurons() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 2,
            ..Default::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        // Age once
        let died = array.age_memory_neurons(1);
        assert!(died.is_empty());
        assert_eq!(array.lifespan_current[idx], 1);

        // Age again - should die
        let died = array.age_memory_neurons(2);
        assert_eq!(died.len(), 1);
        assert_eq!(died[0], idx);
        assert!(!array.is_active[idx]);

        // Pattern should no longer be findable
        let found = array.find_neuron_by_pattern(100, &pattern_hash);
        assert!(found.is_none());
    }

    #[test]
    fn neuron_matched_this_burst_is_not_aged() {
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 1,
            ..Default::default()
        };
        let idx = array.create_memory_neuron(7, 100, 5, &config).unwrap();

        assert!(array.age_memory_neurons(5).is_empty());
        assert_eq!(array.lifespan_current[idx], 1);

        assert_eq!(array.age_memory_neurons(6), vec![idx]);
    }

    /// Per-burst order used by the plasticity service: promote, match, then age.
    fn run_burst(
        array: &mut MemoryNeuronArray,
        configs: &HashMap<u32, MemoryNeuronLifecycleConfig>,
        burst: u64,
        pattern_seen: bool,
    ) -> Vec<usize> {
        let config = configs[&100];
        let converted = array.check_longterm_conversion_by_area(configs, config.longterm_threshold);
        if pattern_seen {
            array.create_memory_neuron(42, 100, burst, &config);
        }
        array.age_memory_neurons(burst);
        converted
    }

    #[test]
    fn lifespan_one_growth_one_reaches_ltm_when_pattern_repeats() {
        let mut array = MemoryNeuronArray::new(16);
        let configs = HashMap::from([(
            100u32,
            MemoryNeuronLifecycleConfig {
                initial_lifespan: 1,
                lifespan_growth_rate: 1.0,
                longterm_threshold: 3,
                max_reactivations: 1000,
                ..MemoryNeuronLifecycleConfig::default()
            },
        )]);

        for burst in 0..3 {
            assert!(run_burst(&mut array, &configs, burst, true).is_empty());
        }
        let converted = run_burst(&mut array, &configs, 3, true);
        assert_eq!(converted.len(), 1);
        assert!(array.is_longterm_memory[converted[0]]);
    }

    #[test]
    fn lifespan_one_pattern_seen_once_dies_after_one_unseen_burst() {
        let mut array = MemoryNeuronArray::new(16);
        let configs = HashMap::from([(
            100u32,
            MemoryNeuronLifecycleConfig {
                initial_lifespan: 1,
                lifespan_growth_rate: 1.0,
                longterm_threshold: 3,
                max_reactivations: 1000,
                ..MemoryNeuronLifecycleConfig::default()
            },
        )]);

        run_burst(&mut array, &configs, 0, true);
        assert!(array.find_neuron_by_pattern(100, &42).is_some());
        run_burst(&mut array, &configs, 1, false);
        assert!(array.find_neuron_by_pattern(100, &42).is_none());
    }

    #[test]
    fn test_age_multiple_neurons() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 5,
            ..Default::default()
        };

        let mut neurons = Vec::new();
        for i in 0..10 {
            let pattern_hash = i as u64;
            let idx = array
                .create_memory_neuron(pattern_hash, 100, 0, &config)
                .unwrap();
            neurons.push(idx);
        }

        // Age 5 times - all should die
        for burst in 1..=5 {
            let died = array.age_memory_neurons(burst);
            if burst < 5 {
                assert_eq!(died.len(), 0);
            } else {
                assert_eq!(died.len(), 10);
            }
        }

        let stats = array.get_stats();
        assert_eq!(stats.active_neurons, 0);
        assert_eq!(stats.dead_neurons, 10);
    }

    #[test]
    fn test_longterm_memory_no_aging() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            ..Default::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        // Convert to long-term memory
        let converted = array.check_longterm_conversion(100);
        assert_eq!(converted.len(), 1);
        assert!(array.is_longterm_memory[idx]);

        let initial_lifespan = array.lifespan_current[idx];

        // Age many times - should not affect long-term memory
        for burst in 1..=50 {
            array.age_memory_neurons(burst);
        }

        assert!(array.is_active[idx]);
        assert_eq!(array.lifespan_current[idx], initial_lifespan); // Should not change
    }

    #[test]
    fn test_longterm_conversion() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            ..Default::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        let converted = array.check_longterm_conversion(100);
        assert_eq!(converted.len(), 1);
        assert_eq!(converted[0], idx);
        assert!(array.is_longterm_memory[idx]);

        // Second check should not convert again
        let converted2 = array.check_longterm_conversion(100);
        assert_eq!(converted2.len(), 0);
    }

    #[test]
    fn test_longterm_conversion_threshold() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 50,
            ..Default::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        // Should not convert below threshold
        let converted = array.check_longterm_conversion(100);
        assert_eq!(converted.len(), 0);
        assert!(!array.is_longterm_memory[idx]);

        // Grow lifespan through reactivations
        for burst in 1..=20 {
            array.reactivate_memory_neuron(idx, burst);
        }

        // Now should convert
        let converted = array.check_longterm_conversion(100);
        assert_eq!(converted.len(), 1);
        assert!(array.is_longterm_memory[idx]);
    }

    #[test]
    fn test_find_neuron_by_pattern() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        let found = array.find_neuron_by_pattern(100, &pattern_hash);
        assert_eq!(found, Some(idx));

        // Different pattern should not be found
        let pattern_hash2 = 0x0202020202020202u64;
        let found2 = array.find_neuron_by_pattern(100, &pattern_hash2);
        assert_eq!(found2, None);
    }

    #[test]
    fn test_get_active_neurons_by_area() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        // Create neurons in different areas
        for area in [100, 200] {
            for i in 0..5 {
                let pattern_hash = ((area as u64) << 32) | (i as u64);
                array.create_memory_neuron(pattern_hash, area, 0, &config);
            }
        }

        let area100_neurons = array.get_active_neurons_by_area(100);
        let area200_neurons = array.get_active_neurons_by_area(200);

        assert_eq!(area100_neurons.len(), 5);
        assert_eq!(area200_neurons.len(), 5);

        // Non-existent area
        let area999_neurons = array.get_active_neurons_by_area(999);
        assert_eq!(area999_neurons.len(), 0);
    }

    #[test]
    fn test_get_neuron_id() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        let neuron_id = array.get_neuron_id(idx);
        assert!(neuron_id.is_some());

        // Invalid index
        let invalid_id = array.get_neuron_id(999);
        assert!(invalid_id.is_none());
    }

    #[test]
    fn test_index_reuse() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 1,
            ..Default::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx1 = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();
        assert_eq!(idx1, 0);

        // Let it die
        array.age_memory_neurons(1);
        assert!(!array.is_active[idx1]);

        // Create new neuron - should reuse index
        let pattern_hash2 = 0x0202020202020202u64;
        let idx2 = array
            .create_memory_neuron(pattern_hash2, 100, 2, &config)
            .unwrap();
        assert_eq!(idx2, 0); // Should reuse index 0
        assert_eq!(array.next_available_index, 1); // Should not have advanced
    }

    #[test]
    fn test_get_stats() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        // Create some neurons
        for i in 0..10 {
            let pattern_hash = i as u64;
            array.create_memory_neuron(pattern_hash, 100, 0, &config);
        }

        let stats = array.get_stats();
        assert_eq!(stats.total_capacity, 1000);
        assert_eq!(stats.active_neurons, 10);
        assert_eq!(stats.longterm_neurons, 0);
        assert_eq!(stats.dead_neurons, 0);
        assert!(stats.avg_lifespan > 0.0);
        assert!(stats.avg_activation_count >= 1.0);
        assert!(stats.memory_usage_bytes > 0);
    }

    #[test]
    fn test_capacity_exhaustion() {
        let mut array = MemoryNeuronArray::new(5);
        let config = MemoryNeuronLifecycleConfig::default();

        // Create neurons up to capacity
        for i in 0..5 {
            let pattern_hash = i as u64;
            let idx = array.create_memory_neuron(pattern_hash, 100, 0, &config);
            assert!(idx.is_some());
        }

        // Try to create beyond capacity
        let pattern_hash = 0x6363636363636363u64;
        let idx = array.create_memory_neuron(pattern_hash, 100, 0, &config);
        assert!(idx.is_none());
    }

    #[test]
    fn test_reset_cortical_area() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        // Create neurons in area 5
        let pattern1 = 0x0101010101010101u64;
        let pattern2 = 0x0202020202020202u64;
        array.create_memory_neuron(pattern1, 5, 0, &config);
        array.create_memory_neuron(pattern2, 5, 0, &config);

        // Create neurons in area 6
        let pattern3 = 0x0303030303030303u64;
        array.create_memory_neuron(pattern3, 6, 0, &config);

        // Verify initial state
        assert_eq!(array.get_active_neurons_by_area(5).len(), 2);
        assert_eq!(array.get_active_neurons_by_area(6).len(), 1);

        // Reset area 5
        let reset_count = array.reset_cortical_area(5);
        assert_eq!(reset_count, 2);

        // Verify area 5 is empty
        assert_eq!(array.get_active_neurons_by_area(5).len(), 0);

        // Verify area 6 is unchanged
        assert_eq!(array.get_active_neurons_by_area(6).len(), 1);

        // Verify pattern hashes are cleared for area 5
        assert!(!array.pattern_hash_to_index.contains_key(&(5, pattern1)));
        assert!(!array.pattern_hash_to_index.contains_key(&(5, pattern2)));

        // Verify area 6 pattern still exists
        assert!(array.pattern_hash_to_index.contains_key(&(6, pattern3)));
    }

    #[test]
    fn test_same_pattern_in_two_areas_gets_independent_neurons() {
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig::default();
        let hash = 0xABCDu64;

        let a = array.create_memory_neuron(hash, 100, 0, &config).unwrap();
        let b = array.create_memory_neuron(hash, 101, 0, &config).unwrap();
        assert_ne!(a, b, "each area owns its own neuron for a shared pattern");
        assert_ne!(array.get_neuron_id(a), array.get_neuron_id(b));
        assert_eq!(array.get_cortical_area_id(a), Some(100));
        assert_eq!(array.get_cortical_area_id(b), Some(101));
        assert_eq!(array.find_neuron_by_pattern(100, &hash), Some(a));
        assert_eq!(array.find_neuron_by_pattern(101, &hash), Some(b));
        assert_eq!(array.find_neuron_by_pattern(102, &hash), None);

        // Seeing the pattern again in area 100 reactivates only area 100's neuron.
        assert_eq!(array.create_memory_neuron(hash, 100, 1, &config), Some(a));
        assert_eq!(array.get_activation_count(a), Some(2));
        assert_eq!(array.get_activation_count(b), Some(1));

        // Resetting one area leaves the other's neuron and mapping intact.
        assert_eq!(array.reset_cortical_area(100), 1);
        assert_eq!(array.find_neuron_by_pattern(100, &hash), None);
        assert_eq!(array.find_neuron_by_pattern(101, &hash), Some(b));
    }

    #[test]
    fn test_reset() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        // Create some neurons
        for i in 0..5 {
            let pattern_hash = i as u64;
            array.create_memory_neuron(pattern_hash, 100, 0, &config);
        }

        assert_eq!(array.next_available_index, 5);

        array.reset();

        assert_eq!(array.next_available_index, 0);
        let stats = array.get_stats();
        assert_eq!(stats.active_neurons, 0);
    }

    #[test]
    fn test_lifespan_growth_on_reactivation() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 10,
            lifespan_growth_rate: 5.0,
            longterm_threshold: 100,
            max_reactivations: 1000,
            ..MemoryNeuronLifecycleConfig::default()
        };

        let pattern_hash = 0x0101010101010101u64;
        let idx = array
            .create_memory_neuron(pattern_hash, 100, 0, &config)
            .unwrap();

        assert_eq!(array.lifespan_current[idx], 10);

        array.reactivate_memory_neuron(idx, 1);
        assert_eq!(array.lifespan_current[idx], 15);

        array.reactivate_memory_neuron(idx, 2);
        assert_eq!(array.lifespan_current[idx], 20);
    }

    #[test]
    fn test_st_ltm_counts_and_pagination_and_detail() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig::default();

        for i in 0..5 {
            array
                .create_memory_neuron(i as u64, 7, 0, &config)
                .expect("create");
        }
        assert_eq!(array.count_short_term_in_area(7), 5);
        assert_eq!(array.count_long_term_in_area(7), 0);

        array.is_longterm_memory[0] = true;
        assert_eq!(array.count_short_term_in_area(7), 4);
        assert_eq!(array.count_long_term_in_area(7), 1);

        let (page0, total) = array.paginated_neuron_ids_in_area(7, 0, 2);
        assert_eq!(total, 5);
        assert_eq!(page0.len(), 2);

        let nid = page0[0];
        let detail = array.get_memory_neuron_detail(nid).expect("detail");
        assert_eq!(detail.neuron_id, nid);
        assert_eq!(detail.cortical_area_idx, 7);
        assert!(detail.pattern_hash.is_some());
    }

    #[test]
    fn export_and_restore_preserves_only_long_term_memory() {
        let mut array = MemoryNeuronArray::new(1000);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 10,
            lifespan_growth_rate: 5.0,
            longterm_threshold: 20,
            max_reactivations: 1000,
            ..MemoryNeuronLifecycleConfig::default()
        };

        let stm_idx = array.create_memory_neuron(0x11, 3, 0, &config).unwrap();
        let ltm_idx = array.create_memory_neuron(0x22, 3, 0, &config).unwrap();
        array.lifespan_current[ltm_idx] = 25;
        let converted = array.check_longterm_conversion(20);
        assert_eq!(converted, vec![ltm_idx]);
        assert!(!array.is_longterm_memory[stm_idx]);

        let ltm_id = array.neuron_ids[ltm_idx];
        let exported = array.export_long_term_memory_neurons();
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0].neuron_id, ltm_id);
        assert!(exported[0].is_longterm_memory);

        let mut restored = MemoryNeuronArray::new(1000);
        let count = restored
            .restore_long_term_memory_neurons(&exported)
            .unwrap();
        assert_eq!(count, 1);
        let restored_ids: Vec<u32> = restored
            .export_long_term_memory_neurons()
            .iter()
            .map(|n| n.neuron_id)
            .collect();
        assert_eq!(restored_ids, vec![ltm_id]);
        assert_eq!(restored.get_active_neurons_by_area(3).len(), 1);

        let stm_only = vec![MemoryNeuronDetail {
            neuron_id: 50_000_099,
            cortical_area_idx: 3,
            pattern_hash: Some(0x33),
            is_longterm_memory: false,
            is_active: true,
            lifespan_current: 10,
            lifespan_initial: 10,
            lifespan_growth_rate: 5.0,
            creation_burst: 0,
            last_activation_burst: 0,
            activation_count: 1,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: None,
            episode_members: Vec::new(),
        }];
        let skipped = restored
            .restore_long_term_memory_neurons(&stm_only)
            .unwrap();
        assert_eq!(skipped, 0);
        assert!(restored.export_long_term_memory_neurons().is_empty());
    }

    #[test]
    fn change_record_travels_with_detail_restore_and_is_cleaned_on_removal() {
        let mut array = MemoryNeuronArray::new(100);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let idx = array.create_memory_neuron(0x21, 3, 0, &config).unwrap();
        let record = MemoryChangeRecord {
            upstream_areas: vec![1, 2],
            steps: vec![vec![vec![(7, -2)], Vec::new()]],
        };
        array.set_change_record(idx, record.clone());
        array.check_longterm_conversion(100);
        let id = array.get_neuron_id(idx).unwrap();
        let exported = array.export_long_term_memory_neurons();
        assert_eq!(exported[0].change_record.as_ref(), Some(&record));

        let mut restored = MemoryNeuronArray::new(100);
        restored
            .restore_long_term_memory_neurons(&exported)
            .unwrap();
        let restored_idx = restored.find_neuron_index_by_global_id(id).unwrap();
        assert_eq!(restored.change_record(restored_idx), Some(&record));

        restored.remove_neurons_by_id(&[id], MemoryNeuronRemovalReason::Evicted);
        assert!(restored.change_record(restored_idx).is_none());
    }

    #[test]
    fn spatial_signature_indexes_only_long_term_memory() {
        let mut array = MemoryNeuronArray::new(100);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let idx = array.create_memory_neuron(0x11, 3, 0, &config).unwrap();
        array.set_spatial_signature(idx, 0xABCD);
        assert!(array.find_ltm_by_spatial_signature(3, 0xABCD).is_empty());

        let converted = array.check_longterm_conversion(100);
        assert_eq!(converted, vec![idx]);
        assert_eq!(array.find_ltm_by_spatial_signature(3, 0xABCD), vec![idx]);

        array.bind_class_channel(idx, 2);
        array.bind_class_channel(idx, 2);
        assert_eq!(array.get_class_channels(idx), vec![2]);
    }

    // ---- id -> slot map consistency ----

    fn scan_find(array: &MemoryNeuronArray, id: u32) -> Option<usize> {
        (0..array.next_available_index).find(|&i| array.neuron_ids[i] == id && array.is_active[i])
    }

    /// For every id in `ids`, the map agrees with an active-only linear scan and
    /// `is_active_memory_neuron` matches `get_memory_neuron_detail(..).is_some()`.
    fn assert_map_consistent(array: &MemoryNeuronArray, ids: &[u32]) {
        for &id in ids {
            assert_eq!(
                array.find_neuron_index_by_global_id(id),
                scan_find(array, id),
                "id {id}"
            );
            assert_eq!(
                array.is_active_memory_neuron(id),
                array.get_memory_neuron_detail(id).is_some(),
                "id {id}"
            );
        }
        let active = array.is_active[..array.next_available_index]
            .iter()
            .filter(|&&a| a)
            .count();
        assert_eq!(array.neuron_id_to_index.len(), active);
    }

    fn id_of(array: &MemoryNeuronArray, idx: usize) -> u32 {
        array.neuron_ids[idx]
    }

    fn short_config(lifespan: u32) -> MemoryNeuronLifecycleConfig {
        MemoryNeuronLifecycleConfig {
            initial_lifespan: lifespan,
            lifespan_growth_rate: 1.0,
            longterm_threshold: 1000,
            max_reactivations: 1000,
            ..MemoryNeuronLifecycleConfig::default()
        }
    }

    #[test]
    fn id_map_tracks_create_expire_reuse_and_resets() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = short_config(1);
        let i0 = array.create_memory_neuron(1, 7, 1, &cfg).unwrap();
        let i1 = array.create_memory_neuron(2, 7, 1, &cfg).unwrap();
        let i2 = array.create_memory_neuron(3, 9, 1, &cfg).unwrap();
        let (a, b, c) = (id_of(&array, i0), id_of(&array, i1), id_of(&array, i2));
        assert_map_consistent(&array, &[a, b, c, 0, 9999]);
        assert!(array.is_active_memory_neuron(a));
        assert!(!array.is_active_memory_neuron(9999));

        // Expire all: map empties, ids are no longer active.
        array.age_memory_neurons(5);
        assert_map_consistent(&array, &[a, b, c]);
        assert!(!array.is_active_memory_neuron(a));

        // Reuse a freed slot with a new pattern: old id gone, new id found.
        let ni = array.create_memory_neuron(10, 7, 6, &cfg).unwrap();
        let n = id_of(&array, ni);
        assert!(ni < 3, "freed slot is reused");
        assert!(array.is_active_memory_neuron(n));
        assert_eq!(array.find_neuron_index_by_global_id(n), Some(ni));
        let old_in_slot = [a, b, c]
            .into_iter()
            .filter(|&x| x != n)
            .collect::<Vec<_>>();
        for id in &old_in_slot {
            assert!(!array.is_active_memory_neuron(*id));
        }
        assert_map_consistent(&array, &[a, b, c, n]);

        // Area reset.
        let j = array.create_memory_neuron(11, 9, 6, &cfg).unwrap();
        let m = id_of(&array, j);
        assert_map_consistent(&array, &[a, b, c, n, m]);
        array.reset_cortical_area(9);
        assert!(!array.is_active_memory_neuron(m));
        assert!(array.is_active_memory_neuron(n));
        assert_map_consistent(&array, &[a, b, c, n, m]);

        // Full reset.
        array.reset();
        assert!(array.neuron_id_to_index.is_empty());
        assert_map_consistent(&array, &[a, b, c, n, m]);
    }

    #[test]
    fn id_map_rebuilt_by_restore() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = short_config(10);
        let i0 = array.create_memory_neuron(1, 7, 1, &cfg).unwrap();
        let i1 = array.create_memory_neuron(2, 7, 1, &cfg).unwrap();
        let (a, b) = (id_of(&array, i0), id_of(&array, i1));
        array.is_longterm_memory[i0] = true;
        let exported = array.export_long_term_memory_neurons();
        assert_eq!(exported.len(), 1);

        let mut restored = MemoryNeuronArray::new(16);
        restored
            .restore_long_term_memory_neurons(&exported)
            .unwrap();
        assert!(restored.is_active_memory_neuron(a));
        assert!(!restored.is_active_memory_neuron(b));
        assert_map_consistent(&restored, &[a, b]);
    }

    #[test]
    fn create_path_match_is_tallied_per_area_and_drained() {
        let mut array = MemoryNeuronArray::new(16);
        let config = evict_cfg(5, 1000, 0, LtmEviction::Lru);
        let a = array.create_memory_neuron(1, 7, 10, &config).unwrap();
        array.create_memory_neuron(2, 8, 10, &config).unwrap();
        // Same pattern in the same area again: reactivation through create (scan/kernel path).
        assert_eq!(array.create_memory_neuron(1, 7, 11, &config), Some(a));
        assert_eq!(array.create_memory_neuron(1, 7, 12, &config), Some(a));
        // Direct reactivation (episodic path).
        assert!(array.reactivate_memory_neuron(a, 13));
        let tally = array.drain_reactivations();
        assert_eq!(tally.get(&7), Some(&3));
        assert_eq!(tally.get(&8), None);
        assert!(array.drain_reactivations().is_empty(), "drained");
    }

    #[test]
    fn detail_page_carries_lifecycle_fields_in_id_order() {
        let mut array = MemoryNeuronArray::new(16);
        let config = evict_cfg(5, 1000, 0, LtmEviction::Lru);
        let first = array.create_memory_neuron(1, 7, 10, &config).unwrap();
        array.create_memory_neuron(2, 7, 12, &config).unwrap();
        array.create_memory_neuron(3, 7, 13, &config).unwrap();
        array.reactivate_memory_neuron(first, 20);
        let (page, total) = array.paginated_neuron_details_in_area(7, 0, 2);
        assert_eq!((page.len(), total), (2, 3));
        let (ids, _) = array.paginated_neuron_ids_in_area(7, 0, 2);
        assert_eq!(page.iter().map(|d| d.neuron_id).collect::<Vec<_>>(), ids);
        let d = page.iter().find(|d| d.creation_burst == 10).unwrap();
        assert_eq!(d.last_activation_burst, 20);
        assert_eq!(d.activation_count, 2);
        assert!(d.lifespan_current > 5, "lifespan grew on reactivation");
        assert!(!d.is_longterm_memory);
        let (tail, _) = array.paginated_neuron_details_in_area(7, 2, 2);
        assert_eq!(tail.len(), 1);
    }

    // ---- Area cap, pool-full eviction, ordered indexes ----

    fn evict_cfg(
        lifespan: u32,
        threshold: u32,
        cap: u32,
        eviction: LtmEviction,
    ) -> MemoryNeuronLifecycleConfig {
        MemoryNeuronLifecycleConfig {
            initial_lifespan: lifespan,
            lifespan_growth_rate: 1.0,
            longterm_threshold: threshold,
            max_reactivations: 1000,
            memory_neuron_cap: cap,
            ltm_eviction: eviction,
        }
    }

    /// Everything the array keeps about `neuron_id` is gone.
    fn assert_fully_gone(array: &MemoryNeuronArray, neuron_id: u32, area: u32, pattern: u64) {
        assert!(!array.is_active_memory_neuron(neuron_id), "id map");
        assert!(array.get_memory_neuron_detail(neuron_id).is_none());
        assert!(
            array.find_neuron_by_pattern(area, &pattern).is_none(),
            "pattern map"
        );
        assert!(
            !array.get_active_neurons_by_area(area).contains(&neuron_id),
            "area index"
        );
        assert!(!array.neuron_id_to_index.contains_key(&neuron_id));
        assert!(!array.pattern_hash_to_index.contains_key(&(area, pattern)));
    }

    #[test]
    fn area_cap_evicts_least_recently_used_ltm() {
        let mut array = MemoryNeuronArray::new(64);
        // Lifespan equals the threshold, so a conversion pass makes every neuron LTM.
        let cfg = evict_cfg(5, 5, 3, LtmEviction::Lru);
        let mut ids = Vec::new();
        for (pattern, burst) in [(1u64, 1u64), (2, 2), (3, 3)] {
            let idx = array.create_memory_neuron(pattern, 7, burst, &cfg).unwrap();
            ids.push(array.neuron_ids[idx]);
        }
        assert_eq!(array.check_longterm_conversion(5).len(), 3);
        // Pattern 1 recurs, so pattern 2 is now the least recently used.
        let again = array.create_memory_neuron(1, 7, 4, &cfg).unwrap();
        assert_eq!(array.neuron_ids[again], ids[0]);
        assert!(array.drain_removed_neurons().is_empty());

        let new_idx = array.create_memory_neuron(4, 7, 5, &cfg).unwrap();
        assert_eq!(array.area_neuron_count(7), 3, "cap holds");
        assert_fully_gone(&array, ids[1], 7, 2);
        assert!(array.is_active_memory_neuron(ids[0]));
        assert!(array.is_active_memory_neuron(ids[2]));
        assert!(array.is_active_memory_neuron(array.neuron_ids[new_idx]));
        let removed = array.drain_removed_neurons();
        assert_eq!(
            removed,
            vec![RemovedMemoryNeuron {
                neuron_id: ids[1],
                area_idx: 7,
                was_longterm: true,
                reason: MemoryNeuronRemovalReason::Evicted,
                counted_in_stats: true,
            }]
        );
        assert_eq!(array.pool_in_use(), 3);
        assert_eq!(array.pool_ltm(), 2, "the new neuron is short-term");
    }

    #[test]
    fn area_cap_evicts_lowest_lifespan_short_term_before_any_long_term() {
        let mut array = MemoryNeuronArray::new(64);
        let cfg = evict_cfg(5, 6, 3, LtmEviction::Lru);
        let old_ltm_idx = array.create_memory_neuron(1, 7, 1, &cfg).unwrap();
        let old_ltm = array.neuron_ids[old_ltm_idx];
        array.convert_to_longterm(old_ltm_idx);
        let long_life = array.create_memory_neuron(2, 7, 2, &cfg).unwrap();
        let short_life = array.create_memory_neuron(3, 7, 2, &cfg).unwrap();
        let (long_id, short_id) = (array.neuron_ids[long_life], array.neuron_ids[short_life]);
        // Reactivate one STM neuron twice so its lifespan is higher than the other's.
        array.create_memory_neuron(2, 7, 3, &cfg).unwrap();
        array.create_memory_neuron(2, 7, 4, &cfg).unwrap();
        assert!(array.lifespan_current[long_life] > array.lifespan_current[short_life]);

        array.create_memory_neuron(9, 7, 5, &cfg).unwrap();
        assert_fully_gone(&array, short_id, 7, 3);
        assert!(
            array.is_active_memory_neuron(old_ltm),
            "LTM is spared while STM exists"
        );
        assert!(array.is_active_memory_neuron(long_id));
        let removed = array.drain_removed_neurons();
        assert_eq!(removed.len(), 1);
        assert!(!removed[0].was_longterm);
        assert_eq!(removed[0].reason, MemoryNeuronRemovalReason::Evicted);
    }

    #[test]
    fn pool_full_evicts_from_the_most_populated_lru_area() {
        let mut array = MemoryNeuronArray::new(4);
        let cfg = evict_cfg(5, 5, 0, LtmEviction::Lru);
        let mut first_area_ids = Vec::new();
        for (pattern, burst) in [(1u64, 1u64), (2, 2), (3, 3), (4, 4)] {
            let idx = array
                .create_memory_neuron(pattern, 10, burst, &cfg)
                .unwrap();
            first_area_ids.push(array.neuron_ids[idx]);
        }
        array.check_longterm_conversion(5);
        assert_eq!(array.pool_ltm(), 4);
        assert!(array.pool_full());

        // A second area succeeds by evicting the first area's least recently used LTM.
        let idx = array.create_memory_neuron(77, 20, 6, &cfg).unwrap();
        assert_eq!(array.cortical_area_ids[idx], 20);
        assert_fully_gone(&array, first_area_ids[0], 10, 1);
        assert_eq!(array.area_neuron_count(10), 3);
        assert_eq!(array.area_neuron_count(20), 1);
        assert_eq!(array.pool_in_use(), 4);
        let removed = array.drain_removed_neurons();
        assert_eq!(removed.len(), 1);
        assert_eq!((removed[0].area_idx, removed[0].was_longterm), (10, true));

        // Next time the first area is still the most populated, so it pays again.
        array.create_memory_neuron(78, 20, 7, &cfg).unwrap();
        assert_eq!(array.area_neuron_count(10), 2);
        assert_eq!(array.area_neuron_count(20), 2);
        // Equal counts: the lowest area idx is the victim area.
        array.create_memory_neuron(79, 20, 8, &cfg).unwrap();
        assert_eq!(array.area_neuron_count(10), 1);
        assert_eq!(array.area_neuron_count(20), 3);
    }

    #[test]
    fn frozen_area_is_never_an_eviction_victim_and_reactivation_only_counts() {
        let mut array = MemoryNeuronArray::new(4);
        let cfg = evict_cfg(5, 5, 0, LtmEviction::Lru);
        let frozen: HashSet<u32> = [10u32].into_iter().collect();
        for (pattern, burst) in [(1u64, 1u64), (2, 2), (3, 3), (4, 4)] {
            array
                .create_memory_neuron(pattern, 10, burst, &cfg)
                .unwrap();
        }
        assert!(array.pool_full());
        // The only populated area is frozen: another area's creation finds no victim.
        assert!(array
            .create_memory_neuron_except(77, 20, 6, &cfg, &frozen)
            .is_none());
        assert_eq!(array.area_neuron_count(10), 4);
        assert!(array.drain_removed_neurons().is_empty(), "evicted = 0");
        // The same call with no frozen area evicts, proving the guard is what held it back.
        assert!(array
            .create_memory_neuron_except(77, 20, 6, &cfg, &HashSet::new())
            .is_some());
        assert_eq!(array.drain_removed_neurons().len(), 1);

        // Reactivation inside a frozen area counts but changes nothing on the neuron.
        let idx = array.find_neuron_by_pattern(10, &2).unwrap();
        let (last, count, life) = (
            array.last_activation_burst[idx],
            array.activation_count[idx],
            array.lifespan_current[idx],
        );
        array.drain_reactivations();
        array
            .create_memory_neuron_except(2, 10, 50, &cfg, &frozen)
            .unwrap();
        assert_eq!(array.drain_reactivations().get(&10), Some(&1));
        assert_eq!(
            (
                array.last_activation_burst[idx],
                array.activation_count[idx],
                array.lifespan_current[idx]
            ),
            (last, count, life)
        );
        // An unfrozen area's own cap eviction is refused for a frozen creator too.
        let capped = evict_cfg(5, 100, 1, LtmEviction::Lru);
        assert!(array
            .create_memory_neuron_except(900, 10, 51, &capped, &frozen)
            .is_none());
    }

    #[test]
    fn pool_full_never_takes_from_a_none_area_and_none_creator_fails() {
        let mut array = MemoryNeuronArray::new(2);
        let lru = evict_cfg(5, 100, 0, LtmEviction::Lru);
        let keep = evict_cfg(5, 100, 0, LtmEviction::None);
        array.set_area_eviction(10, LtmEviction::None);
        array.create_memory_neuron(1, 10, 1, &keep).unwrap();
        array.create_memory_neuron(2, 10, 2, &keep).unwrap();

        // Another area cannot evict from the protected area.
        assert!(array.create_memory_neuron(3, 20, 3, &lru).is_none());
        assert_eq!(array.area_neuron_count(10), 2);
        assert!(array.drain_removed_neurons().is_empty());
        // The protected area itself fails too: none keeps today's behavior.
        assert!(array.create_memory_neuron(4, 10, 3, &keep).is_none());
        assert_eq!(array.pool_in_use(), 2);
    }

    #[test]
    fn area_cap_with_none_keeps_the_failure() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = evict_cfg(5, 100, 2, LtmEviction::None);
        assert!(array.create_memory_neuron(1, 7, 1, &cfg).is_some());
        assert!(array.create_memory_neuron(2, 7, 2, &cfg).is_some());
        assert!(array.create_memory_neuron(3, 7, 3, &cfg).is_none());
        assert_eq!(array.area_neuron_count(7), 2);
        // A recurring pattern still reactivates at the cap.
        assert!(array.create_memory_neuron(1, 7, 4, &cfg).is_some());
        // A different area has its own count.
        assert!(array.create_memory_neuron(3, 8, 3, &cfg).is_some());
    }

    #[test]
    fn neurons_touched_this_burst_are_never_victims() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = evict_cfg(5, 100, 1, LtmEviction::Lru);
        assert!(array.create_memory_neuron(1, 7, 3, &cfg).is_some());
        // Same burst, new pattern, cap 1: the only neuron was created this burst.
        assert!(array.create_memory_neuron(2, 7, 3, &cfg).is_none());
        assert!(array.create_memory_neuron(2, 7, 4, &cfg).is_some());
    }

    #[test]
    fn lowering_the_cap_evicts_one_neuron_per_creation() {
        let mut array = MemoryNeuronArray::new(16);
        let wide = evict_cfg(50, 1000, 0, LtmEviction::Lru);
        for pattern in 1..=5u64 {
            array
                .create_memory_neuron(pattern, 7, pattern, &wide)
                .unwrap();
        }
        let narrow = evict_cfg(50, 1000, 2, LtmEviction::Lru);
        assert_eq!(array.area_neuron_count(7), 5, "no mass eviction");
        array.create_memory_neuron(6, 7, 6, &narrow).unwrap();
        assert_eq!(array.area_neuron_count(7), 5, "one out, one in");
        array.create_memory_neuron(7, 7, 7, &narrow).unwrap();
        assert_eq!(array.area_neuron_count(7), 5);
        assert_eq!(array.drain_removed_neurons().len(), 2);
    }

    #[test]
    fn expiry_is_recorded_as_a_removal() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = evict_cfg(1, 100, 0, LtmEviction::Lru);
        let idx = array.create_memory_neuron(1, 7, 1, &cfg).unwrap();
        let id = array.neuron_ids[idx];
        array.age_memory_neurons(1);
        assert!(
            array.drain_removed_neurons().is_empty(),
            "matched this burst"
        );
        array.age_memory_neurons(2);
        assert_eq!(
            array.drain_removed_neurons(),
            vec![RemovedMemoryNeuron {
                neuron_id: id,
                area_idx: 7,
                was_longterm: false,
                reason: MemoryNeuronRemovalReason::Expired,
                counted_in_stats: true,
            }]
        );
        assert_eq!(array.pool_in_use(), 0);
    }

    #[test]
    fn id_allocation_failure_returns_the_slot() {
        let mut array = MemoryNeuronArray::new(4);
        // Reserving the last id of the range leaves nothing to allocate.
        assert!(array
            .id_manager
            .reserve_memory_neuron_id(crate::neuron_id_manager::MEMORY_NEURON_ID_MAX));
        let cfg = evict_cfg(5, 100, 0, LtmEviction::Lru);
        assert!(array.create_memory_neuron(1, 7, 1, &cfg).is_none());
        assert_eq!(
            array.reusable_indices.len(),
            1,
            "slot is returned, not leaked"
        );
        assert_eq!(array.pool_in_use(), 0);
        assert!(array.create_memory_neuron(2, 7, 2, &cfg).is_none());
        assert_eq!(array.reusable_indices.len(), 1);
    }

    #[test]
    fn restore_keeps_the_most_recent_records_when_over_capacity() {
        let detail = |id: u32, area: u32, last: u64| MemoryNeuronDetail {
            neuron_id: crate::neuron_id_manager::MEMORY_NEURON_ID_START + id,
            cortical_area_idx: area,
            pattern_hash: Some(u64::from(id)),
            is_longterm_memory: true,
            is_active: true,
            lifespan_current: 100,
            lifespan_initial: 20,
            lifespan_growth_rate: 3.0,
            creation_burst: 0,
            last_activation_burst: last,
            activation_count: 1,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: None,
            episode_members: Vec::new(),
        };
        // Pool of 3, five records: the three most recent survive and the call is Ok.
        let mut array = MemoryNeuronArray::new(3);
        let records: Vec<_> = (0..5).map(|i| detail(i, 7, u64::from(i) * 10)).collect();
        assert_eq!(array.restore_long_term_memory_neurons(&records), Ok(3));
        assert_eq!(array.pool_in_use(), 3);
        for kept in [2u32, 3, 4] {
            assert!(array
                .is_active_memory_neuron(crate::neuron_id_manager::MEMORY_NEURON_ID_START + kept));
        }
        for dropped in [0u32, 1] {
            assert!(!array.is_active_memory_neuron(
                crate::neuron_id_manager::MEMORY_NEURON_ID_START + dropped
            ));
        }

        // Area cap of 2 in a roomy pool: keep the two most recent of that area only.
        let mut array = MemoryNeuronArray::new(16);
        array.set_area_cap(7, 2);
        let mut records: Vec<_> = (0..4).map(|i| detail(i, 7, u64::from(i) * 10)).collect();
        records.push(detail(10, 8, 1));
        assert_eq!(array.restore_long_term_memory_neurons(&records), Ok(3));
        assert_eq!(array.area_neuron_count(7), 2);
        assert_eq!(array.area_neuron_count(8), 1);
        assert!(array.is_active_memory_neuron(crate::neuron_id_manager::MEMORY_NEURON_ID_START + 3));
        assert!(array.is_active_memory_neuron(crate::neuron_id_manager::MEMORY_NEURON_ID_START + 2));
        assert!(!array.is_active_memory_neuron(crate::neuron_id_manager::MEMORY_NEURON_ID_START));
    }

    #[test]
    fn restore_reserves_dropped_ids_queues_their_removal_and_skips_bad_records() {
        use crate::neuron_id_manager::{MEMORY_NEURON_ID_MAX, MEMORY_NEURON_ID_START as START};
        let detail = |id: u32, area: u32, last: u64| MemoryNeuronDetail {
            neuron_id: id,
            cortical_area_idx: area,
            pattern_hash: Some(u64::from(id)),
            is_longterm_memory: true,
            is_active: true,
            lifespan_current: 100,
            lifespan_initial: 20,
            lifespan_growth_rate: 3.0,
            creation_burst: 0,
            last_activation_burst: last,
            activation_count: 1,
            spatial_signature: None,
            class_channels: Vec::new(),
            class_channel_weights: Vec::new(),
            change_record: None,
            episode_members: Vec::new(),
        };
        // Pool of 2. The oldest record has the highest id, so it is dropped while its id is
        // above every kept id. A duplicate and an out-of-range record must not fail the call.
        let mut array = MemoryNeuronArray::new(2);
        let records = vec![
            detail(START + 1, 7, 30),
            detail(START + 2, 7, 20),
            detail(START + 50, 7, 10),
            detail(START + 2, 7, 5),
            detail(42, 7, 40),
        ];
        assert_eq!(array.restore_long_term_memory_neurons(&records), Ok(2));
        assert!(array.is_active_memory_neuron(START + 1));
        assert!(array.is_active_memory_neuron(START + 2));
        let removed = array.drain_removed_neurons();
        assert!(removed.iter().any(|r| r.neuron_id == START + 50
            && r.area_idx == 7
            && r.reason == MemoryNeuronRemovalReason::Evicted
            && !r.counted_in_stats));

        // Fresh ids start past every offered id, including the dropped one.
        let cfg = evict_cfg(5, 100, 0, LtmEviction::Lru);
        let idx = array.create_memory_neuron(9, 8, 50, &cfg).unwrap();
        assert!(
            array.neuron_ids[idx] > START + 50,
            "{}",
            array.neuron_ids[idx]
        );
        let _ = MEMORY_NEURON_ID_MAX;
    }

    /// Brute-force victim for one area, mirroring the documented rule.
    fn brute_victim(array: &MemoryNeuronArray, area: u32, burst: u64) -> Option<usize> {
        let live = |i: usize| {
            array.is_active[i]
                && array.cortical_area_ids[i] == area
                && array.last_activation_burst[i] != burst
        };
        (0..array.next_available_index)
            .filter(|&i| live(i) && !array.is_longterm_memory[i])
            .min_by_key(|&i| (array.lifespan_current[i], i))
            .or_else(|| {
                (0..array.next_available_index)
                    .filter(|&i| live(i) && array.is_longterm_memory[i])
                    .min_by_key(|&i| (array.last_activation_burst[i], i))
            })
    }

    #[test]
    fn ordered_indexes_match_a_brute_force_scan_under_random_use() {
        let mut array = MemoryNeuronArray::new(40);
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for burst in 1..400u64 {
            for _ in 0..(next() % 3) {
                let area = (next() % 3) as u32 + 1;
                let pattern = next() % 12;
                let cfg = evict_cfg(
                    (next() % 6) as u32 + 1,
                    8,
                    if area == 2 { 4 } else { 0 },
                    LtmEviction::Lru,
                );
                array.create_memory_neuron(pattern, area, burst, &cfg);
            }
            array.check_longterm_conversion(8);
            array.age_memory_neurons(burst);
            array.drain_removed_neurons();

            let active = array.is_active[..array.next_available_index]
                .iter()
                .filter(|&&a| a)
                .count();
            assert_eq!(array.pool_in_use(), active, "burst {burst}");
            let ltm = (0..array.next_available_index)
                .filter(|&i| array.is_active[i] && array.is_longterm_memory[i])
                .count();
            assert_eq!(array.pool_ltm(), ltm, "burst {burst}");
            for area in 1..=3u32 {
                for probe_burst in [burst, burst + 1] {
                    assert_eq!(
                        array.pick_victim(area, probe_burst),
                        brute_victim(&array, area, probe_burst),
                        "burst {burst} area {area} probe {probe_burst}"
                    );
                }
            }
        }
    }

    // ---- episode neurons (`memory.capture`) ----

    fn states(array: &mut MemoryNeuronArray, n: u64, area: u32, burst: u64) -> Vec<u32> {
        let config = MemoryNeuronLifecycleConfig::default();
        (0..n)
            .map(|h| {
                let idx = array
                    .create_memory_neuron(1000 + h, area, burst, &config)
                    .unwrap();
                array.get_neuron_id(idx).unwrap()
            })
            .collect()
    }

    #[test]
    fn an_episode_with_the_same_ordered_members_is_reactivated_not_duplicated() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig::default();
        let members = states(&mut array, 3, 1, 1);
        let first = array.create_episode_neuron(&members, 1, 2, &config, &HashSet::new());
        let EpisodeCreate::Created(idx) = first else {
            panic!("{first:?}")
        };
        let again = array.create_episode_neuron(&members, 1, 3, &config, &HashSet::new());
        assert_eq!(again, EpisodeCreate::Reactivated(idx));
        assert_eq!(array.activation_count[idx], 2);
        // The order is part of the identity.
        let reversed: Vec<u32> = members.iter().rev().copied().collect();
        assert!(matches!(
            array.create_episode_neuron(&reversed, 1, 4, &config, &HashSet::new()),
            EpisodeCreate::Created(_)
        ));
        assert_eq!(array.episode_count_in_area(1), 2);
        assert_ne!(
            episode_pattern_hash(&members),
            episode_pattern_hash(&reversed)
        );
    }

    #[test]
    fn a_hash_hit_with_a_different_member_list_makes_nothing() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig::default();
        let members = states(&mut array, 3, 1, 1);
        let EpisodeCreate::Created(idx) =
            array.create_episode_neuron(&members[..2], 1, 2, &config, &HashSet::new())
        else {
            panic!("created");
        };
        // Force a collision: the hash of the other list points at the first episode's slot.
        let other = &members[1..];
        array
            .pattern_hash_to_index
            .insert((1, episode_pattern_hash(other)), idx);
        let count_before = array.area_neuron_count(1);
        let outcome = array.create_episode_neuron(other, 1, 3, &config, &HashSet::new());
        assert_eq!(outcome, EpisodeCreate::HashMismatch);
        assert_eq!(
            array.area_neuron_count(1),
            count_before,
            "nothing was created"
        );
        assert_eq!(
            array.episode_members_of(array.neuron_ids[idx]),
            Some(&members[..2])
        );
    }

    #[test]
    fn making_room_for_an_episode_never_evicts_its_members() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig {
            memory_neuron_cap: 3,
            ..Default::default()
        };
        let members = states(&mut array, 3, 1, 1);
        // At the cap with only members to evict: skipped.
        assert_eq!(
            array.create_episode_neuron(&members, 1, 5, &config, &HashSet::new()),
            EpisodeCreate::NoRoom
        );
        assert_eq!(array.area_neuron_count(1), 3);
        for id in &members {
            assert!(array.is_active_memory_neuron(*id));
        }
        // One extra (non-member) state is the victim instead.
        let config4 = MemoryNeuronLifecycleConfig {
            memory_neuron_cap: 4,
            ..Default::default()
        };
        let extra = array
            .create_memory_neuron(5000, 1, 2, &config4)
            .and_then(|i| array.get_neuron_id(i))
            .unwrap();
        let outcome = array.create_episode_neuron(&members, 1, 5, &config4, &HashSet::new());
        assert!(matches!(outcome, EpisodeCreate::Created(_)), "{outcome:?}");
        assert!(!array.is_active_memory_neuron(extra), "the non-member went");
        for id in &members {
            assert!(array.is_active_memory_neuron(*id));
        }
    }

    #[test]
    fn a_member_removed_takes_its_episodes_and_an_episode_removed_leaves_its_members() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig::default();
        let members = states(&mut array, 3, 1, 1);
        let EpisodeCreate::Created(idx) =
            array.create_episode_neuron(&members, 1, 2, &config, &HashSet::new())
        else {
            panic!("created");
        };
        let episode = array.neuron_ids[idx];
        array.remove_neurons_by_id(&[episode], MemoryNeuronRemovalReason::Requested);
        for id in &members {
            assert!(array.is_active_memory_neuron(*id), "members stay");
        }
        assert!(array.episodes_of_member.is_empty() && array.episode_members.is_empty());
        array.drain_removed_neurons();

        let EpisodeCreate::Created(idx) =
            array.create_episode_neuron(&members, 1, 3, &config, &HashSet::new())
        else {
            panic!("created");
        };
        let episode = array.neuron_ids[idx];
        array.remove_neurons_by_id(&[members[1]], MemoryNeuronRemovalReason::Requested);
        assert!(
            !array.is_active_memory_neuron(episode),
            "the episode went with its member"
        );
        let removed = array.drain_removed_neurons();
        assert!(removed.iter().any(
            |r| r.neuron_id == episode && r.reason == MemoryNeuronRemovalReason::MemberRemoved
        ));
        assert!(array.episodes_of_member.is_empty() && array.episode_members.is_empty());
    }

    #[test]
    fn an_episode_becomes_long_term_only_once_all_its_members_are() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig::default();
        let members = states(&mut array, 2, 1, 1);
        let EpisodeCreate::Created(idx) =
            array.create_episode_neuron(&members, 1, 2, &config, &HashSet::new())
        else {
            panic!("created");
        };
        let episode = array.neuron_ids[idx];
        let threshold = config.longterm_threshold;
        // Boosted to the threshold, but one member is still short-term.
        array.boost_lifespan_by_id(members[0], 100.0, threshold);
        assert_eq!(
            array.boost_lifespan_by_id(episode, 100.0, threshold),
            LifespanBoost::Boosted
        );
        assert!(!array.is_longterm_memory[idx]);
        let converted = array.check_longterm_conversion_by_area_except(
            &HashMap::new(),
            threshold,
            &HashSet::new(),
        );
        assert!(!converted.contains(&idx));
        // The last member converts; the episode follows in the same pass.
        array.boost_lifespan_by_id(members[1], 100.0, threshold);
        let converted = array.check_longterm_conversion_by_area_except(
            &HashMap::new(),
            threshold,
            &HashSet::new(),
        );
        assert!(converted.contains(&idx));
        assert!(array.is_longterm_memory[idx]);
    }

    #[test]
    fn an_episode_and_its_member_list_survive_export_and_restore() {
        let mut array = MemoryNeuronArray::new(64);
        let config = MemoryNeuronLifecycleConfig::default();
        let members = states(&mut array, 3, 1, 1);
        let threshold = config.longterm_threshold;
        for id in &members {
            array.boost_lifespan_by_id(*id, 100.0, threshold);
        }
        let EpisodeCreate::Created(idx) =
            array.create_episode_neuron(&members, 1, 2, &config, &HashSet::new())
        else {
            panic!("created");
        };
        let episode = array.neuron_ids[idx];
        array.boost_lifespan_by_id(episode, 100.0, threshold);
        assert!(array.is_longterm_memory[idx]);
        let exported = array.export_long_term_memory_neurons();
        assert_eq!(exported.iter().filter(|d| d.is_episode()).count(), 1);

        let mut restored = MemoryNeuronArray::new(64);
        restored
            .restore_long_term_memory_neurons(&exported)
            .unwrap();
        assert_eq!(
            restored.episode_members_of(episode),
            Some(members.as_slice())
        );
        // Its member index works again: removing a member removes the episode.
        restored.remove_neurons_by_id(&[members[2]], MemoryNeuronRemovalReason::Requested);
        assert!(!restored.is_active_memory_neuron(episode));

        // An episode whose member did not come back is dropped.
        let mut partial: Vec<MemoryNeuronDetail> = exported
            .iter()
            .filter(|d| d.neuron_id != members[0])
            .cloned()
            .collect();
        partial.sort_by_key(|d| d.neuron_id);
        let mut dropped = MemoryNeuronArray::new(64);
        dropped.restore_long_term_memory_neurons(&partial).unwrap();
        assert!(!dropped.is_active_memory_neuron(episode));
    }
}

#[cfg(test)]
mod forget_tests {
    use super::*;

    fn life(initial: u32, growth: f32, threshold: u32) -> MemoryNeuronLifecycleConfig {
        MemoryNeuronLifecycleConfig {
            initial_lifespan: initial,
            lifespan_growth_rate: growth,
            longterm_threshold: threshold,
            ..MemoryNeuronLifecycleConfig::default()
        }
    }

    fn make(
        array: &mut MemoryNeuronArray,
        hash: u64,
        area: u32,
        burst: u64,
        cfg: &MemoryNeuronLifecycleConfig,
    ) -> (usize, u32) {
        let idx = array.create_memory_neuron(hash, area, burst, cfg).unwrap();
        let id = array.get_neuron_id(idx).unwrap();
        (idx, id)
    }

    fn retouch_activation(array: &mut MemoryNeuronArray, idx: usize, burst: u64) {
        array.order_remove(idx);
        array.last_activation_burst[idx] = burst;
        array.order_insert(idx);
    }

    fn apply(signal: f32, window: u32) -> HashMap<u32, ForgetAreaApply> {
        let mut map = HashMap::new();
        map.insert(
            1,
            ForgetAreaApply {
                signal,
                window,
                demoted: 0,
            },
        );
        map
    }

    #[test]
    fn full_strength_clears_unmatched_short_term_and_half_scales() {
        let mut array = MemoryNeuronArray::new(32);
        let cfg = life(20, 1.0, 1000);
        let (a, _) = make(&mut array, 1, 1, 1, &cfg);
        let (b, _) = make(&mut array, 2, 1, 1, &cfg);
        array.order_remove(b);
        array.lifespan_current[b] = 21;
        array.order_insert(b);
        let mut forget = apply(0.5, 4);
        array.age_memory_neurons_with_forget(5, &HashSet::new(), &mut forget, &HashSet::new());
        assert_eq!(array.lifespan_current[a], 10);
        assert_eq!(array.lifespan_current[b], 10);
        assert!(array.is_active[a] && array.is_active[b]);

        let mut array = MemoryNeuronArray::new(8);
        let (idx, id) = make(&mut array, 3, 1, 1, &life(8, 1.0, 1000));
        let mut forget = apply(1.0, 4);
        let died =
            array.age_memory_neurons_with_forget(4, &HashSet::new(), &mut forget, &HashSet::new());
        assert_eq!(died, vec![idx]);
        assert!(!array.is_active_memory_neuron(id));
        assert_eq!(forget.get(&1).unwrap().demoted, 0);
    }

    #[test]
    fn frozen_area_ignores_forget_and_a_protected_slot_is_not_demoted() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = life(12, 1.0, 1000);
        let (stm, _) = make(&mut array, 1, 1, 1, &cfg);
        let (ltm, ltm_id) = make(&mut array, 2, 1, 1, &cfg);
        array.promote_to_longterm_by_id(ltm_id).unwrap();
        retouch_activation(&mut array, ltm, 1);
        array.last_recall_burst[ltm] = 10;
        let mut frozen = HashSet::new();
        frozen.insert(1);
        let before = array.lifespan_current[stm];
        let mut forget = apply(1.0, 20);
        array.age_memory_neurons_with_forget(12, &frozen, &mut forget, &HashSet::new());
        assert_eq!(array.lifespan_current[stm], before);
        assert!(array.is_longterm_memory[ltm]);
        assert_eq!(forget.get(&1).unwrap().demoted, 0);

        let mut array = MemoryNeuronArray::new(8);
        let (idx, id) = make(&mut array, 4, 1, 1, &cfg);
        array.promote_to_longterm_by_id(id).unwrap();
        retouch_activation(&mut array, idx, 1);
        array.last_recall_burst[idx] = 10;
        let mut protected = HashSet::new();
        protected.insert(id);
        let mut forget = apply(1.0, 20);
        array.age_memory_neurons_with_forget(12, &HashSet::new(), &mut forget, &protected);
        assert!(array.is_longterm_memory[idx]);
        assert_eq!(forget.get(&1).unwrap().demoted, 0);
    }

    #[test]
    fn recall_inside_the_window_demotes_and_one_burst_older_does_not() {
        let mut array = MemoryNeuronArray::new(8);
        let cfg = life(20, 1.0, 1000);
        let (inside, inside_id) = make(&mut array, 1, 1, 1, &cfg);
        let (outside, outside_id) = make(&mut array, 2, 1, 1, &cfg);
        array.promote_to_longterm_by_id(inside_id).unwrap();
        array.promote_to_longterm_by_id(outside_id).unwrap();
        retouch_activation(&mut array, inside, 1);
        retouch_activation(&mut array, outside, 1);
        let current = 100u64;
        let window = 5u32;
        array.last_recall_burst[inside] = current - u64::from(window);
        array.last_recall_burst[outside] = current - u64::from(window) - 1;
        let mut forget = apply(0.5, window);
        array.age_memory_neurons_with_forget(
            current,
            &HashSet::new(),
            &mut forget,
            &HashSet::new(),
        );
        assert!(!array.is_longterm_memory[inside]);
        assert_eq!(array.lifespan_current[inside], 10);
        assert!(array.is_longterm_memory[outside]);
        assert_eq!(forget.get(&1).unwrap().demoted, 1);
        let exported = array.export_long_term_memory_neurons();
        let ids: Vec<u32> = exported.iter().map(|d| d.neuron_id).collect();
        assert!(!ids.contains(&inside_id));
        assert!(ids.contains(&outside_id));
    }

    #[test]
    fn full_strength_demotion_expires_on_the_next_age() {
        let mut array = MemoryNeuronArray::new(8);
        let (idx, id) = make(&mut array, 1, 1, 1, &life(20, 1.0, 1000));
        array.promote_to_longterm_by_id(id).unwrap();
        retouch_activation(&mut array, idx, 1);
        array.last_recall_burst[idx] = 8;
        let mut forget = apply(1.0, 10);
        array.age_memory_neurons_with_forget(10, &HashSet::new(), &mut forget, &HashSet::new());
        assert!(!array.is_longterm_memory[idx]);
        assert_eq!(array.lifespan_current[idx], 1);
        let died = array.age_memory_neurons(11);
        assert_eq!(died, vec![idx]);
        assert!(!array.is_active_memory_neuron(id));
    }

    #[test]
    fn small_loss_then_reactivation_still_crosses_the_long_term_threshold() {
        let mut array = MemoryNeuronArray::new(8);
        let cfg = life(20, 20.0, 30);
        let (idx, id) = make(&mut array, 1, 1, 1, &cfg);
        let mut forget = apply(0.01, 4);
        array.age_memory_neurons_with_forget(3, &HashSet::new(), &mut forget, &HashSet::new());
        assert_eq!(array.lifespan_current[idx], 19);
        assert!(array.reactivate_memory_neuron(idx, 4));
        let converted = array.check_longterm_conversion(30);
        assert_eq!(converted, vec![idx]);
        assert!(array.is_longterm_memory[idx]);
        assert!(array.is_active_memory_neuron(id));
    }

    #[test]
    fn a_zero_signal_does_not_move_replayed_short_term_order_keys() {
        let mut array = MemoryNeuronArray::new(8);
        let cfg = life(10, 1.0, 1000);
        let (played, _) = make(&mut array, 1, 1, 1, &cfg);
        let (twin, _) = make(&mut array, 2, 1, 1, &cfg);
        array.last_recall_burst[played] = 2;
        let mut forget = apply(0.0, 8);
        array.age_memory_neurons_with_forget(5, &HashSet::new(), &mut forget, &HashSet::new());
        assert_eq!(array.lifespan_current[played], 9);
        assert_eq!(array.lifespan_current[twin], 9);
        assert_eq!(array.order_key[played], array.order_key[twin]);
        assert_eq!(forget.get(&1).unwrap().demoted, 0);
    }

    #[test]
    fn an_expired_member_deletes_its_long_term_episode() {
        let mut array = MemoryNeuronArray::new(16);
        let cfg = life(4, 1.0, 1000);
        let members: Vec<u32> = (0..2)
            .map(|h| make(&mut array, 10 + h, 1, 1, &cfg).1)
            .collect();
        let created = array.create_episode_neuron(&members, 1, 2, &cfg, &HashSet::new());
        let EpisodeCreate::Created(episode_idx) = created else {
            panic!("{created:?}");
        };
        let episode = array.get_neuron_id(episode_idx).unwrap();
        // An episode becomes long-term only once every member is. Demote one member back to a
        // one-burst short-term life, then let that member expire.
        for id in &members {
            array.promote_to_longterm_by_id(*id).unwrap();
        }
        array.promote_to_longterm_by_id(episode).unwrap();
        let member_idx = array.find_neuron_index_by_global_id(members[0]).unwrap();
        retouch_activation(&mut array, member_idx, 1);
        array.last_recall_burst[member_idx] = 8;
        let mut forget = apply(1.0, 10);
        array.age_memory_neurons_with_forget(10, &HashSet::new(), &mut forget, &HashSet::new());
        assert!(!array.is_longterm_memory[member_idx]);
        assert_eq!(array.lifespan_current[member_idx], 1);
        array.age_memory_neurons(11);
        assert!(!array.is_active_memory_neuron(members[0]));
        assert!(!array.is_active_memory_neuron(episode));
        let removed = array.drain_removed_neurons();
        assert!(removed.iter().any(|r| {
            r.neuron_id == episode && r.reason == MemoryNeuronRemovalReason::MemberRemoved
        }));
    }
}
