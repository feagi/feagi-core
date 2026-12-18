// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*
 * Copyright 2025 Neuraville Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 */

//! Plasticity Service - orchestrates STDP and memory formation
//!
//! RTOS-friendly design:
//! - No sleeps/timeouts; uses condition variables
//! - Read-only access to firing history
//! - Mutations are enqueued as commands

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use crate::capture_recording::{CaptureAreaInfo, CaptureRecording};
use crate::classifier_reward::{
    scanning_instance_affect, AnswerObservation, ChannelAffect, RecordedDecision,
};
use crate::episodic_scan::{
    class_channel_index, collect_active_scan_windows, mask_channels_in_window, should_skip_scan,
    spatial_signature_hash, ScanKernel,
};
use crate::log_rate_limiter::{BurstLogRateLimiter, TimeLogRateLimiter};
use crate::memory_neuron_array::{
    ChangeEntry, EpisodeCreate, ForgetAreaApply, LifespanBoost, MemoryChangeRecord,
    MemoryNeuronArray, MemoryNeuronDetail, MemoryNeuronLifecycleConfig, MemoryNeuronRemovalReason,
    RemovedMemoryNeuron, SuccessorStrength,
};
use crate::memory_stats_cache::{self, MemoryPoolCounters, MemoryPoolSnapshot, MemoryStatsCache};
use crate::mp_change_encoder::{ChangeStep, MemoryMpMode, MpChangeEncoding};
use crate::pattern_detector::{BatchPatternDetector, PatternConfig};
use crate::stdp::STDPConfig;
use ahash::AHashSet;
use feagi_structures::neuron_voxels::class_potential::{
    decode_class_potential, encode_class_potential,
};
use serde::{Deserialize, Serialize};

/// Default burst gap between repeated MP-unavailable warnings.
pub const DEFAULT_MP_UNAVAILABLE_WARN_PERIOD_BURSTS: u64 = 100;

/// Longest interval at which one memory area logs a creation-failure WARN.
pub const CREATION_FAILURE_WARN_PERIOD: std::time::Duration = std::time::Duration::from_secs(10);

type MpWindowFrame = (u64, ahash::AHashMap<u32, f32>);
type PerAreaMpWindow = (u32, Vec<MpWindowFrame>);

// State manager access for fatigue reporting
// TODO: Add feagi_state_manager dependency when wiring up state manager access
// #[cfg(feature = "std")]
// use feagi_state_manager::MemoryMappedState;

/// Plasticity configuration
#[derive(Debug, Clone)]
pub struct PlasticityConfig {
    /// Queue capacity for commands
    pub queue_capacity: usize,

    /// Maximum operations per burst
    pub max_ops_per_burst: usize,

    /// Memory neuron array capacity
    pub memory_array_capacity: usize,

    /// STDP configuration
    pub stdp: Option<STDPConfig>,

    /// Pattern detection configuration
    pub pattern_config: PatternConfig,

    /// Memory neuron lifecycle configuration
    pub memory_lifecycle_config: MemoryNeuronLifecycleConfig,

    /// Minimum burst gap between repeated "MP window unavailable" warnings
    /// for the same upstream area. `0` logs every burst.
    pub mp_unavailable_warn_period_bursts: u64,
}

impl Default for PlasticityConfig {
    fn default() -> Self {
        Self {
            queue_capacity: 1000,
            max_ops_per_burst: 100,
            memory_array_capacity: 50000,
            stdp: Some(STDPConfig::default()),
            pattern_config: PatternConfig::default(),
            memory_lifecycle_config: MemoryNeuronLifecycleConfig::default(),
            mp_unavailable_warn_period_bursts: DEFAULT_MP_UNAVAILABLE_WARN_PERIOD_BURSTS,
        }
    }
}

/// Plasticity command types
#[derive(Debug, Clone)]
pub enum PlasticityCommand {
    /// Update synaptic weights with deltas
    UpdateWeightsDelta {
        synapse_indices: Vec<usize>,
        deltas: Vec<f32>,
    },

    /// Notification that a memory neuron was created/reactivated in MemoryNeuronArray
    /// Memory neurons are stored separately from regular neurons (not in NPU neuron array)
    /// This command is for logging/stats only
    RegisterMemoryNeuron {
        neuron_id: u32,
        area_idx: u32,
        threshold: f32,
        membrane_potential: f32,
    },

    /// Notification that a memory neuron has converted to long-term memory (LTM).
    /// Used to create a persistent associative twin in the standard neuron array.
    MemoryNeuronConvertedToLtm {
        neuron_id: u32,
        area_idx: u32,
        pattern_hash: u64,
    },

    /// Inject memory neuron to Fire Candidate List for immediate firing
    /// Memory neurons bypass threshold checks and fire when their pattern is detected
    InjectMemoryNeuronToFCL {
        neuron_id: u32,
        area_idx: u32,
        membrane_potential: f32,
        pattern_hash: u64,
        is_reactivation: bool,
        replay_frames: Vec<ReplayFrame>,
    },

    /// Update state counters
    UpdateStateCounters {
        memory_neurons_created: usize,
        current_memory_neuron_count: usize,
        area_idx: u32,
        neuron_id: u32,
    },

    /// Reset (delete) all memory neurons and their synapses in a cortical area
    ResetMemoryNeuronsInArea { cortical_idx: u32 },

    /// A single memory neuron left the array (short-term expiry or eviction).
    ///
    /// The service has already removed its NPU synapses, dynamic mapping, replay frames and
    /// activation records. Consumers drop anything they keep for the id, such as the
    /// storage-side twin created when the neuron converted to long-term memory.
    MemoryNeuronRemoved {
        neuron_id: u32,
        area_idx: u32,
        reason: MemoryNeuronRemovalReason,
    },
}

fn command_targets_area(command: &PlasticityCommand, area_idx: u32) -> bool {
    match command {
        PlasticityCommand::RegisterMemoryNeuron {
            area_idx: command_area,
            ..
        }
        | PlasticityCommand::MemoryNeuronConvertedToLtm {
            area_idx: command_area,
            ..
        }
        | PlasticityCommand::InjectMemoryNeuronToFCL {
            area_idx: command_area,
            ..
        }
        | PlasticityCommand::UpdateStateCounters {
            area_idx: command_area,
            ..
        } => *command_area == area_idx,
        PlasticityCommand::ResetMemoryNeuronsInArea { cortical_idx } => *cortical_idx == area_idx,
        PlasticityCommand::MemoryNeuronRemoved {
            area_idx: command_area,
            ..
        } => *command_area == area_idx,
        PlasticityCommand::UpdateWeightsDelta { .. } => false,
    }
}

/// Memory neuron id a queued command would register or re-inject, if it names one.
fn command_neuron_id(command: &PlasticityCommand) -> Option<u32> {
    match command {
        PlasticityCommand::RegisterMemoryNeuron { neuron_id, .. }
        | PlasticityCommand::MemoryNeuronConvertedToLtm { neuron_id, .. }
        | PlasticityCommand::InjectMemoryNeuronToFCL { neuron_id, .. }
        | PlasticityCommand::UpdateStateCounters { neuron_id, .. } => Some(*neuron_id),
        _ => None,
    }
}

/// True for queued commands that would re-register or re-inject this memory neuron id.
#[cfg(test)]
fn command_targets_neuron(command: &PlasticityCommand, id: u32) -> bool {
    command_neuron_id(command) == Some(id)
}

/// Replay frame describing a single temporal slice for an upstream area.
#[derive(Debug, Clone)]
pub struct ReplayFrame {
    pub offset: u32,
    pub upstream_area_idx: u32,
    pub coords: Vec<(u32, u32, u32)>,
    /// Per-coordinate membrane potential at encoding time.
    /// Present only when the memory area uses `MemoryMpMode::MpLearning`.
    /// Length matches `coords` when present.
    pub membrane_potentials: Option<Vec<f32>>,
}

/// One field mapped into a kernel memory area with `episodic_scan`.
#[derive(Debug, Clone)]
pub struct MemoryScanSource {
    pub field_area_idx: u32,
    pub twin_area_idx: u32,
    pub field_width: u32,
    pub field_height: u32,
    pub field_depth: u32,
}

/// Single-layer mask sampled in XY during scanner training.
///
/// Each labeled pixel fires once with potential `(class_id + 1) / class_channel_count`.
#[derive(Debug, Clone)]
pub struct ScannerMaskSource {
    pub mask_area_idx: u32,
    pub mask_width: u32,
    pub mask_height: u32,
}

/// Where the correct-answer area is read for one scanning instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerFeedbackLayout {
    /// Every firing voxel is a class channel. Used when feedback matches the class area.
    ClassVolume,
    /// The class is the potential at the window origin. Used when feedback matches the detection twin.
    OutputColumn,
    /// One class for the whole image. Every window of this burst shares these channels.
    ImageClass,
}

/// Reward-training settings for one classifier associative mapping.
///
/// Steps come from that mapping's shared plasticity constant, LTP multiplier,
/// LTD multiplier, and plasticity eta. Each scanning instance applies them
/// only to its own decision.
#[derive(Debug, Clone)]
pub struct ClassifierRewardConfig {
    pub pain_area_idx: u32,
    pub pleasure_area_idx: u32,
    pub feedback_area_idx: Option<u32>,
    pub feedback_layout: AnswerFeedbackLayout,
    pub feedback_width: u32,
    pub feedback_height: u32,
    /// Bursts between the decision and the answer that grades it. Zero grades the current burst.
    pub answer_latency_bursts: u32,
    /// When set, weight changes run only on bursts this area fires.
    pub learn_area_idx: Option<u32>,
    /// OPU that receives one surplus PSP per class channel.
    pub confidence_area_idx: Option<u32>,
    pub confidence_width: u32,
    pub confidence_height: u32,
    pub confidence_depth: u32,
    /// Class-memory firing threshold. Surplus confidence is weight minus this value.
    pub firing_threshold: f32,
    pub pleasure_step: f32,
    pub pain_step: f32,
    pub max_weight: f32,
}

/// Scan assembly attached to a kernel memory area.
///
/// Absent unless a kernel area, class area, associative Mem1→Mem2 mapping,
/// and at least one `episodic_scan` source are all present. Scanner mode
/// replaces the kernel and class areas with `kernel` size and `scanner_mask`.
/// Detection twins are single-layer: each detected pixel fires once with
/// potential `(class_id + 1) / class_channel_count`.
#[derive(Debug, Clone)]
pub struct MemoryScanConfig {
    pub kernel: ScanKernel,
    pub min_window_activity: u32,
    pub scan_skip_density: f32,
    pub class_channel_count: u32,
    pub class_area_width: u32,
    pub class_area_height: u32,
    pub class_memory_area_idx: u32,
    pub sources: Vec<MemoryScanSource>,
    /// Present only in scanner training mode.
    pub scanner_mask: Option<ScannerMaskSource>,
    /// Present only while classifier reward training is on.
    pub reward: Option<ClassifierRewardConfig>,
}

/// Memory area configuration
#[derive(Debug, Clone)]
pub struct MemoryAreaConfig {
    pub temporal_depth: u32,
    pub upstream_areas: Vec<u32>,
    pub mp_mode: MemoryMpMode,
    pub scan: Option<MemoryScanConfig>,
}

/// Result of removing memory neurons that no longer fit a changed pattern shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryShapePurge {
    /// Memory neurons removed (short-term and long-term).
    pub removed: usize,
    /// Of those, how many were long-term.
    pub removed_long_term: usize,
    /// Removed count per mismatch reason key.
    pub reasons: std::collections::BTreeMap<String, usize>,
}

/// Runtime counts for a memory cortical area (plasticity layer).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryCorticalAreaRuntimeInfo {
    pub short_term_neuron_count: usize,
    pub long_term_neuron_count: usize,
    pub upstream_pattern_cache_size: usize,
    /// Mode the plasticity layer actually runs (after depth < 2 auto-disable);
    /// `None` when the area is not registered.
    pub effective_mp_mode: Option<String>,
    /// Neurons evicted from this area to make room for new ones.
    #[serde(default)]
    pub evicted_total: usize,
    /// New-pattern creations in this area that failed.
    #[serde(default)]
    pub creation_failed_total: usize,
    /// New-pattern creations skipped by a `memory.formation` modulator (not failures).
    #[serde(default)]
    pub formation_suppressed_total: usize,
    /// Times an existing neuron in this area was matched again (reactivated).
    #[serde(default)]
    pub reactivated_total: usize,
    /// Occupancy of the pool shared by all memory areas.
    #[serde(default)]
    pub memory_pool: MemoryPoolSnapshot,
    /// Active episode neurons (`memory.capture`) in this area, short-term and long-term.
    #[serde(default)]
    pub episode_neuron_count: usize,
    /// The area is inside a recording session (its `memory.capture` driver is on).
    #[serde(default)]
    pub recording: bool,
    /// Replays of this area blocked so far because a chain replay was running.
    #[serde(default)]
    pub replay_blocked_by_lockout: u64,
    /// Replays of this area blocked so far because the area was recording. A tonic driver keeps
    /// this rising: the twin stays silent while the area records.
    #[serde(default)]
    pub replay_blocked_by_recording: u64,
}

impl MemoryCorticalAreaRuntimeInfo {
    /// Total active memory neurons in the plasticity layer (ST + LT).
    pub fn active_memory_neuron_count(&self) -> usize {
        self.short_term_neuron_count + self.long_term_neuron_count
    }
}

/// Plasticity service statistics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlasticityStats {
    pub memory_patterns_detected: usize,
    pub memory_neurons_created: usize,
    pub memory_neurons_reactivated: usize,
    pub memory_neurons_aged: usize,
    pub memory_neurons_converted_ltm: usize,
    /// Subset of `memory_neurons_converted_ltm` promoted by reward consolidation.
    pub memory_neurons_reward_consolidated: usize,
    /// Long-term neurons demoted to short-term by `memory.forget` this process.
    #[serde(default)]
    pub memory_neurons_demoted: usize,
    pub plasticity_commands_enqueued: usize,
    pub plasticity_commands_dropped: usize,
}

/// Plasticity service - independent thread that computes plasticity every burst
#[derive(Clone)]
pub struct PlasticityService {
    config: PlasticityConfig,

    // NPU reference (for querying CPU-resident FireLedger)
    npu: Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,

    // Pattern detection
    pattern_detector: BatchPatternDetector,

    // Memory neuron array
    memory_neuron_array: Arc<Mutex<MemoryNeuronArray>>,

    // Memory area tracking
    memory_areas: Arc<Mutex<HashMap<u32, MemoryAreaConfig>>>,
    memory_lifecycle_configs: Arc<Mutex<HashMap<u32, MemoryNeuronLifecycleConfig>>>,
    memory_area_names: Arc<Mutex<HashMap<u32, String>>>, // area_idx -> area_name

    // Thread synchronization
    cv: Arc<(Mutex<(bool, u64)>, Condvar)>, // (running, latest_timestep)

    // Command queue
    command_queue: Arc<Mutex<Vec<PlasticityCommand>>>,

    // Statistics
    stats: Arc<Mutex<PlasticityStats>>,

    // Memory area stats cache (for health check)
    memory_stats_cache: MemoryStatsCache,

    /// Rate-limits repeating MP-unavailable warnings (keyed by upstream area idx).
    mp_window_warn_limiter: Arc<Mutex<BurstLogRateLimiter>>,

    /// Rate-limits creation-failure warnings: one line per area per
    /// [`CREATION_FAILURE_WARN_PERIOD`].
    creation_failure_warn_limiter: Arc<Mutex<TimeLogRateLimiter>>,

    /// Pool occupancy published after every burst for lock-free readers (health check).
    pool_counters: Arc<MemoryPoolCounters>,

    /// `memory.capture` recording: states, episode links and boosts (see `capture_recording`).
    capture: Arc<Mutex<CaptureRecording>>,
}

/// Single entry point for "this memory area is a full snapshot right now". The NPU decides:
/// an active `memory.freeze` modulator or the brain's learning-frozen area switch.
/// Recency window for one committed `memory.forget`.
///
/// An omitted window is the area `initial_lifespan` (already in bursts). `sim_timestep` is not
/// read. Firing instances combine by the max window.
pub fn forget_recency_window(
    commit: &feagi_npu_burst_engine::modulator_engine::MemoryForgetCommit,
    initial_lifespan: u32,
) -> u32 {
    match (commit.explicit_window, commit.uses_initial_lifespan) {
        (Some(window), true) => window.max(initial_lifespan),
        (Some(window), false) => window,
        (None, _) => initial_lifespan,
    }
}

pub fn is_memory_area_learning_frozen(
    npu: &feagi_npu_burst_engine::DynamicNPU,
    cortical_idx: u32,
) -> bool {
    npu.memory_area_learning_frozen(cortical_idx)
}

impl PlasticityService {
    /// Create a new plasticity service with stats cache and NPU reference
    pub fn new(
        config: PlasticityConfig,
        memory_stats_cache: MemoryStatsCache,
        npu: Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
    ) -> Self {
        let pattern_detector = BatchPatternDetector::new(config.pattern_config.clone());
        let memory_array_capacity = config.memory_array_capacity;

        let memory_neuron_array =
            Arc::new(Mutex::new(MemoryNeuronArray::new(memory_array_capacity)));

        {
            let mem_assoc = Arc::clone(&memory_neuron_array);
            let mem_ltm = Arc::clone(&memory_neuron_array);
            let guard = npu.lock().unwrap();
            guard.set_memory_neuron_assoc_predicate(Some(Arc::new(move |id: u32| {
                mem_assoc
                    .lock()
                    .unwrap()
                    .get_memory_neuron_detail(id)
                    .map(|d| d.is_active)
                    .unwrap_or(false)
            })));
            guard.set_memory_neuron_longterm_predicate(Some(Arc::new(move |id: u32| {
                mem_ltm
                    .lock()
                    .unwrap()
                    .get_memory_neuron_detail(id)
                    .map(|d| d.is_longterm_memory)
                    .unwrap_or(false)
            })));
        }

        let mp_warn_period = config.mp_unavailable_warn_period_bursts;
        Self {
            config,
            npu,
            pattern_detector,
            memory_neuron_array,
            memory_areas: Arc::new(Mutex::new(HashMap::new())),
            memory_lifecycle_configs: Arc::new(Mutex::new(HashMap::new())),
            memory_area_names: Arc::new(Mutex::new(HashMap::new())),
            cv: Arc::new((Mutex::new((false, 0)), Condvar::new())),
            command_queue: Arc::new(Mutex::new(Vec::new())),
            stats: Arc::new(Mutex::new(PlasticityStats::default())),
            memory_stats_cache,
            mp_window_warn_limiter: Arc::new(Mutex::new(BurstLogRateLimiter::new(mp_warn_period))),
            creation_failure_warn_limiter: Arc::new(Mutex::new(TimeLogRateLimiter::new(
                CREATION_FAILURE_WARN_PERIOD,
            ))),
            pool_counters: Arc::new(MemoryPoolCounters::default()),
            capture: Arc::new(Mutex::new(CaptureRecording::default())),
        }
    }

    /// Occupancy of the shared memory-neuron pool as of the last burst. Lock-free.
    pub fn memory_pool_snapshot(&self) -> MemoryPoolSnapshot {
        self.pool_counters.snapshot()
    }

    fn publish_pool_counters(array: &MemoryNeuronArray, counters: &MemoryPoolCounters) {
        counters.publish(MemoryPoolSnapshot {
            pool_capacity: array.pool_capacity(),
            pool_in_use: array.pool_in_use(),
            pool_ltm: array.pool_ltm(),
        });
    }

    /// Get the memory stats cache (for wiring to health check)
    pub fn get_memory_stats_cache(&self) -> MemoryStatsCache {
        self.memory_stats_cache.clone()
    }

    /// Notify service of new burst
    pub fn notify_burst(&self, timestep: u64) {
        // trace!("[PLASTICITY-SVC] 🔔 Burst {} notification received, waking compute thread", timestep);
        let (lock, cvar) = &*self.cv;
        let mut data = lock.lock().unwrap();
        data.0 = true; // ✅ Set flag to true so thread wakes up!
        data.1 = timestep;
        cvar.notify_all();
    }

    /// Start the plasticity service thread
    pub fn start(&self) -> thread::JoinHandle<()> {
        let cv = Arc::clone(&self.cv);
        let command_queue = Arc::clone(&self.command_queue);
        let memory_neuron_array = Arc::clone(&self.memory_neuron_array);
        let memory_areas = Arc::clone(&self.memory_areas);
        let memory_lifecycle_configs = Arc::clone(&self.memory_lifecycle_configs);
        let memory_area_names = Arc::clone(&self.memory_area_names);
        let pattern_detector = self.pattern_detector.clone();
        let stats = Arc::clone(&self.stats);
        let config = self.config.clone();
        let memory_stats_cache = self.memory_stats_cache.clone();
        let npu = Arc::clone(&self.npu); // Clone NPU reference for thread
        let mp_window_warn_limiter = Arc::clone(&self.mp_window_warn_limiter);
        let creation_failure_warn_limiter = Arc::clone(&self.creation_failure_warn_limiter);
        let pool_counters = Arc::clone(&self.pool_counters);
        let capture = Arc::clone(&self.capture);

        tracing::info!(target: "plasticity", "🧠 Starting PlasticityService background thread...");

        thread::spawn(move || {
            tracing::info!(target: "plasticity", "✓ PlasticityService thread started - waiting for burst notifications");

            let (lock, cvar) = &*cv;

            loop {
                let timestep = {
                    let mut data = lock.lock().unwrap();
                    while !data.0 {
                        data = cvar.wait(data).unwrap();
                    }
                    data.0 = false; // ✅ Reset flag so we wait again after processing
                    data.1
                };

                // trace!("[PLASTICITY-THREAD] 💤➡️🏃 Woke up for burst {}, starting compute_plasticity", timestep);

                // Compute plasticity
                Self::compute_plasticity(
                    timestep,
                    &npu,
                    &memory_neuron_array,
                    &memory_areas,
                    &memory_lifecycle_configs,
                    &memory_area_names,
                    &pattern_detector,
                    &command_queue,
                    &stats,
                    &config,
                    &memory_stats_cache,
                    &mp_window_warn_limiter,
                    &creation_failure_warn_limiter,
                    &pool_counters,
                    &capture,
                );
            }
        })
    }

    /// Stop the plasticity service
    pub fn stop(&self) {
        let (lock, cvar) = &*self.cv;
        let mut data = lock.lock().unwrap();
        data.0 = false;
        cvar.notify_all();
    }

    /// Compute plasticity for current burst
    #[allow(clippy::too_many_arguments)]
    fn compute_plasticity(
        current_timestep: u64,
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        memory_neuron_array: &Arc<Mutex<MemoryNeuronArray>>,
        memory_areas: &Arc<Mutex<HashMap<u32, MemoryAreaConfig>>>,
        memory_lifecycle_configs: &Arc<Mutex<HashMap<u32, MemoryNeuronLifecycleConfig>>>,
        memory_area_names: &Arc<Mutex<HashMap<u32, String>>>,
        pattern_detector: &BatchPatternDetector,
        command_queue: &Arc<Mutex<Vec<PlasticityCommand>>>,
        stats: &Arc<Mutex<PlasticityStats>>,
        config: &PlasticityConfig,
        memory_stats_cache: &MemoryStatsCache,
        mp_window_warn_limiter: &Arc<Mutex<BurstLogRateLimiter>>,
        creation_failure_warn_limiter: &Arc<Mutex<TimeLogRateLimiter>>,
        pool_counters: &Arc<MemoryPoolCounters>,
        capture: &Arc<Mutex<CaptureRecording>>,
    ) {
        let memory_areas_snapshot = memory_areas.lock().unwrap().clone();

        // Log plasticity status every 100 bursts
        if current_timestep % 100 == 0 {
            if memory_areas_snapshot.is_empty() {
                // This is normal if plasticity isn't being used - log at debug level instead of warn
                tracing::debug!(target: "plasticity",
                    "[PLASTICITY] Burst {} - No memory areas registered (plasticity not in use)",
                    current_timestep
                );
            } else {
                tracing::debug!(target: "plasticity",
                    "[PLASTICITY] ✓ Burst {} - Monitoring {} memory area(s)",
                    current_timestep,
                    memory_areas_snapshot.len()
                );
            }
        }

        if memory_areas_snapshot.is_empty() {
            // Early return - plasticity service is running but no memory areas registered
            // This means plasticity will NEVER acquire NPU lock, so it's not the cause of lock contention
            return;
        }

        // One NPU lock per burst: which memory areas a `memory.formation` modulator blocks.
        // Areas a `memory.freeze` modulator holds as a full snapshot join the same set for
        // creation (counted as suppressed) and are also skipped by ageing, lifespan growth,
        // long-term conversion and reward consolidation below.
        let (formation_suppressed, frozen_areas): (
            std::collections::HashSet<u32>,
            std::collections::HashSet<u32>,
        ) = {
            let npu_lock = npu.lock().unwrap();
            // `memory.capture`: the NPU's recording boundary events, loops and magnitudes. It
            // returns at once when no area records, subscribes or has a loop.
            let work = npu_lock.take_capture_work();
            {
                let mut recording = capture.lock().unwrap();
                recording.begin_pass(
                    current_timestep,
                    work.events,
                    work.loops.keys().copied(),
                    work.magnitudes.iter().map(|(k, v)| (*k, *v)).collect(),
                );
                // Links changed outside this service (a load, a mapping edit, a new loop): the
                // live links are the truth, and the ranking is rebuilt from them.
                for area_idx in work.stale_areas {
                    recording.replace_edges(area_idx, npu_lock.sequential_edges(area_idx));
                }
            }
            let frozen: std::collections::HashSet<u32> = memory_areas_snapshot
                .keys()
                .copied()
                .filter(|idx| is_memory_area_learning_frozen(&npu_lock, *idx))
                .collect();
            let suppressed = memory_areas_snapshot
                .keys()
                .copied()
                .filter(|idx| frozen.contains(idx) || npu_lock.memory_formation_suppressed(*idx))
                .collect();
            (suppressed, frozen)
        };

        // Reward consolidation: ids marked by reward-gated associative LTP. Drained here, before
        // the array lock, to keep the NPU-then-array lock order the NPU predicates use.
        let reward_consolidated_ids = npu
            .lock()
            .unwrap()
            .drain_reward_consolidated_memory_neurons();

        let mut commands = Vec::new();
        let mut array = memory_neuron_array.lock().unwrap();
        let mut encoded_this_burst: Vec<(u32, usize, Vec<ReplayFrame>)> = Vec::new();

        // Step 1: Check for long-term memory conversion BEFORE aging.
        //
        // Rationale:
        // If a neuron’s lifespan is already at/above the long-term threshold (e.g., init=100, threshold=100),
        // we must convert it before decrementing lifespan; otherwise it becomes 99 and never qualifies.
        let mut converted_neurons = {
            let lifecycle_configs = memory_lifecycle_configs.lock().unwrap();
            array.check_longterm_conversion_by_area_except(
                &lifecycle_configs,
                config.memory_lifecycle_config.longterm_threshold,
                &frozen_areas,
            )
        };
        // Reward consolidation: a positive reward that committed LTP on an associative synapse
        // promotes both memory-neuron endpoints now (same conversion path as above), so the
        // learned association is not lost when a short-term neuron's lifespan runs out.
        // Placeholder ids, expired neurons and neurons already long-term are skipped.
        let reward_consolidated =
            Self::promote_reward_consolidated(&mut array, &reward_consolidated_ids, &frozen_areas);
        let reward_consolidated_count = reward_consolidated.len();
        converted_neurons.extend(reward_consolidated);
        let protected_promoted: HashSet<u32> = converted_neurons
            .iter()
            .filter_map(|&idx| array.get_neuron_id(idx))
            .collect();
        if !converted_neurons.is_empty() {
            let mut s = stats.lock().unwrap();
            s.memory_neurons_converted_ltm += converted_neurons.len();
            s.memory_neurons_reward_consolidated += reward_consolidated_count;
            drop(s);

            for neuron_idx in converted_neurons {
                let neuron_id = array.get_neuron_id(neuron_idx);
                let area_idx = array.get_cortical_area_id(neuron_idx);
                if let Some(area_idx) = area_idx {
                    // A state turned long-term: its predecessors may now rank it higher.
                    capture.lock().unwrap().mark_dirty(area_idx);
                }
                let pattern_hash = array.get_pattern_hash(neuron_idx);
                if let (Some(neuron_id), Some(area_idx), Some(pattern_hash)) =
                    (neuron_id, area_idx, pattern_hash)
                {
                    commands.push(PlasticityCommand::MemoryNeuronConvertedToLtm {
                        neuron_id,
                        area_idx,
                        pattern_hash,
                    });
                } else {
                    tracing::warn!(
                        target: "plasticity",
                        "[PLASTICITY] LTM conversion missing metadata for idx={}",
                        neuron_idx
                    );
                }
            }
        }

        // Step 2: Detect patterns for all memory areas
        // Query CPU-resident FireLedger for upstream area firing history
        for (memory_area_idx, area_config) in memory_areas_snapshot.iter() {
            tracing::trace!(
                target: "plasticity",
                "Burst {} - Processing memory area {} with {} upstream areas: {:?}",
                current_timestep,
                memory_area_idx,
                area_config.upstream_areas.len(),
                area_config.upstream_areas
            );

            // Query FireLedger for upstream firing history (CPU-resident, dense burst-aligned windows)
            let plasticity_lock_start = std::time::Instant::now();
            tracing::debug!(
                "[NPU-LOCK] PLASTICITY: Acquiring NPU lock for FireLedger query (burst {}, area {})",
                current_timestep,
                memory_area_idx
            );
            let (timestep_bitmaps, windows, mp_windows) = {
                let temporal_depth = area_config.temporal_depth as usize;

                // Brief lock to query FireLedger - data is already CPU-resident from burst processing
                let npu_lock = npu.lock().unwrap();
                let plasticity_lock_wait = plasticity_lock_start.elapsed();
                tracing::debug!(
                    "[NPU-LOCK] PLASTICITY: Lock acquired (waited {:.2}ms, burst {}, area {})",
                    plasticity_lock_wait.as_secs_f64() * 1000.0,
                    current_timestep,
                    memory_area_idx
                );
                tracing::debug!(
                    "[NPU-LOCK] PLASTICITY: Slow lock acquisition: {:.2}ms (burst {})",
                    plasticity_lock_wait.as_secs_f64() * 1000.0,
                    current_timestep
                );

                let result = if temporal_depth == 0 || area_config.upstream_areas.is_empty() {
                    (Vec::new(), Vec::new(), None)
                } else {
                    // Deterministic: upstream areas are processed in sorted order so hashing is stable.
                    let mut upstream_sorted = area_config.upstream_areas.clone();
                    upstream_sorted.sort_unstable();

                    // Fetch a dense window for each upstream area (same [t-D+1..t] range).
                    let mut windows: Vec<(u32, Vec<(u64, roaring::RoaringBitmap)>)> = Vec::new();
                    let mut windows_ok = true;
                    for &upstream_area_idx in &upstream_sorted {
                        let window = match npu_lock.get_fire_ledger_dense_window_bitmaps(
                            upstream_area_idx,
                            current_timestep,
                            temporal_depth,
                        ) {
                            Ok(w) => w,
                            Err(e) => {
                                tracing::trace!(
                                    target: "plasticity",
                                    "Burst {} - Upstream area {} dense window unavailable (depth={}): {}",
                                    current_timestep,
                                    upstream_area_idx,
                                    temporal_depth,
                                    e
                                );
                                windows_ok = false;
                                break;
                            }
                        };
                        let frame_counts: Vec<u64> =
                            window.iter().map(|(_, bm)| bm.len()).collect();
                        let total_fired: u64 = frame_counts.iter().sum();
                        tracing::trace!(
                            target: "plasticity",
                            "Burst {} - Upstream area {} window covers {}..{} ({} frames) fired_counts={:?} total_fired={}",
                            current_timestep,
                            upstream_area_idx,
                            window.first().map(|(t, _)| *t).unwrap_or(0),
                            window.last().map(|(t, _)| *t).unwrap_or(0),
                            window.len(),
                            frame_counts,
                            total_fired
                        );
                        windows.push((upstream_area_idx, window));
                    }

                    if !windows_ok || windows.is_empty() {
                        (Vec::new(), Vec::new(), None)
                    } else {
                        // Validate alignment: all upstream windows must share the same timesteps.
                        let reference_timesteps: Vec<u64> =
                            windows[0].1.iter().map(|(t, _)| *t).collect();
                        let mut aligned = true;
                        for (area_idx, w) in &windows[1..] {
                            let ts: Vec<u64> = w.iter().map(|(t, _)| *t).collect();
                            if ts != reference_timesteps {
                                aligned = false;
                                tracing::warn!(target: "plasticity",
                                    "[PLASTICITY] Misaligned FireLedger windows for memory area {} at burst {}: upstream {} timesteps {:?} != {:?}",
                                    memory_area_idx, current_timestep, area_idx, ts, reference_timesteps
                                );
                                break;
                            }
                        }

                        if !aligned {
                            (Vec::new(), Vec::new(), None)
                        } else {
                            // The newest frame must be the neurons that actually fired on this
                            // burst. A ledger frame can still hold an older pattern after the
                            // upstream area has gone silent, which reactivates memory neurons
                            // that have no live source.
                            let newest_frame = reference_timesteps.len().saturating_sub(1);
                            let mut live_newest: HashMap<u32, Vec<u32>> = HashMap::new();
                            for &upstream_area_idx in &upstream_sorted {
                                if let Some(ids) = npu_lock.fired_neuron_ids_if_queue_timestep(
                                    upstream_area_idx,
                                    current_timestep,
                                ) {
                                    live_newest.insert(upstream_area_idx, ids);
                                }
                            }
                            // Flatten as: for each timestep (oldest->newest), for each upstream area (sorted),
                            // append that area's fired-neuron set at that timestep.
                            let mut out: Vec<HashSet<u32>> = Vec::with_capacity(
                                reference_timesteps.len() * upstream_sorted.len(),
                            );
                            for frame_i in 0..reference_timesteps.len() {
                                for (area_idx, w) in &windows {
                                    let (_t, bitmap) = &w[frame_i];
                                    let live_ids = if frame_i == newest_frame {
                                        live_newest.get(area_idx).map(Vec::as_slice)
                                    } else {
                                        None
                                    };
                                    let neuron_set =
                                        Self::pattern_bitmap_for_frame(bitmap.iter(), live_ids);
                                    out.push(neuron_set);
                                }
                            }

                            // Fetch MP windows for MP learning and change encoding
                            let mp_data = if area_config.mp_mode.requires_mp_archival() {
                                let mut mp_wins: Vec<PerAreaMpWindow> = Vec::new();
                                for &upstream_idx in &upstream_sorted {
                                    match npu_lock.get_fire_ledger_dense_window_mp(
                                        upstream_idx,
                                        current_timestep,
                                        temporal_depth,
                                    ) {
                                        Ok(mp_window) => mp_wins.push((upstream_idx, mp_window)),
                                        Err(e) => {
                                            let emit = mp_window_warn_limiter
                                                .lock()
                                                .unwrap()
                                                .should_emit(upstream_idx, current_timestep);
                                            if let Some(suppressed) = emit {
                                                if suppressed == 0 {
                                                    tracing::warn!(
                                                        target: "plasticity",
                                                        "[PLASTICITY] MP window unavailable for upstream {}: {}",
                                                        upstream_idx,
                                                        e
                                                    );
                                                } else {
                                                    tracing::warn!(
                                                        target: "plasticity",
                                                        "[PLASTICITY] MP window unavailable for upstream {}: {} (suppressed {} repeats)",
                                                        upstream_idx,
                                                        e,
                                                        suppressed
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                                if mp_wins.is_empty() {
                                    None
                                } else {
                                    Some(mp_wins)
                                }
                            } else {
                                None
                            };

                            (out, windows, mp_data)
                        }
                    }
                };

                // Log lock hold time before release
                let plasticity_lock_hold = plasticity_lock_start.elapsed();
                tracing::debug!(
                    "[NPU-LOCK] PLASTICITY: Lock held for {:.2}ms (burst {}) - releasing now",
                    plasticity_lock_hold.as_secs_f64() * 1000.0,
                    current_timestep
                );
                // Lock is released here when npu_lock goes out of scope
                drop(npu_lock);
                tracing::debug!(
                    "[NPU-LOCK] PLASTICITY: Lock RELEASED (burst {}, total hold: {:.2}ms)",
                    current_timestep,
                    plasticity_lock_hold.as_secs_f64() * 1000.0
                );
                result
            };

            if timestep_bitmaps.is_empty() {
                tracing::trace!(
                    target: "plasticity",
                    "Burst {} - Memory area {} has no firing history from upstream areas - skipping",
                    current_timestep,
                    memory_area_idx
                );
                // No firing history available for upstream areas - skip pattern detection
                continue;
            }

            tracing::trace!(
                target: "plasticity",
                "Burst {} - Memory area {} has {} timestep bitmaps for pattern detection",
                current_timestep,
                memory_area_idx,
                timestep_bitmaps.len()
            );

            let detector =
                pattern_detector.get_detector(*memory_area_idx, area_config.temporal_depth);

            let change_encoding = area_config.mp_mode.change_encoding();
            // Kept after detection: a new neuron records these steps by voxel position.
            let change_steps = change_encoding.and_then(|encoding| {
                Self::encode_change_steps(
                    &encoding,
                    area_config.upstream_areas.len(),
                    mp_windows.as_deref(),
                )
            });
            let detected = match change_encoding {
                Some(encoding) => change_steps.as_deref().and_then(|steps| {
                    detector.detect_change_pattern(
                        *memory_area_idx,
                        &area_config.upstream_areas,
                        &encoding,
                        steps,
                        Some(area_config.temporal_depth),
                    )
                }),
                None => detector.detect_pattern(
                    *memory_area_idx,
                    &area_config.upstream_areas,
                    current_timestep,
                    timestep_bitmaps,
                    Some(area_config.temporal_depth),
                ),
            };

            if let Some(pattern) = detected {
                // Change-encoded memories have no absolute MPs to reconstruct, so they never replay.
                let replay_frames = if change_encoding.is_some() {
                    Vec::new()
                } else {
                    Self::build_replay_frames(npu, &windows, mp_windows.as_deref())
                };
                tracing::debug!(
                    target: "plasticity",
                    "[PLASTICITY] Burst {} pattern detected area={} hash={} upstream={} replay_frames={}",
                    current_timestep,
                    memory_area_idx,
                    pattern.pattern_hash,
                    area_config.upstream_areas.len(),
                    replay_frames.len()
                );
                let mut s = stats.lock().unwrap();
                s.memory_patterns_detected += 1;
                drop(s);

                // Check if pattern already has a memory neuron
                if let Some(existing_neuron_idx) =
                    array.find_neuron_by_pattern(*memory_area_idx, &pattern.pattern_hash)
                {
                    // Reactivate existing neuron
                    // A frozen area keeps its snapshot: the neuron fires again but its
                    // activation count, last-activation burst and lifespan do not change.
                    let reactivated = if frozen_areas.contains(memory_area_idx) {
                        array.note_frozen_reactivation(existing_neuron_idx);
                        true
                    } else {
                        array.reactivate_memory_neuron(existing_neuron_idx, current_timestep)
                    };
                    if reactivated {
                        let mut s = stats.lock().unwrap();
                        s.memory_neurons_reactivated += 1;
                        drop(s);

                        let neuron_id = array.get_neuron_id(existing_neuron_idx).unwrap();

                        // EMA averaging of membrane potentials on reactivation
                        let final_replay_frames = if area_config.mp_mode == MemoryMpMode::MpLearning
                        {
                            Self::average_replay_frame_mps(npu, neuron_id, &replay_frames)
                        } else {
                            replay_frames.clone()
                        };

                        // Register and inject reactivated neuron
                        commands.push(PlasticityCommand::RegisterMemoryNeuron {
                            neuron_id,
                            area_idx: *memory_area_idx,
                            threshold: 1.5,
                            membrane_potential: 0.0,
                        });

                        if Self::empty_replay_is_fault(
                            final_replay_frames.is_empty(),
                            change_encoding.is_some(),
                            Self::memory_area_has_replay_twin(
                                npu,
                                *memory_area_idx,
                                &area_config.upstream_areas,
                            ),
                        ) {
                            tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] Burst {} reactivation area={} neuron_id={} has empty replay frames",
                                current_timestep,
                                memory_area_idx,
                                neuron_id
                            );
                        }
                        array.set_spatial_signature(
                            existing_neuron_idx,
                            Self::spatial_signature_from_replay(&final_replay_frames),
                        );
                        encoded_this_burst.push((
                            *memory_area_idx,
                            existing_neuron_idx,
                            final_replay_frames.clone(),
                        ));
                        commands.push(PlasticityCommand::InjectMemoryNeuronToFCL {
                            neuron_id,
                            area_idx: *memory_area_idx,
                            membrane_potential: 1.5,
                            pattern_hash: pattern.pattern_hash,
                            is_reactivation: true,
                            replay_frames: final_replay_frames,
                        });

                        let total_memory = array.pool_in_use();
                        commands.push(PlasticityCommand::UpdateStateCounters {
                            memory_neurons_created: 0,
                            current_memory_neuron_count: total_memory,
                            area_idx: *memory_area_idx,
                            neuron_id,
                        });
                    }
                } else if formation_suppressed.contains(memory_area_idx) {
                    // `memory.formation` at factor 0: detection ran, creation is skipped.
                    if let Some(area_name) = memory_area_names.lock().unwrap().get(memory_area_idx)
                    {
                        memory_stats_cache::on_formation_suppressed(memory_stats_cache, area_name);
                    }
                } else {
                    // Create new memory neuron
                    tracing::debug!(target: "plasticity",
                        "[PLASTICITY] 🧠 Creating NEW memory neuron for pattern {} in area {}",
                        pattern.pattern_hash, memory_area_idx
                    );

                    let lifecycle_config = memory_lifecycle_configs
                        .lock()
                        .unwrap()
                        .get(memory_area_idx)
                        .copied()
                        .unwrap_or_default();

                    if let Some(neuron_idx) = array.create_memory_neuron_except(
                        pattern.pattern_hash,
                        *memory_area_idx,
                        current_timestep,
                        &lifecycle_config,
                        &frozen_areas,
                    ) {
                        tracing::debug!(target: "plasticity",
                            "[PLASTICITY] ✓ Memory neuron created: idx={}, pattern={}",
                            neuron_idx, pattern.pattern_hash
                        );

                        let mut s = stats.lock().unwrap();
                        s.memory_neurons_created += 1;
                        drop(s);

                        // Update memory stats cache
                        if let Some(area_name) =
                            memory_area_names.lock().unwrap().get(memory_area_idx)
                        {
                            memory_stats_cache::on_neuron_created(memory_stats_cache, area_name);
                        }

                        let neuron_id = array.get_neuron_id(neuron_idx).unwrap();

                        // Register and inject new neuron
                        tracing::trace!(target: "plasticity",
                            "[PLASTICITY] 📤 Queueing commands: RegisterMemoryNeuron(id={}) + InjectMemoryNeuronToFCL(id={}, potential=1.5)",
                            neuron_id, neuron_id
                        );

                        commands.push(PlasticityCommand::RegisterMemoryNeuron {
                            neuron_id,
                            area_idx: *memory_area_idx,
                            threshold: 1.0,
                            membrane_potential: 0.0,
                        });

                        if Self::empty_replay_is_fault(
                            replay_frames.is_empty(),
                            change_encoding.is_some(),
                            Self::memory_area_has_replay_twin(
                                npu,
                                *memory_area_idx,
                                &area_config.upstream_areas,
                            ),
                        ) {
                            tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] Burst {} new memory neuron area={} neuron_id={} has empty replay frames",
                                current_timestep,
                                memory_area_idx,
                                neuron_id
                            );
                        }
                        array.set_spatial_signature(
                            neuron_idx,
                            Self::spatial_signature_from_replay(&replay_frames),
                        );
                        if let Some(steps) = change_steps.as_deref() {
                            let mut upstream_sorted = area_config.upstream_areas.clone();
                            upstream_sorted.sort_unstable();
                            if let Some(record) =
                                Self::change_record_from_steps(&upstream_sorted, steps)
                            {
                                array.set_change_record(neuron_idx, record);
                            }
                        }
                        encoded_this_burst.push((
                            *memory_area_idx,
                            neuron_idx,
                            replay_frames.clone(),
                        ));
                        commands.push(PlasticityCommand::InjectMemoryNeuronToFCL {
                            neuron_id,
                            area_idx: *memory_area_idx,
                            membrane_potential: 1.5,
                            pattern_hash: pattern.pattern_hash,
                            is_reactivation: false,
                            replay_frames,
                        });

                        commands.push(PlasticityCommand::UpdateStateCounters {
                            memory_neurons_created: 1,
                            current_memory_neuron_count: array.pool_in_use(),
                            area_idx: *memory_area_idx,
                            neuron_id,
                        });

                        // Update memory utilization in state manager after creation
                        Self::update_memory_utilization_in_state_manager(&array, config);
                    } else {
                        Self::note_creation_failure(
                            &array,
                            *memory_area_idx,
                            pattern.pattern_hash,
                            &lifecycle_config,
                            memory_area_names,
                            memory_stats_cache,
                            creation_failure_warn_limiter,
                        );
                    }
                }
            } else {
                tracing::trace!(
                    target: "plasticity",
                    "Burst {} - No pattern detected for memory area {}",
                    current_timestep,
                    memory_area_idx
                );
            }
        }

        // `memory.capture`: states this burst encoded in a recording area. Only encoding fires
        // are in `encoded_this_burst`; recall, replay and scanner fires never are. Links are
        // inserted after the array lock is released (NPU-then-array lock order).
        let mut episode_links: Vec<(u32, u32, u32, bool)> = Vec::new();
        if !encoded_this_burst.is_empty() {
            let mut recording = capture.lock().unwrap();
            for (area_idx, neuron_idx, _) in &encoded_this_burst {
                // An encoded state changes its activation count and recency, which its
                // predecessors rank by (recording or not).
                recording.mark_dirty(*area_idx);
                if !recording.is_recording(*area_idx) {
                    continue;
                }
                if frozen_areas.contains(area_idx) {
                    // `memory.freeze` outranks capture: nothing is recorded and the next
                    // state starts a fresh chain.
                    recording.break_chain(*area_idx);
                    continue;
                }
                let Some(neuron_id) = array.get_neuron_id(*neuron_idx) else {
                    continue;
                };
                let outcome = recording.note_state(*area_idx, neuron_id, current_timestep);
                if outcome.boost {
                    let threshold = memory_lifecycle_configs
                        .lock()
                        .unwrap()
                        .get(area_idx)
                        .map(|c| c.longterm_threshold)
                        .unwrap_or(config.memory_lifecycle_config.longterm_threshold);
                    let boost = array.boost_lifespan_by_id(
                        neuron_id,
                        recording.magnitude(*area_idx),
                        threshold,
                    );
                    if let LifespanBoost::BecameLongTerm(idx) = boost {
                        stats.lock().unwrap().memory_neurons_converted_ltm += 1;
                        if let (Some(area), Some(pattern_hash)) =
                            (array.get_cortical_area_id(idx), array.get_pattern_hash(idx))
                        {
                            commands.push(PlasticityCommand::MemoryNeuronConvertedToLtm {
                                neuron_id,
                                area_idx: area,
                                pattern_hash,
                            });
                        }
                    }
                }
                if let Some(source) = outcome.link_from {
                    episode_links.push((*area_idx, source, neuron_id, outcome.boundary));
                }
            }
        }

        Self::bind_classifier_class_channels(
            &mut array,
            &memory_areas_snapshot,
            &encoded_this_burst,
        );
        Self::run_scanner_training(
            npu,
            &mut array,
            &memory_areas_snapshot,
            memory_lifecycle_configs,
            memory_area_names,
            memory_stats_cache,
            current_timestep,
            &mut commands,
            stats,
            creation_failure_warn_limiter,
            &formation_suppressed,
            &frozen_areas,
        );
        Self::run_episodic_scan(npu, &mut array, &memory_areas_snapshot, current_timestep);

        // `memory.capture`: a recording piece ended, so its ordered states become one episode
        // neuron (created, or reactivated when the same list exists). It is a memory neuron of
        // the same area, never a state, and it fires as an ordinary episodic memory fire so an
        // `associative_memory` area can learn from it.
        let mut episode_upserts: Vec<(u32, Vec<u32>)> = Vec::new();
        {
            let closed = capture.lock().unwrap().take_closed();
            for piece in closed {
                let lifecycle_config = memory_lifecycle_configs
                    .lock()
                    .unwrap()
                    .get(&piece.area_idx)
                    .copied()
                    .unwrap_or_default();
                let outcome = array.create_episode_neuron(
                    &piece.members,
                    piece.area_idx,
                    current_timestep,
                    &lifecycle_config,
                    &frozen_areas,
                );
                let (episode_idx, created) = match outcome {
                    EpisodeCreate::Created(idx) => (idx, true),
                    EpisodeCreate::Reactivated(idx) => (idx, false),
                    other => {
                        capture
                            .lock()
                            .unwrap()
                            .note_episode(piece.area_idx, false, false);
                        match other {
                            EpisodeCreate::HashMismatch => tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] memory.capture area {}: an episode neuron with this hash has a different member list; no episode neuron made",
                                piece.area_idx
                            ),
                            EpisodeCreate::NoRoom => tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] memory.capture area {}: no room for an episode neuron without evicting its own members; skipped",
                                piece.area_idx
                            ),
                            _ => tracing::debug!(
                                target: "plasticity",
                                "[PLASTICITY] memory.capture area {}: a member state is gone; no episode neuron",
                                piece.area_idx
                            ),
                        }
                        continue;
                    }
                };
                let Some(episode_id) = array.get_neuron_id(episode_idx) else {
                    continue;
                };
                let pattern_hash = array.get_pattern_hash(episode_idx).unwrap_or(0);
                {
                    let mut recording = capture.lock().unwrap();
                    recording.note_episode(piece.area_idx, created, !created);
                    recording.track_episode(episode_id);
                    // Boosted once per session, like its states.
                    if recording.boost_once(piece.area_idx, episode_id) {
                        let threshold = lifecycle_config.longterm_threshold;
                        if let LifespanBoost::BecameLongTerm(idx) =
                            array.boost_lifespan_by_id(episode_id, piece.magnitude, threshold)
                        {
                            stats.lock().unwrap().memory_neurons_converted_ltm += 1;
                            commands.push(PlasticityCommand::MemoryNeuronConvertedToLtm {
                                neuron_id: episode_id,
                                area_idx: array.get_cortical_area_id(idx).unwrap_or(piece.area_idx),
                                pattern_hash,
                            });
                        }
                    }
                }
                episode_upserts.push((episode_id, piece.members.clone()));
                if created {
                    stats.lock().unwrap().memory_neurons_created += 1;
                    if let Some(area_name) = memory_area_names.lock().unwrap().get(&piece.area_idx)
                    {
                        memory_stats_cache::on_neuron_created(memory_stats_cache, area_name);
                    }
                    commands.push(PlasticityCommand::RegisterMemoryNeuron {
                        neuron_id: episode_id,
                        area_idx: piece.area_idx,
                        threshold: 1.0,
                        membrane_potential: 0.0,
                    });
                } else {
                    commands.push(PlasticityCommand::RegisterMemoryNeuron {
                        neuron_id: episode_id,
                        area_idx: piece.area_idx,
                        threshold: 1.5,
                        membrane_potential: 0.0,
                    });
                }
                // No replay frames: an episode neuron replays through its member list.
                commands.push(PlasticityCommand::InjectMemoryNeuronToFCL {
                    neuron_id: episode_id,
                    area_idx: piece.area_idx,
                    membrane_potential: 1.5,
                    pattern_hash,
                    is_reactivation: !created,
                    replay_frames: Vec::new(),
                });
                commands.push(PlasticityCommand::UpdateStateCounters {
                    memory_neurons_created: usize::from(created),
                    current_memory_neuron_count: array.pool_in_use(),
                    area_idx: piece.area_idx,
                    neuron_id: episode_id,
                });
            }
        }

        // Step 3: Age short-term neurons. Runs after every create and reactivate so a
        // neuron matched this burst is not aged out before it can be matched.
        // `memory.forget` is committed at burst end and read here. No subscription keeps the
        // original age path, so order keys stay as they are when forget is unused.
        let mut forget_by_area: HashMap<u32, ForgetAreaApply> = HashMap::new();
        {
            let npu_lock = npu.lock().unwrap();
            let lifecycle = memory_lifecycle_configs.lock().unwrap();
            for &area in memory_areas_snapshot.keys() {
                let Some(commit) = npu_lock.memory_forget_commit(area) else {
                    continue;
                };
                let initial = lifecycle
                    .get(&area)
                    .map(|cfg| cfg.initial_lifespan)
                    .unwrap_or(config.memory_lifecycle_config.initial_lifespan);
                forget_by_area.insert(
                    area,
                    ForgetAreaApply {
                        signal: commit.signal,
                        window: forget_recency_window(&commit, initial),
                        demoted: 0,
                    },
                );
            }
            let subscribed: Vec<u32> = forget_by_area.keys().copied().collect();
            for area in subscribed {
                if frozen_areas.contains(&area) {
                    continue;
                }
                match npu_lock.forget_recall_ids(area, current_timestep) {
                    Ok(ids) => {
                        for id in ids {
                            array.stamp_last_recall_burst(id, current_timestep);
                        }
                    }
                    Err(feagi_npu_burst_engine::ForgetRecallRead::AreaNotTracked {
                        cortical_idx,
                    }) => {
                        tracing::error!(
                            target: "plasticity",
                            "memory.forget area {cortical_idx} is not on the fire ledger; ensure_forget_recall_ledger should have tracked it before burst {current_timestep} was archived. Recall on this pass was not stamped"
                        );
                    }
                    Err(feagi_npu_burst_engine::ForgetRecallRead::Unavailable(message)) => {
                        tracing::error!(
                            target: "plasticity",
                            "memory.forget recall read for area {area} on burst {current_timestep} failed: {message}"
                        );
                    }
                }
            }
        }
        let any_positive = forget_by_area.values().any(|apply| apply.signal > 0.0);
        let died_neurons = if any_positive {
            let mut protected = protected_promoted;
            protected.extend(capture.lock().unwrap().open_piece_member_ids());
            array.protect_fresh_episodes(current_timestep, &mut protected);
            array.age_memory_neurons_with_forget(
                current_timestep,
                &frozen_areas,
                &mut forget_by_area,
                &protected,
            )
        } else {
            array.age_memory_neurons_except(current_timestep, &frozen_areas)
        };
        if any_positive {
            let mut recording = capture.lock().unwrap();
            for (area, apply) in &forget_by_area {
                if apply.demoted > 0 {
                    recording.mark_dirty(*area);
                }
            }
        }
        let demoted: usize = forget_by_area.values().map(|apply| apply.demoted).sum();
        if !died_neurons.is_empty() || demoted > 0 {
            let mut s = stats.lock().unwrap();
            s.memory_neurons_aged += died_neurons.len();
            s.memory_neurons_demoted += demoted;
        }

        // Every neuron removed this burst (expired above, evicted during creation) leaves
        // the stats cache, then its NPU footprint, then downstream consumers.
        let removed = array.drain_removed_neurons();
        if !removed.is_empty() {
            Self::count_removed_in_stats_cache(&removed, memory_area_names, memory_stats_cache);
            // Update memory utilization in state manager after deletions
            Self::update_memory_utilization_in_state_manager(&array, config);
        }
        Self::count_reactivations_in_stats_cache(
            array.drain_reactivations(),
            memory_area_names,
            memory_stats_cache,
        );
        Self::publish_pool_counters(&array, pool_counters);

        // Replay ranking: the successors of every state of a loop area whose strength changed
        // are ordered by the neuron columns (read here, behind the array lock) and stamped into
        // the NPU's successor table below. A new link is part of the ranking at once.
        let removed_ids: HashSet<u32> = removed.iter().map(|r| r.neuron_id).collect();
        let (successor_order, episodes_gone): (Vec<(u32, Vec<u32>)>, Vec<u32>) = {
            let mut recording = capture.lock().unwrap();
            let episodes_gone = recording.take_removed_episodes(&removed_ids);
            recording.forget_neurons(&removed_ids);
            for (area_idx, source, target, _) in &episode_links {
                if !removed_ids.contains(source) && !removed_ids.contains(target) {
                    recording.add_edge(*area_idx, *source, *target);
                }
            }
            let mut ranked: Vec<(u32, Vec<u32>)> = Vec::new();
            for area_idx in recording.take_dirty() {
                let Some(edges) = recording.edges_of(area_idx) else {
                    continue;
                };
                for (source, targets) in edges {
                    let mut strong: Vec<(SuccessorStrength, u32)> = targets
                        .iter()
                        .filter_map(|t| array.successor_strength(*t).map(|k| (k, *t)))
                        .collect();
                    // Strongest first; equal strength falls to the lower neuron id.
                    strong.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                    ranked.push((*source, strong.into_iter().map(|(_, t)| t).collect()));
                }
            }
            (recording.changed_orders(ranked), episodes_gone)
        };

        // The NPU is locked only after the array is released: the burst loop holds the NPU
        // and then reads the array, so holding both in the other order can deadlock.
        drop(array);
        let removal_commands = Self::remove_from_npu(npu, command_queue, &removed);
        if !episode_upserts.is_empty() || !episodes_gone.is_empty() {
            // The NPU starts a chain from an episode neuron's member list; it only reads it.
            npu.lock()
                .unwrap()
                .set_episode_members(std::mem::take(&mut episode_upserts), &episodes_gone);
        }
        if !removed.is_empty() || !episode_links.is_empty() || !successor_order.is_empty() {
            // Insert the episode links (incremental, no index rebuild). A link whose end left
            // the array this pass is dropped. Only links the NPU inserted are counted.
            let mut inserted_counts: Vec<(u32, u64, u64)> = Vec::new();
            if !episode_links.is_empty() || !successor_order.is_empty() {
                // Per area: the plain links and the piece-boundary links, inserted apart so the
                // count of boundary links is exact.
                type LinkPairs = Vec<(u32, u32)>;
                let mut by_area: HashMap<u32, (LinkPairs, LinkPairs)> = HashMap::new();
                for (area_idx, source, target, boundary) in episode_links {
                    if !removed_ids.contains(&source) && !removed_ids.contains(&target) {
                        let entry = by_area.entry(area_idx).or_default();
                        if boundary {
                            entry.1.push((source, target));
                        } else {
                            entry.0.push((source, target));
                        }
                    }
                }
                let npu_lock = npu.lock().unwrap();
                for (area_idx, (plain, boundary)) in by_area {
                    let plain_added = npu_lock.add_sequential_links_inserted(area_idx, &plain);
                    let boundary_added =
                        npu_lock.add_sequential_links_inserted(area_idx, &boundary);
                    inserted_counts.push((
                        area_idx,
                        (plain_added.len() + boundary_added.len()) as u64,
                        boundary_added.len() as u64,
                    ));
                }
                if !successor_order.is_empty() {
                    npu_lock.set_successor_order(successor_order);
                }
            }
            if !inserted_counts.is_empty() {
                let mut recording = capture.lock().unwrap();
                for (area_idx, links, boundary_links) in inserted_counts {
                    recording.record_inserted(area_idx, links, boundary_links);
                }
            }
        }

        // Enqueue commands
        if !commands.is_empty() {
            let cmd_count = commands.len();
            let mut queue = command_queue.lock().unwrap();
            let mut s = stats.lock().unwrap();

            if queue.len() + cmd_count <= config.queue_capacity {
                queue.extend(commands);
                s.plasticity_commands_enqueued += cmd_count;
            } else {
                s.plasticity_commands_dropped += cmd_count;
            }
        }

        // Removal notices are never dropped for a full queue: a dropped notice would leave
        // a storage-side twin behind for an id that no longer exists.
        if !removal_commands.is_empty() {
            command_queue.lock().unwrap().extend(removal_commands);
        }
    }

    /// Add drained per-area reactivation tallies to the cached stats.
    fn count_reactivations_in_stats_cache(
        reactivated: HashMap<u32, usize>,
        memory_area_names: &Arc<Mutex<HashMap<u32, String>>>,
        memory_stats_cache: &MemoryStatsCache,
    ) {
        if reactivated.is_empty() {
            return;
        }
        let names = memory_area_names.lock().unwrap();
        for (area_idx, count) in reactivated {
            if let Some(area_name) = names.get(&area_idx) {
                memory_stats_cache::on_neuron_reactivated(memory_stats_cache, area_name, count);
            }
        }
    }

    /// Count removed neurons against their area's cached stats.
    fn count_removed_in_stats_cache(
        removed: &[RemovedMemoryNeuron],
        memory_area_names: &Arc<Mutex<HashMap<u32, String>>>,
        memory_stats_cache: &MemoryStatsCache,
    ) {
        let names = memory_area_names.lock().unwrap();
        for record in removed.iter().filter(|record| record.counted_in_stats) {
            let Some(area_name) = names.get(&record.area_idx) else {
                continue;
            };
            match record.reason {
                MemoryNeuronRemovalReason::Expired => {
                    memory_stats_cache::on_neuron_deleted(memory_stats_cache, area_name)
                }
                MemoryNeuronRemovalReason::Evicted => {
                    memory_stats_cache::on_neuron_evicted(memory_stats_cache, area_name)
                }
                MemoryNeuronRemovalReason::ShapeChanged => {
                    memory_stats_cache::on_neuron_deleted(memory_stats_cache, area_name)
                }
                MemoryNeuronRemovalReason::Requested => {
                    memory_stats_cache::on_neuron_deleted(memory_stats_cache, area_name)
                }
                MemoryNeuronRemovalReason::MemberRemoved => {
                    memory_stats_cache::on_neuron_deleted(memory_stats_cache, area_name)
                }
            }
        }
    }

    /// Promote the given memory-neuron ids to long-term memory; returns the promoted slots.
    /// Neurons in a frozen area are not promoted.
    fn promote_reward_consolidated(
        array: &mut MemoryNeuronArray,
        ids: &[u32],
        frozen_areas: &HashSet<u32>,
    ) -> Vec<usize> {
        let mut promoted = Vec::new();
        for &id in ids {
            let frozen = array
                .active_neuron_area_idx(id)
                .is_some_and(|area| frozen_areas.contains(&area));
            if frozen {
                continue;
            }
            if let Some(idx) = array.promote_to_longterm_by_id(id) {
                promoted.push(idx);
            }
        }
        promoted
    }

    /// Remove the NPU-side footprint of removed neurons and return their notices.
    ///
    /// One NPU lock per call covers the whole batch. Each neuron costs time proportional to
    /// its own synapses. Queued commands that would re-register a removed id are dropped.
    fn remove_from_npu(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        command_queue: &Arc<Mutex<Vec<PlasticityCommand>>>,
        removed: &[RemovedMemoryNeuron],
    ) -> Vec<PlasticityCommand> {
        if removed.is_empty() {
            return Vec::new();
        }
        let removals: Vec<(u32, u32)> = removed
            .iter()
            .map(|record| (record.area_idx, record.neuron_id))
            .collect();
        {
            let mut npu_lock = npu.lock().unwrap();
            npu_lock.remove_memory_neuron_runtime_state(&removals);
        }
        {
            let ids: AHashSet<u32> = removed.iter().map(|record| record.neuron_id).collect();
            command_queue
                .lock()
                .unwrap()
                .retain(|command| !command_neuron_id(command).is_some_and(|id| ids.contains(&id)));
        }
        removed
            .iter()
            .map(|record| PlasticityCommand::MemoryNeuronRemoved {
                neuron_id: record.neuron_id,
                area_idx: record.area_idx,
                reason: record.reason,
            })
            .collect()
    }

    /// Count a failed creation and log it at most once per area per
    /// [`CREATION_FAILURE_WARN_PERIOD`], with the number of lines suppressed since the last.
    fn note_creation_failure(
        array: &MemoryNeuronArray,
        area_idx: u32,
        pattern_hash: u64,
        lifecycle_config: &MemoryNeuronLifecycleConfig,
        memory_area_names: &Arc<Mutex<HashMap<u32, String>>>,
        memory_stats_cache: &MemoryStatsCache,
        limiter: &Arc<Mutex<TimeLogRateLimiter>>,
    ) {
        if let Some(area_name) = memory_area_names.lock().unwrap().get(&area_idx) {
            memory_stats_cache::on_creation_failed(memory_stats_cache, area_name);
        }
        let Some(suppressed) = limiter
            .lock()
            .unwrap()
            .should_emit(area_idx, std::time::Instant::now())
        else {
            return;
        };
        let id_stats = array.get_id_allocation_stats();
        tracing::warn!(target: "plasticity",
            "[PLASTICITY] Failed to create memory neuron in area {} (pattern {}): area {} of cap {} (0 = none), eviction={}, pool {}/{} in use ({} LTM), ids {}/{} allocated{}",
            area_idx,
            pattern_hash,
            array.area_neuron_count(area_idx),
            lifecycle_config.memory_neuron_cap,
            lifecycle_config.ltm_eviction.as_str(),
            array.pool_in_use(),
            array.pool_capacity(),
            array.pool_ltm(),
            id_stats.memory_allocated,
            id_stats.memory_capacity,
            if suppressed > 0 {
                format!(" ({} similar failures suppressed since the last line)", suppressed)
            } else {
                String::new()
            }
        );
    }

    /// Neuron set hashed for one upstream frame.
    ///
    /// `live_ids` is the fire queue for this burst. When it is present, it replaces the
    /// ledger bitmap so a stale ledger pattern cannot recall a memory neuron after its
    /// upstream area has stopped firing. `None` keeps the ledger frame because the queue
    /// belongs to a different burst.
    fn pattern_bitmap_for_frame(
        ledger_ids: impl IntoIterator<Item = u32>,
        live_ids: Option<&[u32]>,
    ) -> HashSet<u32> {
        match live_ids {
            Some(live) => live.iter().copied().collect(),
            None => ledger_ids.into_iter().collect(),
        }
    }

    /// Encode dense upstream MP windows into D-1 change steps.
    ///
    /// Steps run oldest to newest; within a step, upstream areas keep the sorted
    /// order `mp_windows` was fetched in. Returns `None` when any upstream MP
    /// window is missing or the windows are misaligned, since a partial window
    /// would hash to a different pattern than the full one.
    fn encode_change_steps(
        encoding: &MpChangeEncoding,
        upstream_count: usize,
        mp_windows: Option<&[PerAreaMpWindow]>,
    ) -> Option<Vec<ChangeStep>> {
        let windows = mp_windows?;
        if windows.len() != upstream_count || windows.is_empty() {
            tracing::trace!(
                target: "plasticity",
                "[PLASTICITY] Change encoding skipped: {} of {} upstream MP windows available",
                windows.len(),
                upstream_count
            );
            return None;
        }
        let frame_count = windows[0].1.len();
        if windows.iter().any(|(_, w)| w.len() != frame_count) {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] Change encoding skipped: misaligned upstream MP windows"
            );
            return None;
        }
        let mut steps = Vec::with_capacity(frame_count.saturating_sub(1) * windows.len());
        for frame_i in 1..frame_count {
            for (_, window) in windows {
                steps.push(encoding.encode_step(&window[frame_i - 1].1, &window[frame_i].1));
            }
        }
        Some(steps)
    }

    /// Keep the encoded change steps of a new neuron by upstream neuron id.
    ///
    /// `steps` is the flat output of [`Self::encode_change_steps`]: step-major, one entry per
    /// upstream area in `upstream_sorted` order. Only regroups what is in hand: no NPU access.
    /// Resolution to voxel position happens at export. Returns `None` for a malformed shape.
    fn change_record_from_steps(
        upstream_sorted: &[u32],
        steps: &[ChangeStep],
    ) -> Option<MemoryChangeRecord> {
        let area_count = upstream_sorted.len();
        if area_count == 0 || steps.len() % area_count != 0 {
            return None;
        }
        let record_steps = steps
            .chunks(area_count)
            .map(|step_group| {
                step_group
                    .iter()
                    .map(|step| {
                        let mut entries: Vec<ChangeEntry> = step.clone();
                        entries.sort_unstable();
                        entries
                    })
                    .collect()
            })
            .collect();
        Some(MemoryChangeRecord {
            upstream_areas: upstream_sorted.to_vec(),
            steps: record_steps,
        })
    }

    /// Empty replay frames are a fault only when this memory area has a twin to drive.
    /// A memory area fed by another memory area does not form a twin, so an empty list is expected.
    fn empty_replay_is_fault(
        frames_empty: bool,
        change_encoded: bool,
        has_replay_twin: bool,
    ) -> bool {
        frames_empty && !change_encoded && has_replay_twin
    }

    fn memory_area_has_replay_twin(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        memory_area_idx: u32,
        upstream_areas: &[u32],
    ) -> bool {
        let npu_lock = npu.lock().unwrap();
        upstream_areas.iter().any(|upstream| {
            npu_lock
                .get_memory_twin_mapping(memory_area_idx, *upstream)
                .is_some()
        })
    }

    /// Build replay frames from dense upstream windows for pattern reconstruction.
    /// When `mp_windows` is Some, membrane potentials are captured per coordinate.
    fn build_replay_frames(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        windows: &[(u32, Vec<(u64, roaring::RoaringBitmap)>)],
        mp_windows: Option<&[PerAreaMpWindow]>,
    ) -> Vec<ReplayFrame> {
        if windows.is_empty() {
            return Vec::new();
        }

        let npu_lock = npu.lock().unwrap();
        let mut frames = Vec::new();
        let mut empty_bitmaps = 0usize;
        let mut missing_coords = 0usize;
        for (upstream_area_idx, window) in windows {
            let mp_window_for_area = mp_windows.and_then(|mw| {
                mw.iter()
                    .find(|(idx, _)| idx == upstream_area_idx)
                    .map(|(_, w)| w)
            });

            for (offset, (_timestep, bitmap)) in window.iter().enumerate() {
                if bitmap.is_empty() {
                    empty_bitmaps += 1;
                    continue;
                }

                let mp_map = mp_window_for_area
                    .and_then(|w| w.get(offset))
                    .map(|(_, mp)| mp);

                let mut entries: Vec<((u32, u32, u32), Option<f32>)> = bitmap
                    .iter()
                    .filter_map(|neuron_id| {
                        let coord = npu_lock.get_neuron_coordinates(neuron_id)?;
                        let mp = mp_map.and_then(|m| m.get(&neuron_id).copied());
                        Some((coord, mp))
                    })
                    .collect();
                if entries.is_empty() {
                    missing_coords += 1;
                    continue;
                }
                entries.sort_unstable_by_key(|(coord, _)| *coord);

                let coords: Vec<(u32, u32, u32)> = entries.iter().map(|(c, _)| *c).collect();
                let membrane_potentials = if mp_map.is_some() {
                    Some(entries.iter().map(|(_, mp)| mp.unwrap_or(0.0)).collect())
                } else {
                    None
                };

                frames.push(ReplayFrame {
                    offset: offset as u32,
                    upstream_area_idx: *upstream_area_idx,
                    coords,
                    membrane_potentials,
                });
            }
        }
        tracing::debug!(
            target: "plasticity",
            "[PLASTICITY] Replay frames built frames={} empty_bitmaps={} missing_coords={}",
            frames.len(),
            empty_bitmaps,
            missing_coords
        );

        frames
    }

    /// Average membrane potentials between stored replay frames and new ones (EMA alpha=0.5).
    /// Retrieves existing frames from NPU, averages with new frames, returns merged result.
    fn average_replay_frame_mps(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        neuron_id: u32,
        new_frames: &[ReplayFrame],
    ) -> Vec<ReplayFrame> {
        let npu_lock = npu.lock().unwrap();
        let stored = match npu_lock.get_memory_replay_frames(neuron_id) {
            Some(arc) => arc,
            None => return new_frames.to_vec(),
        };
        drop(npu_lock);

        if stored.len() != new_frames.len() {
            return new_frames.to_vec();
        }

        new_frames
            .iter()
            .zip(stored.iter())
            .map(|(new_frame, old_frame)| {
                let membrane_potentials = match (
                    &new_frame.membrane_potentials,
                    &old_frame.membrane_potentials,
                ) {
                    (Some(new_mps), Some(old_mps)) if new_mps.len() == old_mps.len() => Some(
                        new_mps
                            .iter()
                            .zip(old_mps.iter())
                            .map(|(new_mp, old_mp)| (old_mp + new_mp) / 2.0)
                            .collect(),
                    ),
                    (Some(new_mps), None) => Some(new_mps.clone()),
                    _ => new_frame.membrane_potentials.clone(),
                };
                ReplayFrame {
                    offset: new_frame.offset,
                    upstream_area_idx: new_frame.upstream_area_idx,
                    coords: new_frame.coords.clone(),
                    membrane_potentials,
                }
            })
            .collect()
    }

    fn spatial_signature_from_replay(frames: &[ReplayFrame]) -> u64 {
        let mut by_offset: std::collections::BTreeMap<u32, Vec<(u32, u32, u32)>> =
            std::collections::BTreeMap::new();
        for frame in frames {
            by_offset
                .entry(frame.offset)
                .or_default()
                .extend(frame.coords.iter().copied());
        }
        let stacked: Vec<Vec<(u32, u32, u32)>> = by_offset.into_values().collect();
        spatial_signature_hash(&stacked)
    }

    fn class_channels_from_replay(
        frames: &[ReplayFrame],
        class_width: u32,
        class_height: u32,
        class_channel_count: u32,
    ) -> Vec<u32> {
        let mut channels = HashSet::new();
        for frame in frames {
            for &(x, y, z) in &frame.coords {
                let channel = class_channel_index(x, y, z, class_width, class_height);
                if channel < class_channel_count {
                    channels.insert(channel);
                }
            }
        }
        let mut out: Vec<u32> = channels.into_iter().collect();
        out.sort_unstable();
        out
    }

    /// Bind class-memory encode hits onto the kernel-memory neurons encoded in the same burst.
    fn bind_classifier_class_channels(
        array: &mut MemoryNeuronArray,
        memory_areas: &HashMap<u32, MemoryAreaConfig>,
        encoded_this_burst: &[(u32, usize, Vec<ReplayFrame>)],
    ) {
        for (kernel_area_idx, kernel_cfg) in memory_areas {
            let Some(scan) = kernel_cfg.scan.as_ref() else {
                continue;
            };
            let class_hits: Vec<u32> = encoded_this_burst
                .iter()
                .filter(|(area_idx, _, _)| *area_idx == scan.class_memory_area_idx)
                .flat_map(|(_, _, frames)| {
                    Self::class_channels_from_replay(
                        frames,
                        scan.class_area_width,
                        scan.class_area_height,
                        scan.class_channel_count,
                    )
                })
                .collect();
            if class_hits.is_empty() {
                continue;
            }
            if scan.scanner_mask.is_some() {
                continue;
            }
            // Only kernel patterns encoded with this label learn it; binding every stored
            // pattern would give all of them every class and make recall a tie.
            let co_encoded = encoded_this_burst
                .iter()
                .filter(|(area_idx, _, _)| area_idx == kernel_area_idx)
                .map(|(_, neuron_idx, _)| *neuron_idx);
            for neuron_idx in co_encoded {
                for channel in &class_hits {
                    array.bind_class_channel(neuron_idx, *channel);
                }
            }
        }
    }

    /// Learn one long-term pattern per active image window, labeled by mask Z.
    #[allow(clippy::too_many_arguments)]
    fn run_scanner_training(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        array: &mut MemoryNeuronArray,
        memory_areas: &HashMap<u32, MemoryAreaConfig>,
        memory_lifecycle_configs: &Arc<Mutex<HashMap<u32, MemoryNeuronLifecycleConfig>>>,
        memory_area_names: &Arc<Mutex<HashMap<u32, String>>>,
        memory_stats_cache: &crate::memory_stats_cache::MemoryStatsCache,
        current_timestep: u64,
        commands: &mut Vec<PlasticityCommand>,
        stats: &Arc<Mutex<PlasticityStats>>,
        creation_failure_warn_limiter: &Arc<Mutex<TimeLogRateLimiter>>,
        formation_suppressed: &std::collections::HashSet<u32>,
        frozen_areas: &std::collections::HashSet<u32>,
    ) {
        let lifecycle_configs = memory_lifecycle_configs.lock().unwrap();
        for (kernel_area_idx, kernel_cfg) in memory_areas {
            let Some(scan) = kernel_cfg.scan.as_ref() else {
                continue;
            };
            let Some(mask) = scan.scanner_mask.as_ref() else {
                continue;
            };
            if scan.kernel.voxel_count() == 0
                || scan.sources.is_empty()
                || scan.class_channel_count == 0
            {
                continue;
            }
            let temporal_depth = kernel_cfg.temporal_depth.max(1) as usize;
            let lifecycle_config = lifecycle_configs
                .get(kernel_area_idx)
                .copied()
                .unwrap_or_default();
            let Some(mask_newest) = Self::newest_mask_classes(
                npu,
                mask.mask_area_idx,
                scan.class_channel_count,
                current_timestep,
                temporal_depth,
            ) else {
                continue;
            };
            if mask_newest.is_empty() {
                continue;
            }
            for source in &scan.sources {
                let frames = {
                    let npu_lock = npu.lock().unwrap();
                    let window = match npu_lock.get_fire_ledger_dense_window_bitmaps(
                        source.field_area_idx,
                        current_timestep,
                        temporal_depth,
                    ) {
                        Ok(w) => w,
                        Err(_) => continue,
                    };
                    let mut coord_frames: Vec<Vec<(u32, u32, u32)>> = Vec::new();
                    for (_t, bitmap) in &window {
                        let mut coords: Vec<(u32, u32, u32)> = bitmap
                            .iter()
                            .filter_map(|neuron_id| npu_lock.get_neuron_coordinates(neuron_id))
                            .collect();
                        coords.sort_unstable();
                        coord_frames.push(coords);
                    }
                    coord_frames
                };
                let windows = collect_active_scan_windows(
                    &frames,
                    scan.kernel,
                    source.field_width,
                    source.field_height,
                    source.field_depth,
                    scan.min_window_activity,
                );
                for window in windows {
                    let channels = mask_channels_in_window(
                        &mask_newest,
                        window.origin.0,
                        window.origin.1,
                        scan.kernel.width,
                        scan.kernel.height,
                        scan.class_channel_count,
                    );
                    if channels.is_empty() {
                        continue;
                    }
                    if formation_suppressed.contains(kernel_area_idx)
                        && array
                            .find_neuron_by_pattern(*kernel_area_idx, &window.spatial_hash)
                            .is_none()
                    {
                        if let Some(area_name) =
                            memory_area_names.lock().unwrap().get(kernel_area_idx)
                        {
                            crate::memory_stats_cache::on_formation_suppressed(
                                memory_stats_cache,
                                area_name,
                            );
                        }
                        continue;
                    }
                    let Some(neuron_idx) = array.create_memory_neuron_except(
                        window.spatial_hash,
                        *kernel_area_idx,
                        current_timestep,
                        &lifecycle_config,
                        frozen_areas,
                    ) else {
                        Self::note_creation_failure(
                            array,
                            *kernel_area_idx,
                            window.spatial_hash,
                            &lifecycle_config,
                            memory_area_names,
                            memory_stats_cache,
                            creation_failure_warn_limiter,
                        );
                        continue;
                    };
                    let created = array
                        .get_activation_count(neuron_idx)
                        .is_some_and(|count| count == 1);
                    array.set_spatial_signature(neuron_idx, window.spatial_hash);
                    for channel in channels {
                        if channel < scan.class_channel_count {
                            array.bind_class_channel(neuron_idx, channel);
                        }
                    }
                    let Some(neuron_id) = array.get_neuron_id(neuron_idx) else {
                        continue;
                    };
                    if created {
                        if let Some(area_name) =
                            memory_area_names.lock().unwrap().get(kernel_area_idx)
                        {
                            crate::memory_stats_cache::on_neuron_created(
                                memory_stats_cache,
                                area_name,
                            );
                        }
                        let mut recorded = stats.lock().unwrap();
                        recorded.memory_neurons_created += 1;
                        drop(recorded);
                    }
                    commands.push(PlasticityCommand::RegisterMemoryNeuron {
                        neuron_id,
                        area_idx: *kernel_area_idx,
                        threshold: 1.0,
                        membrane_potential: 0.0,
                    });
                }
            }
        }
    }

    /// Class channels in the correct-answer area for one scanning instance.
    ///
    /// A connected area with no firing is [`AnswerObservation::Silent`]: the
    /// gap before a label arrives is not pain.
    #[allow(clippy::too_many_arguments)]
    fn feedback_channels_for_window(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        reward: &ClassifierRewardConfig,
        origin: (u32, u32, u32),
        class_channel_count: u32,
        class_area_width: u32,
        class_area_height: u32,
        current_timestep: u64,
        temporal_depth: usize,
    ) -> AnswerObservation {
        let Some(feedback_area_idx) = reward.feedback_area_idx else {
            return AnswerObservation::Absent;
        };
        if reward.feedback_layout == AnswerFeedbackLayout::OutputColumn {
            let classes = Self::newest_mask_classes(
                npu,
                feedback_area_idx,
                class_channel_count,
                current_timestep,
                temporal_depth,
            )
            .unwrap_or_default();
            let mut channels: Vec<u32> = classes
                .into_iter()
                .filter(|(x, y, _)| *x == origin.0 && *y == origin.1)
                .map(|(_, _, class_id)| class_id)
                .collect();
            channels.sort_unstable();
            channels.dedup();
            return if channels.is_empty() {
                AnswerObservation::Silent
            } else {
                AnswerObservation::Present(channels)
            };
        }
        let Ok(npu_lock) = npu.lock() else {
            return AnswerObservation::Silent;
        };
        let Ok(window) = npu_lock.get_fire_ledger_dense_window_bitmaps(
            feedback_area_idx,
            current_timestep,
            temporal_depth,
        ) else {
            return AnswerObservation::Silent;
        };
        let Some((_, newest)) = window.last() else {
            return AnswerObservation::Silent;
        };
        let mut channels = Vec::new();
        for neuron_id in newest.iter() {
            let Some((x, y, z)) = npu_lock.get_neuron_coordinates(neuron_id) else {
                continue;
            };
            let channel = match reward.feedback_layout {
                AnswerFeedbackLayout::OutputColumn => continue,
                AnswerFeedbackLayout::ClassVolume => {
                    class_channel_index(x, y, z, class_area_width, class_area_height)
                }
                AnswerFeedbackLayout::ImageClass => {
                    class_channel_index(x, y, z, reward.feedback_width, reward.feedback_height)
                }
            };
            if channel < class_channel_count {
                channels.push(channel);
            }
        }
        channels.sort_unstable();
        channels.dedup();
        if channels.is_empty() {
            AnswerObservation::Silent
        } else {
            AnswerObservation::Present(channels)
        }
    }

    /// `(x, y, class_id)` for every voxel of a single-layer class map that fired on the newest burst.
    ///
    /// The class is decoded from the firing-time potential. Voxels whose potential names
    /// no class are dropped. `None` when the area's fire ledger or MP window is unavailable.
    fn newest_mask_classes(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        area_idx: u32,
        class_count: u32,
        current_timestep: u64,
        temporal_depth: usize,
    ) -> Option<Vec<(u32, u32, u32)>> {
        let npu_lock = npu.lock().ok()?;
        let window = npu_lock
            .get_fire_ledger_dense_window_mp(area_idx, current_timestep, temporal_depth)
            .ok()?;
        let (_, newest) = window.last()?;
        let mut classes: Vec<(u32, u32, u32)> = newest
            .iter()
            .filter_map(|(neuron_id, potential)| {
                let (x, y, _) = npu_lock.get_neuron_coordinates(*neuron_id)?;
                let class_id = decode_class_potential(*potential, class_count)?;
                Some((x, y, class_id))
            })
            .collect();
        classes.sort_unstable();
        Some(classes)
    }

    /// Spike written on the winning depth of a kernel-mode class output.
    const KERNEL_CLASS_OUTPUT_POTENTIAL: f32 = 1.0;

    /// Kernel mode reports one class for the whole field at depth `z`.
    fn kernel_class_output_coord(
        votes: &HashMap<(u32, u32), HashMap<u32, f32>>,
        class_count: u32,
    ) -> Option<(u32, u32, u32)> {
        let mut totals: HashMap<u32, f32> = HashMap::new();
        for pixel in votes.values() {
            for (class_id, score) in pixel {
                if *class_id >= class_count {
                    continue;
                }
                *totals.entry(*class_id).or_insert(0.0) += *score;
            }
        }
        let winner =
            totals.iter().fold(
                None,
                |best: Option<(u32, f32)>, (class_id, score)| match best {
                    Some((best_id, best_score))
                        if best_score > *score || (best_score == *score && best_id < *class_id) =>
                    {
                        Some((best_id, best_score))
                    }
                    _ => Some((*class_id, *score)),
                },
            )?;
        Some((0, 0, winner.0))
    }

    /// One class per detected pixel, and the potential that encodes it.
    ///
    /// Votes are summed per class; the highest total wins and ties go to the lower class id,
    /// so overlapping windows write each pixel exactly once.
    fn detection_twin_writes(
        votes: &HashMap<(u32, u32), HashMap<u32, f32>>,
        class_count: u32,
    ) -> (Vec<(u32, u32, u32)>, Vec<f32>) {
        let mut pixels: Vec<&(u32, u32)> = votes.keys().collect();
        pixels.sort_unstable();
        let mut coords = Vec::with_capacity(pixels.len());
        let mut potentials = Vec::with_capacity(pixels.len());
        for pixel in pixels {
            let winner =
                votes[pixel]
                    .iter()
                    .fold(
                        None,
                        |best: Option<(u32, f32)>, (class_id, score)| match best {
                            Some((best_id, best_score))
                                if best_score > *score
                                    || (best_score == *score && best_id < *class_id) =>
                            {
                                Some((best_id, best_score))
                            }
                            _ => Some((*class_id, *score)),
                        },
                    );
            let Some((class_id, _)) = winner else {
                continue;
            };
            let Ok(potential) = encode_class_potential(class_id, class_count) else {
                continue;
            };
            coords.push((pixel.0, pixel.1, 0));
            potentials.push(potential);
        }
        (coords, potentials)
    }

    fn confidence_coord(
        channel: u32,
        width: u32,
        height: u32,
        depth: u32,
    ) -> Option<(u32, u32, u32)> {
        if width > 1 && height == 1 && depth == 1 && channel < width {
            return Some((channel, 0, 0));
        }
        if height > 1 && width == 1 && depth == 1 && channel < height {
            return Some((0, channel, 0));
        }
        if depth > 1 && width == 1 && height == 1 && channel < depth {
            return Some((0, 0, channel));
        }
        let plane = width.saturating_mul(height);
        if plane == 0 || depth == 0 {
            return None;
        }
        let volume = plane.saturating_mul(depth);
        if channel >= volume {
            return None;
        }
        let z = channel / plane;
        let rest = channel % plane;
        Some((rest % width, rest / width, z))
    }

    fn area_fired_this_burst(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        area_idx: u32,
        current_timestep: u64,
        temporal_depth: usize,
    ) -> bool {
        let Ok(npu_lock) = npu.lock() else {
            return false;
        };
        let Ok(window) = npu_lock.get_fire_ledger_dense_window_bitmaps(
            area_idx,
            current_timestep,
            temporal_depth,
        ) else {
            return false;
        };
        window.last().is_some_and(|(_, newest)| !newest.is_empty())
    }

    fn run_episodic_scan(
        npu: &Arc<feagi_npu_burst_engine::TracingMutex<feagi_npu_burst_engine::DynamicNPU>>,
        array: &mut MemoryNeuronArray,
        memory_areas: &HashMap<u32, MemoryAreaConfig>,
        current_timestep: u64,
    ) {
        for (kernel_area_idx, kernel_cfg) in memory_areas {
            let Some(scan) = kernel_cfg.scan.as_ref() else {
                continue;
            };
            if scan.kernel.voxel_count() == 0 || scan.sources.is_empty() {
                continue;
            }
            let temporal_depth = kernel_cfg.temporal_depth.max(1) as usize;
            for source in &scan.sources {
                let field_volume = u64::from(source.field_width)
                    .saturating_mul(u64::from(source.field_height))
                    .saturating_mul(u64::from(source.field_depth));
                let (frames, fired_count) = {
                    let npu_lock = npu.lock().unwrap();
                    let window = match npu_lock.get_fire_ledger_dense_window_bitmaps(
                        source.field_area_idx,
                        current_timestep,
                        temporal_depth,
                    ) {
                        Ok(w) => w,
                        Err(_) => continue,
                    };
                    let mut coord_frames: Vec<Vec<(u32, u32, u32)>> = Vec::new();
                    let mut newest_count = 0usize;
                    for (i, (_t, bitmap)) in window.iter().enumerate() {
                        let mut coords: Vec<(u32, u32, u32)> = bitmap
                            .iter()
                            .filter_map(|neuron_id| npu_lock.get_neuron_coordinates(neuron_id))
                            .collect();
                        coords.sort_unstable();
                        if i + 1 == window.len() {
                            newest_count = coords.len();
                        }
                        coord_frames.push(coords);
                    }
                    (coord_frames, newest_count)
                };
                if should_skip_scan(fired_count, field_volume, scan.scan_skip_density) {
                    continue;
                }
                let windows = collect_active_scan_windows(
                    &frames,
                    scan.kernel,
                    source.field_width,
                    source.field_height,
                    source.field_depth,
                    scan.min_window_activity,
                );
                if windows.is_empty() {
                    if scan.reward.is_some() {
                        array
                            .presentation_ledger_mut()
                            .expire_area(*kernel_area_idx);
                    }
                    continue;
                }
                let learn_open = scan.reward.as_ref().is_none_or(|reward| {
                    reward.learn_area_idx.is_none_or(|learn_area_idx| {
                        Self::area_fired_this_burst(
                            npu,
                            learn_area_idx,
                            current_timestep,
                            temporal_depth,
                        )
                    })
                });
                let mut votes: HashMap<(u32, u32), HashMap<u32, f32>> = HashMap::new();
                let mut confidence: HashMap<u32, f32> = HashMap::new();
                let mut pain_this_source = false;
                let mut pleasure_this_source = false;
                for window in windows {
                    let observation = scan.reward.as_ref().map(|reward| {
                        Self::feedback_channels_for_window(
                            npu,
                            reward,
                            window.origin,
                            scan.class_channel_count,
                            scan.class_area_width,
                            scan.class_area_height,
                            current_timestep,
                            temporal_depth,
                        )
                    });
                    let matches =
                        array.find_ltm_by_spatial_signature(*kernel_area_idx, window.spatial_hash);
                    for neuron_idx in matches {
                        if let Some(reward) = scan.reward.as_ref() {
                            let current_channels = array.get_class_channels(neuron_idx);
                            let spatial_hash = window.spatial_hash;
                            array.presentation_ledger_mut().record(RecordedDecision {
                                burst: current_timestep,
                                area_idx: *kernel_area_idx,
                                neuron_idx,
                                origin: window.origin,
                                spatial_hash,
                                channels: current_channels.clone(),
                            });
                            array
                                .presentation_ledger_mut()
                                .prune(current_timestep, reward.answer_latency_bursts);
                            let graded = if reward.answer_latency_bursts == 0 {
                                Some(current_channels)
                            } else {
                                array.presentation_ledger_mut().channels_at(
                                    current_timestep,
                                    reward.answer_latency_bursts,
                                    *kernel_area_idx,
                                    neuron_idx,
                                    window.origin,
                                )
                            };
                            let skip = !learn_open
                                || matches!(observation, Some(AnswerObservation::Silent))
                                || graded.is_none()
                                || array
                                    .presentation_ledger_mut()
                                    .already_corrected(*kernel_area_idx, spatial_hash);
                            if !skip {
                                if let Some(decision) = graded {
                                    let feedback = match observation
                                        .clone()
                                        .unwrap_or(AnswerObservation::Absent)
                                    {
                                        AnswerObservation::Absent => None,
                                        AnswerObservation::Silent => None,
                                        AnswerObservation::Present(channels) => Some(channels),
                                    };
                                    if !matches!(observation, Some(AnswerObservation::Silent)) {
                                        for channel in &decision {
                                            array.ensure_class_channel_weight(
                                                neuron_idx,
                                                *channel,
                                                reward.pleasure_step,
                                            );
                                        }
                                        let updates = scanning_instance_affect(
                                            &decision,
                                            feedback.as_deref(),
                                        );
                                        if !updates.is_empty() {
                                            let mut applied_reward = false;
                                            for update in updates {
                                                let driver_idx = match update.affect {
                                                    ChannelAffect::Pleasure => {
                                                        reward.pleasure_area_idx
                                                    }
                                                    ChannelAffect::Pain => reward.pain_area_idx,
                                                };
                                                let signal = npu.lock().ok().and_then(|guard| {
                                                    guard.authored_reward_signal(driver_idx)
                                                });
                                                let Some(signal) = signal else {
                                                    continue;
                                                };
                                                let step = match update.affect {
                                                    ChannelAffect::Pleasure => reward.pleasure_step,
                                                    ChannelAffect::Pain => reward.pain_step,
                                                };
                                                let delta = step * signal;
                                                let initial = if update.bind {
                                                    0.0
                                                } else {
                                                    reward.pleasure_step
                                                };
                                                array.apply_class_channel_delta(
                                                    neuron_idx,
                                                    update.channel,
                                                    delta,
                                                    reward.max_weight,
                                                    initial,
                                                );
                                                match update.affect {
                                                    ChannelAffect::Pleasure => {
                                                        pleasure_this_source = true
                                                    }
                                                    ChannelAffect::Pain => pain_this_source = true,
                                                }
                                                applied_reward = true;
                                            }
                                            if applied_reward {
                                                array
                                                    .presentation_ledger_mut()
                                                    .mark_corrected(*kernel_area_idx, spatial_hash);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        for class_z in array.get_class_channels(neuron_idx) {
                            if class_z >= scan.class_channel_count {
                                continue;
                            }
                            let vote = array
                                .class_channel_weight(neuron_idx, class_z)
                                .unwrap_or(1.0);
                            *votes
                                .entry((window.origin.0, window.origin.1))
                                .or_default()
                                .entry(class_z)
                                .or_insert(0.0) += vote;
                            if let Some(reward) = scan.reward.as_ref() {
                                if let Some(weight) =
                                    array.class_channel_weight(neuron_idx, class_z)
                                {
                                    let surplus = weight - reward.firing_threshold;
                                    if surplus > 0.0 {
                                        let entry = confidence.entry(class_z).or_insert(0.0);
                                        if surplus > *entry {
                                            *entry = surplus;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(reward) = scan.reward.as_ref() {
                    if let Some(confidence_area_idx) = reward.confidence_area_idx {
                        if !confidence.is_empty() {
                            let mut coords = Vec::new();
                            let mut potentials = Vec::new();
                            let mut channels: Vec<u32> = confidence.keys().copied().collect();
                            channels.sort_unstable();
                            for channel in channels {
                                let Some(coord) = Self::confidence_coord(
                                    channel,
                                    reward.confidence_width,
                                    reward.confidence_height,
                                    reward.confidence_depth,
                                ) else {
                                    continue;
                                };
                                coords.push(coord);
                                potentials.push(confidence[&channel]);
                            }
                            if !coords.is_empty() {
                                if let Ok(npu_lock) = npu.lock() {
                                    npu_lock.schedule_replay_injection(
                                        current_timestep.saturating_add(1),
                                        confidence_area_idx,
                                        coords,
                                        Some(potentials),
                                    );
                                }
                            }
                        }
                    }
                }
                if let Some(reward) = scan.reward.as_ref() {
                    if let Ok(npu_lock) = npu.lock() {
                        if pain_this_source {
                            npu_lock.schedule_replay_injection(
                                current_timestep.saturating_add(1),
                                reward.pain_area_idx,
                                vec![(0, 0, 0)],
                                None,
                            );
                        }
                        if pleasure_this_source {
                            npu_lock.schedule_replay_injection(
                                current_timestep.saturating_add(1),
                                reward.pleasure_area_idx,
                                vec![(0, 0, 0)],
                                None,
                            );
                        }
                    }
                }
                if votes.is_empty() {
                    continue;
                }
                let (coords, potentials) = if scan.scanner_mask.is_none() {
                    match Self::kernel_class_output_coord(&votes, scan.class_channel_count) {
                        Some(coord) => (vec![coord], vec![Self::KERNEL_CLASS_OUTPUT_POTENTIAL]),
                        None => continue,
                    }
                } else {
                    Self::detection_twin_writes(&votes, scan.class_channel_count)
                };
                if coords.is_empty() {
                    continue;
                }
                if let Ok(npu_lock) = npu.lock() {
                    if let Err(error) = npu_lock.schedule_valued_force_fire(
                        current_timestep.saturating_add(1),
                        source.twin_area_idx,
                        coords,
                        potentials,
                    ) {
                        tracing::warn!(
                            target: "plasticity",
                            "[PLASTICITY] Detection twin {} write rejected: {}",
                            source.twin_area_idx,
                            error
                        );
                    }
                }
            }
        }
    }

    /// Register a memory area for pattern detection
    pub fn register_memory_area(
        &self,
        area_idx: u32,
        area_name: String,
        temporal_depth: u32,
        upstream_areas: Vec<u32>,
        lifecycle_config: Option<MemoryNeuronLifecycleConfig>,
        mp_mode: MemoryMpMode,
    ) -> bool {
        let Some(mp_mode) = Self::resolve_mp_mode(area_idx, temporal_depth, mp_mode) else {
            return false;
        };
        let upstream_len = upstream_areas.len();
        let upstream_clone = upstream_areas.clone();
        let mut areas = self.memory_areas.lock().unwrap();
        let existing_scan = areas.get(&area_idx).and_then(|cfg| cfg.scan.clone());
        areas.insert(
            area_idx,
            MemoryAreaConfig {
                temporal_depth,
                upstream_areas,
                mp_mode,
                scan: existing_scan,
            },
        );

        {
            // Released before the array lock: the burst thread locks the array first and
            // the names and configs second.
            let mut names = self.memory_area_names.lock().unwrap();
            names.insert(area_idx, area_name.clone());
        }

        if let Some(config) = lifecycle_config {
            let sanitized = self.sanitize_lifecycle_config(config);
            self.memory_lifecycle_configs
                .lock()
                .unwrap()
                .insert(area_idx, sanitized);
            // Re-registering an existing area (a cap or eviction update) only replaces its
            // settings. Its neurons stay.
            let mut array = self.memory_neuron_array.lock().unwrap();
            array.set_area_eviction(area_idx, sanitized.ltm_eviction);
            array.set_area_cap(area_idx, sanitized.memory_neuron_cap);
        }

        // Ensure FireLedger tracks upstream areas for the requested temporal depth (STDP ledger).
        // Also track the memory cortical area on the episodic memory FireLedger (pattern-injection fires).
        if let Ok(mut npu) = self.npu.lock() {
            let desired = temporal_depth as usize;
            let existing_configs = npu.get_all_fire_ledger_configs();
            for upstream_idx in upstream_clone {
                let existing = existing_configs
                    .iter()
                    .find(|(idx, _)| *idx == upstream_idx)
                    .map(|(_, w)| *w)
                    .unwrap_or(0);
                let resolved = existing.max(desired);
                if resolved != existing {
                    if let Err(e) = npu.configure_fire_ledger_window(upstream_idx, resolved) {
                        tracing::warn!(
                            target: "plasticity",
                            "[PLASTICITY] Failed to configure FireLedger window for upstream {} (requested={}): {}",
                            upstream_idx,
                            resolved,
                            e
                        );
                    }
                }
            }

            let existing_episodic = npu.get_all_episodic_memory_fire_ledger_configs();
            let existing_mem = existing_episodic
                .iter()
                .find(|(idx, _)| *idx == area_idx)
                .map(|(_, w)| *w)
                .unwrap_or(0);
            let resolved_mem = existing_mem.max(desired);
            if resolved_mem != existing_mem {
                if let Err(e) =
                    npu.configure_episodic_memory_fire_ledger_window(area_idx, resolved_mem)
                {
                    tracing::warn!(
                        target: "plasticity",
                        "[PLASTICITY] Failed to configure episodic memory FireLedger for area {} (requested={}): {}",
                        area_idx,
                        resolved_mem,
                        e
                    );
                }
            }

            // Enable MP archival on upstream areas for MP learning and change encoding
            if mp_mode.requires_mp_archival() {
                let upstream_for_mp = areas
                    .get(&area_idx)
                    .map(|c| c.upstream_areas.clone())
                    .unwrap_or_default();
                for upstream_idx in upstream_for_mp {
                    if let Err(e) = npu.enable_fire_ledger_mp_archival(upstream_idx) {
                        tracing::warn!(
                            target: "plasticity",
                            "[PLASTICITY] Failed to enable MP archival for upstream {} (memory area {}): {}",
                            upstream_idx,
                            area_idx,
                            e
                        );
                    }
                }
                tracing::info!(
                    target: "plasticity",
                    "[PLASTICITY] MP mode {:?} for memory area {} - upstream MP archival active",
                    mp_mode,
                    area_idx
                );
            }
        } else {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] Failed to lock NPU for FireLedger configuration"
            );
        }

        // Initialize cache entry for this area
        memory_stats_cache::init_memory_area(&self.memory_stats_cache, &area_name);

        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Registered memory area: idx={} name={} depth={} upstream={}",
            area_idx,
            area_name,
            temporal_depth,
            upstream_len
        );

        true
    }

    /// Resolve the MP mode a memory area actually runs with.
    ///
    /// Change encoding needs two frames, so windows shallower than 2 run as
    /// `PatternOnly`. Invalid quantization returns `None` and the area is not
    /// registered.
    fn resolve_mp_mode(
        area_idx: u32,
        temporal_depth: u32,
        mp_mode: MemoryMpMode,
    ) -> Option<MemoryMpMode> {
        let Some(encoding) = mp_mode.change_encoding() else {
            return Some(mp_mode);
        };
        if let Err(e) = encoding.validate() {
            tracing::error!(
                target: "plasticity",
                "[PLASTICITY] Memory area {} not registered: {}",
                area_idx,
                e
            );
            return None;
        }
        if temporal_depth < 2 {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] Memory area {} change encoding disabled: temporal_depth={} (needs >= 2)",
                area_idx,
                temporal_depth
            );
            return Some(MemoryMpMode::PatternOnly);
        }
        Some(mp_mode)
    }

    /// MP mode a registered memory area runs with, after depth and validation checks.
    pub fn memory_area_mp_mode(&self, area_idx: u32) -> Option<MemoryMpMode> {
        self.memory_areas
            .lock()
            .unwrap()
            .get(&area_idx)
            .map(|cfg| cfg.mp_mode)
    }

    /// Attach or replace scan configuration for a registered kernel memory area.
    ///
    /// Re-registering the area via [`Self::register_memory_area`] keeps this
    /// config. Passing `None` clears scan for the area.
    pub fn configure_memory_scan(&self, area_idx: u32, scan: Option<MemoryScanConfig>) -> bool {
        let mut areas = self.memory_areas.lock().unwrap();
        let Some(cfg) = areas.get_mut(&area_idx) else {
            return false;
        };
        if let Some(ref scan_cfg) = scan {
            if let Ok(mut npu) = self.npu.lock() {
                let desired = cfg.temporal_depth as usize;
                let existing_configs = npu.get_all_fire_ledger_configs();
                for source in &scan_cfg.sources {
                    let existing = existing_configs
                        .iter()
                        .find(|(idx, _)| *idx == source.field_area_idx)
                        .map(|(_, w)| *w)
                        .unwrap_or(0);
                    let resolved = existing.max(desired);
                    if resolved != existing {
                        if let Err(e) =
                            npu.configure_fire_ledger_window(source.field_area_idx, resolved)
                        {
                            tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] Failed to configure FireLedger window for scan field {} (requested={}): {}",
                                source.field_area_idx,
                                resolved,
                                e
                            );
                        }
                    }
                }
                if let Some(reward) = &scan_cfg.reward {
                    for area_idx in [reward.feedback_area_idx, reward.learn_area_idx]
                        .into_iter()
                        .flatten()
                    {
                        let existing = existing_configs
                            .iter()
                            .find(|(idx, _)| *idx == area_idx)
                            .map(|(_, w)| *w)
                            .unwrap_or(0);
                        let resolved = existing.max(desired);
                        if resolved != existing {
                            if let Err(e) = npu.configure_fire_ledger_window(area_idx, resolved) {
                                tracing::warn!(
                                    target: "plasticity",
                                    "[PLASTICITY] Failed to configure FireLedger window for classifier reward area {} (requested={}): {}",
                                    area_idx,
                                    resolved,
                                    e
                                );
                            }
                        }
                    }
                    if reward.feedback_layout == AnswerFeedbackLayout::OutputColumn {
                        if let Some(feedback_area_idx) = reward.feedback_area_idx {
                            if let Err(e) = npu.enable_fire_ledger_mp_archival(feedback_area_idx) {
                                tracing::warn!(
                                    target: "plasticity",
                                    "[PLASTICITY] Failed to enable MP archival for classifier answer area {}: {}",
                                    feedback_area_idx,
                                    e
                                );
                            }
                        }
                    }
                }
                if let Some(mask) = &scan_cfg.scanner_mask {
                    let existing = existing_configs
                        .iter()
                        .find(|(idx, _)| *idx == mask.mask_area_idx)
                        .map(|(_, w)| *w)
                        .unwrap_or(0);
                    let resolved = existing.max(desired);
                    if resolved != existing {
                        if let Err(e) =
                            npu.configure_fire_ledger_window(mask.mask_area_idx, resolved)
                        {
                            tracing::warn!(
                                target: "plasticity",
                                "[PLASTICITY] Failed to configure FireLedger window for scan mask {} (requested={}): {}",
                                mask.mask_area_idx,
                                resolved,
                                e
                            );
                        }
                    }
                    if let Err(e) = npu.enable_fire_ledger_mp_archival(mask.mask_area_idx) {
                        tracing::warn!(
                            target: "plasticity",
                            "[PLASTICITY] Failed to enable MP archival for scan mask {}: {}",
                            mask.mask_area_idx,
                            e
                        );
                    }
                }
            }
        }
        cfg.scan = scan;
        true
    }

    /// Clear cortical-index keyed registrations before a connectome rebuild.
    ///
    /// Memory neurons are restored separately from the snapshot; this only
    /// removes runtime registrations and queued commands that refer to the
    /// previous connectome's numeric cortical indexes.
    pub fn clear_memory_area_registrations(&self) {
        self.capture.lock().unwrap().clear();
        self.memory_areas.lock().unwrap().clear();
        self.memory_lifecycle_configs.lock().unwrap().clear();
        self.memory_area_names.lock().unwrap().clear();
        self.memory_neuron_array
            .lock()
            .unwrap()
            .clear_all_area_policies();
        self.pattern_detector.detectors.lock().unwrap().clear();
        self.command_queue.lock().unwrap().clear();
    }

    /// Discard every memory neuron along with all cortical-index keyed registrations.
    ///
    /// Genome load renumbers every non-core cortical index, so memory neurons carried
    /// over from the previous brain keep indexes that now resolve to unrelated cortical
    /// areas. Those rows are unusable at runtime and poison exported connectomes, so the
    /// entire memory state is dropped before the new genome is built.
    ///
    /// Returns the number of memory neurons discarded.
    pub fn reset_all_memory_state(&self) -> usize {
        let area_names = self.memory_area_names.lock().unwrap().clone();
        let mut attributed_per_area: Vec<(String, usize)> = Vec::with_capacity(area_names.len());
        let discarded = {
            let mut array = self.memory_neuron_array.lock().unwrap();
            for (area_idx, area_name) in area_names.iter() {
                let active = array.get_active_neurons_by_area(*area_idx).len();
                if active > 0 {
                    attributed_per_area.push((area_name.clone(), active));
                }
            }
            let discarded = array.get_stats().active_neurons;
            array.reset();
            Self::publish_pool_counters(&array, &self.pool_counters);
            discarded
        };

        let mut attributed = 0usize;
        for (area_name, active) in attributed_per_area {
            attributed += active;
            for _ in 0..active {
                memory_stats_cache::on_neuron_deleted(&self.memory_stats_cache, &area_name);
            }
        }
        if discarded > attributed {
            tracing::warn!(
                target: "plasticity",
                "[PLASTICITY] Discarded {} memory neuron(s) whose cortical index is no longer registered; per-area stats could not be attributed",
                discarded - attributed
            );
        }

        self.clear_memory_area_registrations();
        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Memory state reset for new genome: {} memory neuron(s) discarded",
            discarded
        );
        discarded
    }

    /// Stop pattern detection for one cortical index and delete its memory neurons.
    ///
    /// Deleting a cortical area removes it from the connectome index map. A
    /// registration left behind keeps detecting patterns and queues injections
    /// the burst loop cannot apply, because that index no longer has an id.
    pub fn unregister_memory_area(&self, area_idx: u32) {
        let was_registered = self.memory_areas.lock().unwrap().contains_key(&area_idx);
        if !was_registered {
            return;
        }
        self.reset_memory_neurons_in_area(area_idx);
        self.memory_areas.lock().unwrap().remove(&area_idx);
        self.memory_lifecycle_configs
            .lock()
            .unwrap()
            .remove(&area_idx);
        self.memory_neuron_array
            .lock()
            .unwrap()
            .clear_area_eviction(area_idx);
        // Lifecycle totals belong to the area instance. A later area with the same name
        // (cortical IDs derive from names) must start its `created_total` at zero.
        if let Some(area_name) = self.memory_area_names.lock().unwrap().remove(&area_idx) {
            memory_stats_cache::remove_memory_area(&self.memory_stats_cache, &area_name);
        }
        self.pattern_detector
            .detectors
            .lock()
            .unwrap()
            .remove(&area_idx);
        self.command_queue
            .lock()
            .unwrap()
            .retain(|command| !command_targets_area(command, area_idx));
        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Unregistered memory area idx={}",
            area_idx
        );
    }

    /// Return sorted registered memory-area indexes for diagnostics and verification.
    pub fn registered_memory_area_indexes(&self) -> Vec<u32> {
        let mut indexes: Vec<u32> = self.memory_areas.lock().unwrap().keys().copied().collect();
        indexes.sort_unstable();
        indexes
    }

    /// Normalize lifecycle values for runtime safety.
    ///
    /// Zero values can leak in from legacy or partially populated memory-area payloads.
    /// In those cases, fall back to the active plasticity config defaults so ST/LT
    /// lifecycle remains deterministic and visible.
    fn sanitize_lifecycle_config(
        &self,
        mut config: MemoryNeuronLifecycleConfig,
    ) -> MemoryNeuronLifecycleConfig {
        let defaults = self.config.memory_lifecycle_config;
        if config.initial_lifespan == 0 {
            config.initial_lifespan = defaults.initial_lifespan;
        }
        if config.lifespan_growth_rate <= 0.0 {
            config.lifespan_growth_rate = defaults.lifespan_growth_rate;
        }
        if config.longterm_threshold == 0 {
            config.longterm_threshold = defaults.longterm_threshold;
        }
        if config.max_reactivations == 0 {
            config.max_reactivations = defaults.max_reactivations;
        }
        config
    }

    /// Dequeue plasticity commands
    pub fn dequeue_commands(&self, max_count: usize) -> Vec<PlasticityCommand> {
        let mut queue = self.command_queue.lock().unwrap();
        let count = queue.len().min(max_count);
        queue.drain(..count).collect()
    }

    /// Return number of pending commands in the plasticity queue.
    pub fn pending_command_count(&self) -> usize {
        self.command_queue.lock().unwrap().len()
    }

    /// Return configured per-burst command processing budget.
    pub fn max_ops_per_burst(&self) -> usize {
        self.config.max_ops_per_burst
    }

    /// Get statistics
    pub fn get_stats(&self) -> PlasticityStats {
        self.stats.lock().unwrap().clone()
    }

    /// Drain all pending commands from the queue
    /// This should be called after each burst to process plasticity commands
    pub fn drain_commands(&self) -> Vec<PlasticityCommand> {
        let mut queue = self.command_queue.lock().unwrap();
        let drained = queue.drain(..).collect::<Vec<_>>();
        if !drained.is_empty() {
            tracing::debug!(
                target: "plasticity",
                "[PLASTICITY-SVC] Drained {} command(s) for execution",
                drained.len()
            );
            for command in &drained {
                match command {
                    PlasticityCommand::RegisterMemoryNeuron {
                        neuron_id,
                        area_idx,
                        ..
                    } => {
                        tracing::debug!(
                            target: "plasticity",
                            "[PLASTICITY-SVC] RegisterMemoryNeuron area={} neuron_id={}",
                            area_idx,
                            neuron_id
                        );
                    }
                    PlasticityCommand::MemoryNeuronConvertedToLtm {
                        neuron_id,
                        area_idx,
                        ..
                    } => {
                        tracing::info!(
                            target: "plasticity",
                            "[PLASTICITY-SVC] MemoryNeuronConvertedToLtm area={} neuron_id={}",
                            area_idx,
                            neuron_id
                        );
                    }
                    PlasticityCommand::InjectMemoryNeuronToFCL {
                        neuron_id,
                        area_idx,
                        is_reactivation,
                        replay_frames,
                        ..
                    } => {
                        tracing::debug!(
                            target: "plasticity",
                            "[PLASTICITY-SVC] InjectMemoryNeuronToFCL area={} neuron_id={} reactivation={} replay_frames={}",
                            area_idx,
                            neuron_id,
                            is_reactivation,
                            replay_frames.len()
                        );
                    }
                    PlasticityCommand::UpdateWeightsDelta { .. } => {}
                    PlasticityCommand::UpdateStateCounters { .. } => {}
                    PlasticityCommand::ResetMemoryNeuronsInArea { cortical_idx } => {
                        tracing::debug!(
                            target: "plasticity",
                            "[PLASTICITY-SVC] ResetMemoryNeuronsInArea cortical_idx={}",
                            cortical_idx
                        );
                    }
                    PlasticityCommand::MemoryNeuronRemoved {
                        neuron_id,
                        area_idx,
                        reason,
                    } => {
                        tracing::debug!(
                            target: "plasticity",
                            "[PLASTICITY-SVC] MemoryNeuronRemoved area={} neuron_id={} reason={:?}",
                            area_idx,
                            neuron_id,
                            reason
                        );
                    }
                }
            }
        }
        drained
    }

    /// Run one plasticity pass for `timestep` on the calling thread and return when it is done.
    ///
    /// Test only: it lets a deterministic test drive the service burst by burst. Never combine
    /// it with [`Self::start`]: the background thread and this call would both consume the same
    /// burst state.
    #[doc(hidden)]
    pub fn run_burst_sync(&self, timestep: u64) {
        Self::compute_plasticity(
            timestep,
            &self.npu,
            &self.memory_neuron_array,
            &self.memory_areas,
            &self.memory_lifecycle_configs,
            &self.memory_area_names,
            &self.pattern_detector,
            &self.command_queue,
            &self.stats,
            &self.config,
            &self.memory_stats_cache,
            &self.mp_window_warn_limiter,
            &self.creation_failure_warn_limiter,
            &self.pool_counters,
            &self.capture,
        );
    }

    /// Recording summary of one memory area: sessions, pieces, episode links and boosts since
    /// the service started. `None` for an area that never recorded.
    pub fn capture_area_info(&self, area_idx: u32) -> Option<CaptureAreaInfo> {
        self.capture.lock().unwrap().info(area_idx)
    }

    /// Drop recording state that names removed neurons.
    fn forget_captured(&self, removed: &[RemovedMemoryNeuron]) {
        if removed.is_empty() {
            return;
        }
        let ids: HashSet<u32> = removed.iter().map(|r| r.neuron_id).collect();
        let gone = {
            let mut recording = self.capture.lock().unwrap();
            let gone = recording.take_removed_episodes(&ids);
            recording.forget_neurons(&ids);
            gone
        };
        if !gone.is_empty() {
            self.npu
                .lock()
                .unwrap()
                .set_episode_members(Vec::new(), &gone);
        }
    }

    pub fn enqueue_commands_for_test(&self, commands: Vec<PlasticityCommand>) {
        let mut queue = self.command_queue.lock().unwrap();
        queue.extend(commands);
    }

    /// Get memory neuron array reference
    pub fn get_memory_neuron_array(&self) -> Arc<Mutex<MemoryNeuronArray>> {
        Arc::clone(&self.memory_neuron_array)
    }

    /// Active long-term memory neurons only (STM is excluded).
    pub fn export_long_term_memory_neurons(&self) -> Vec<MemoryNeuronDetail> {
        self.memory_neuron_array
            .lock()
            .unwrap()
            .export_long_term_memory_neurons()
    }

    /// Replace in-memory STM/LTM state with restored long-term memory neurons.
    pub fn restore_long_term_memory_neurons(
        &self,
        neurons: &[MemoryNeuronDetail],
    ) -> Result<usize, String> {
        let (restored, episodes) = {
            let mut array = self.memory_neuron_array.lock().unwrap();
            let restored = array.restore_long_term_memory_neurons(neurons);
            Self::publish_pool_counters(&array, &self.pool_counters);
            (restored, array.episode_lists())
        };
        // The NPU's episode table is derived: rebuilt from the restored lists (the NPU lock is
        // taken after the array lock is released, as everywhere else).
        {
            let mut recording = self.capture.lock().unwrap();
            for (_, id, _) in &episodes {
                recording.track_episode(*id);
            }
        }
        let table: Vec<(u32, Vec<u32>)> = episodes
            .into_iter()
            .map(|(_, id, members)| (id, members))
            .collect();
        if !table.is_empty() {
            self.npu.lock().unwrap().set_episode_members(table, &[]);
        }
        restored
    }

    /// Remove the area's memory neurons that no longer fit a new pattern shape.
    ///
    /// Acts only when `new_shape` differs from the registered one in temporal depth, episodic
    /// upstream set or MP encoding mode; cap, eviction and lifespan changes keep every neuron.
    /// Call before re-registering the area. Removal goes through the same path as expiry and
    /// eviction (NPU state, queued commands, `MemoryNeuronRemoved` notices, stats cache), and
    /// the cached pattern detector is dropped because it holds the old depth.
    pub fn purge_neurons_outside_shape(
        &self,
        area_idx: u32,
        new_shape: &crate::memory_shape::MemoryAreaShape,
    ) -> MemoryShapePurge {
        use crate::memory_shape::{MemoryAreaShape, ReplayFrameShape};

        let old_shape = {
            let areas = self.memory_areas.lock().unwrap();
            areas.get(&area_idx).map(|cfg| {
                MemoryAreaShape::new(cfg.temporal_depth, cfg.upstream_areas.clone(), cfg.mp_mode)
            })
        };
        let Some(old_shape) = old_shape else {
            return MemoryShapePurge::default();
        };
        if !old_shape.pattern_shape_differs(new_shape) {
            return MemoryShapePurge::default();
        }

        let neuron_ids = {
            let array = self.memory_neuron_array.lock().unwrap();
            array.get_active_neurons_by_area(area_idx)
        };
        let mut doomed: Vec<u32> = Vec::new();
        let mut reasons: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        {
            let npu = self.npu.lock().unwrap();
            for neuron_id in neuron_ids {
                let Some(frames) = npu.get_memory_replay_frames(neuron_id) else {
                    continue;
                };
                let shapes: Vec<ReplayFrameShape> = frames
                    .iter()
                    .map(|f| ReplayFrameShape {
                        offset: f.offset,
                        upstream_area_idx: f.upstream_area_idx,
                        has_membrane_potentials: f.membrane_potentials.is_some(),
                    })
                    .collect();
                if let Some(mismatch) = new_shape.mismatch(&shapes) {
                    *reasons.entry(mismatch.key().to_string()).or_default() += 1;
                    doomed.push(neuron_id);
                }
            }
        }

        // The detector caches the old depth, so it is dropped whether or not neurons go.
        self.pattern_detector.forget_area(area_idx);
        if doomed.is_empty() {
            return MemoryShapePurge::default();
        }

        let (removed, long_term) = {
            let mut array = self.memory_neuron_array.lock().unwrap();
            array.remove_neurons_by_id(&doomed, MemoryNeuronRemovalReason::ShapeChanged);
            let removed = array.drain_removed_neurons();
            Self::count_removed_in_stats_cache(
                &removed,
                &self.memory_area_names,
                &self.memory_stats_cache,
            );
            Self::update_memory_utilization_in_state_manager(&array, &self.config);
            Self::publish_pool_counters(&array, &self.pool_counters);
            let long_term = removed
                .iter()
                .filter(|r| r.reason == MemoryNeuronRemovalReason::ShapeChanged && r.was_longterm)
                .count();
            (removed, long_term)
        };
        self.forget_captured(&removed);
        let commands = Self::remove_from_npu(&self.npu, &self.command_queue, &removed);
        if !commands.is_empty() {
            self.command_queue.lock().unwrap().extend(commands);
        }
        let shape_removed = removed
            .iter()
            .filter(|r| r.reason == MemoryNeuronRemovalReason::ShapeChanged)
            .count();
        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Area {} pattern shape changed: removed {} memory neurons ({} long-term) {:?}",
            area_idx,
            shape_removed,
            long_term,
            reasons
        );
        MemoryShapePurge {
            removed: shape_removed,
            removed_long_term: long_term,
            reasons,
        }
    }

    /// Delete the given memory neurons of one area, and only those.
    ///
    /// Every id must be an active memory neuron of `area_idx`; otherwise nothing is removed
    /// and the error names the ids that are not. Removal reuses the expiry/shape-purge chain:
    /// stats cache, NPU footprint (synapses, replay frames, ledger ids, pending state),
    /// queued commands and `MemoryNeuronRemoved` notices. Other neurons of the area keep their
    /// activation records. Returns the number of neurons removed.
    pub fn delete_memory_neurons_by_id(
        &self,
        area_idx: u32,
        neuron_ids: &[u32],
    ) -> Result<usize, String> {
        let mut ids: Vec<u32> = neuron_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(0);
        }
        let (removed, requested) = {
            let mut array = self.memory_neuron_array.lock().unwrap();
            let foreign: Vec<u32> = ids
                .iter()
                .copied()
                .filter(|&id| array.active_neuron_area_idx(id) != Some(area_idx))
                .collect();
            if !foreign.is_empty() {
                return Err(format!(
                    "neuron ids not active memory neurons of area {}: {:?}",
                    area_idx, foreign
                ));
            }
            array.remove_neurons_by_id(&ids, MemoryNeuronRemovalReason::Requested);
            let removed = array.drain_removed_neurons();
            Self::count_removed_in_stats_cache(
                &removed,
                &self.memory_area_names,
                &self.memory_stats_cache,
            );
            Self::update_memory_utilization_in_state_manager(&array, &self.config);
            Self::publish_pool_counters(&array, &self.pool_counters);
            let requested = removed
                .iter()
                .filter(|r| r.reason == MemoryNeuronRemovalReason::Requested)
                .count();
            (removed, requested)
        };
        self.forget_captured(&removed);
        let commands = Self::remove_from_npu(&self.npu, &self.command_queue, &removed);
        if !commands.is_empty() {
            self.command_queue.lock().unwrap().extend(commands);
        }
        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Deleted {} requested memory neurons from area {}",
            requested,
            area_idx
        );
        Ok(requested)
    }

    /// Reset (delete) all memory neurons and their synapses in a cortical area.
    ///
    /// Also drops the records that would let those synapses come back: propagation
    /// mappings for the memory neuron ids, STDP and episodic fire history for the
    /// area, staged injections, and queued plasticity commands. Incoming and
    /// outgoing associative edges are included.
    ///
    /// Returns the number of memory neurons deleted. Interconnect and other
    /// non-memory areas are left untouched: cortical reset clears their runtime
    /// state separately, and deleting their synapses holds the NPU lock in the
    /// opposite order from the burst loop.
    pub fn reset_memory_neurons_in_area(&self, cortical_idx: u32) -> usize {
        let registered_memory = self
            .memory_areas
            .lock()
            .unwrap()
            .contains_key(&cortical_idx);
        let area_name = self
            .memory_area_names
            .lock()
            .unwrap()
            .get(&cortical_idx)
            .cloned();

        // Snapshot ids, then release the memory array before taking the NPU lock.
        // The burst loop holds the NPU and then locks this array from the STDP
        // predicate. Holding the array while waiting for the NPU deadlocks that loop.
        let memory_neuron_ids = {
            let array = self.memory_neuron_array.lock().unwrap();
            array.get_active_neurons_by_area(cortical_idx)
        };
        if !registered_memory && memory_neuron_ids.is_empty() {
            return 0;
        }

        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Resetting {} memory neurons in cortical area {}",
            memory_neuron_ids.len(),
            cortical_idx
        );

        // Delete associative and ordinary synapses on these memory neurons, on any
        // memory ids still mapped into the area, and on storage neurons that live
        // in the same cortical area (LTM bridge twins).
        {
            let mut npu_lock = self.npu.lock().unwrap();
            let mut synapse_endpoints = memory_neuron_ids.clone();
            let mut seen: AHashSet<u32> = synapse_endpoints.iter().copied().collect();
            for neuron_id in npu_lock.get_neurons_in_cortical_area(cortical_idx) {
                if seen.insert(neuron_id) {
                    synapse_endpoints.push(neuron_id);
                }
            }
            for neuron_id in npu_lock.dynamic_memory_neuron_ids_in_area(cortical_idx) {
                if seen.insert(neuron_id) {
                    synapse_endpoints.push(neuron_id);
                }
            }
            if !synapse_endpoints.is_empty() {
                let scrub_ids: AHashSet<u32> = synapse_endpoints.iter().copied().collect();
                npu_lock.scrub_synaptic_arrival_schedule_for_neuron_targets(&scrub_ids);
                npu_lock.remove_synapses_touching_neuron_ids(&synapse_endpoints);
            }
            let memory_ids: Vec<u32> = synapse_endpoints
                .iter()
                .copied()
                .filter(|neuron_id| *neuron_id >= crate::neuron_id_manager::MEMORY_NEURON_ID_START)
                .collect();
            if !memory_ids.is_empty() {
                npu_lock.clear_memory_replay_frames(&memory_ids);
            }
            // Fire history has to go in the same lock as synapse deletion. The next
            // burst's associative STDP reads this window and would otherwise recreate
            // incoming and outgoing synapses onto the ids we just removed.
            npu_lock.clear_memory_area_activation_records(cortical_idx, &synapse_endpoints);
            npu_lock.forget_dynamic_memory_neuron_mappings(cortical_idx);
        }
        self.pattern_detector.forget_area(cortical_idx);
        self.command_queue
            .lock()
            .unwrap()
            .retain(|command| !command_targets_area(command, cortical_idx));

        // Delete the memory neurons themselves so the next pattern allocates a new one.
        let reset_count = {
            let mut array = self.memory_neuron_array.lock().unwrap();
            array.reset_cortical_area(cortical_idx)
        };

        if reset_count > 0 {
            if let Some(area_name) = area_name {
                for _ in 0..reset_count {
                    memory_stats_cache::on_neuron_deleted(&self.memory_stats_cache, &area_name);
                }
            }
            let array = self.memory_neuron_array.lock().unwrap();
            Self::update_memory_utilization_in_state_manager(&array, &self.config);
            Self::publish_pool_counters(&array, &self.pool_counters);
        }

        tracing::info!(
            target: "plasticity",
            "[PLASTICITY] Reset complete: deleted {} memory neurons and their synapses from area {}",
            reset_count,
            cortical_idx
        );

        reset_count
    }

    /// ST/LTM counts and pattern-detector cache size for a memory cortical area index.
    pub fn memory_cortical_area_runtime_info(
        &self,
        cortical_idx: u32,
    ) -> MemoryCorticalAreaRuntimeInfo {
        let effective_mp_mode = self
            .memory_area_mp_mode(cortical_idx)
            .map(|mode| mode.as_str().to_string());
        let (evicted_total, creation_failed_total, formation_suppressed_total, reactivated_total) =
            self.memory_area_names
                .lock()
                .unwrap()
                .get(&cortical_idx)
                .and_then(|name| memory_stats_cache::get_area_stats(&self.memory_stats_cache, name))
                .map(|stats| {
                    (
                        stats.evicted_total,
                        stats.creation_failed_total,
                        stats.formation_suppressed_total,
                        stats.reactivated_total,
                    )
                })
                .unwrap_or((0, 0, 0, 0));
        // The NPU owns the recording state and the blocked-replay counts; it is read before the
        // array lock is taken (NPU-then-array order).
        let (recording, (blocked_lockout, blocked_recording)) = {
            let npu = self.npu.lock().unwrap();
            (
                npu.memory_capture_recording(cortical_idx),
                npu.memory_replay_blocked_counts_for_area(cortical_idx),
            )
        };
        let array = self.memory_neuron_array.lock().unwrap();
        let upstream_pattern_cache_size = self
            .pattern_detector
            .cached_pattern_count_for_area(cortical_idx);
        MemoryCorticalAreaRuntimeInfo {
            episode_neuron_count: array.episode_count_in_area(cortical_idx),
            recording,
            replay_blocked_by_lockout: blocked_lockout,
            replay_blocked_by_recording: blocked_recording,
            short_term_neuron_count: array.count_short_term_in_area(cortical_idx),
            long_term_neuron_count: array.count_long_term_in_area(cortical_idx),
            upstream_pattern_cache_size,
            effective_mp_mode,
            evicted_total,
            creation_failed_total,
            formation_suppressed_total,
            reactivated_total,
            memory_pool: MemoryPoolSnapshot {
                pool_capacity: array.pool_capacity(),
                pool_in_use: array.pool_in_use(),
                pool_ltm: array.pool_ltm(),
            },
        }
    }

    /// Lookup plasticity-layer detail for a memory neuron id.
    pub fn memory_neuron_detail(&self, neuron_id: u32) -> Option<MemoryNeuronDetail> {
        let array = self.memory_neuron_array.lock().unwrap();
        array.get_memory_neuron_detail(neuron_id)
    }

    /// True when the id is an active memory neuron (no allocation).
    pub fn is_active_memory_neuron(&self, neuron_id: u32) -> bool {
        let array = self.memory_neuron_array.lock().unwrap();
        array.is_active_memory_neuron(neuron_id)
    }

    /// Update memory neuron utilization in state manager
    ///
    /// Calculates memory neuron utilization percentage and updates the state manager.
    /// This should be called after memory neuron creation/deletion operations.
    ///
    /// # Arguments
    ///
    /// * `array` - Reference to the memory neuron array
    /// * `config` - Plasticity configuration containing memory array capacity
    #[cfg(feature = "std")]
    fn update_memory_utilization_in_state_manager(
        array: &MemoryNeuronArray,
        config: &PlasticityConfig,
    ) {
        let stats = array.get_stats();
        let memory_neuron_count = stats.active_neurons;
        let memory_neuron_capacity = config.memory_array_capacity;

        let memory_neuron_util = if memory_neuron_capacity > 0 {
            ((memory_neuron_count as f64 / memory_neuron_capacity as f64) * 100.0).round() as u8
        } else {
            0
        };

        // Update state manager with memory neuron utilization
        // Note: ConnectomeManager will read this value when it recalculates fatigue index
        // (triggered by neuron/synapse operations, not directly from here to avoid circular dependency)
        #[cfg(feature = "feagi-state-manager")]
        {
            use feagi_state_manager::StateManager;
            if let Some(state_manager) = StateManager::instance().try_write() {
                state_manager
                    .get_core_state()
                    .set_memory_neuron_util(memory_neuron_util);
            }
        }

        tracing::trace!(
            target: "plasticity",
            "[FATIGUE] Memory neuron utilization: {}% ({}/{} active)",
            memory_neuron_util, memory_neuron_count, memory_neuron_capacity
        );
    }
}

// BatchPatternDetector Clone is implemented in pattern_detector.rs

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_neuron_array::LtmEviction;
    use crate::memory_stats_cache::create_memory_stats_cache;
    use feagi_npu_burst_engine::backend::CPUBackend;
    use feagi_npu_burst_engine::DynamicNPU;
    use feagi_npu_burst_engine::TracingMutex;
    use feagi_npu_runtime::StdRuntime;
    use std::sync::Arc;

    fn bind_classifier_reward_drivers(npu: &DynamicNPU, pain_idx: u32, pleasure_idx: u32) {
        use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
        use feagi_structures::genomic::ModulatorKind;
        npu.set_modulator_bindings(vec![
            ModulatorBinding {
                instance_id: "classifier_pain".to_string(),
                kind: ModulatorKind::Reward,
                magnitude_percent: -100.0,
                graded: false,
                full_scale_potential: 0.0,
                driver_cortical_idx: pain_idx,

                recency_window_bursts: None,
            },
            ModulatorBinding {
                instance_id: "classifier_pleasure".to_string(),
                kind: ModulatorKind::Reward,
                magnitude_percent: 100.0,
                graded: false,
                full_scale_potential: 0.0,
                driver_cortical_idx: pleasure_idx,

                recency_window_bursts: None,
            },
        ]);
    }

    #[test]
    fn silent_upstream_does_not_keep_a_stale_ledger_pattern() {
        let stale_ledger = [11_u32, 12, 13];
        let live_fires: &[u32] = &[];
        let bitmap = PlasticityService::pattern_bitmap_for_frame(stale_ledger, Some(live_fires));
        assert!(
            bitmap.is_empty(),
            "a quiet upstream burst must not hash the leftover ledger pattern"
        );

        let still_firing = PlasticityService::pattern_bitmap_for_frame([87], Some(&[87]));
        assert_eq!(still_firing, HashSet::from([87]));

        let late_reader = PlasticityService::pattern_bitmap_for_frame(stale_ledger, None);
        assert_eq!(late_reader, HashSet::from([11, 12, 13]));
    }

    #[test]
    fn test_plasticity_service_creation() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);

        let stats = service.get_stats();
        assert_eq!(stats.memory_neurons_created, 0);
    }

    #[test]
    fn test_mp_unavailable_warn_period_default_is_configured() {
        let config = PlasticityConfig::default();
        assert_eq!(
            config.mp_unavailable_warn_period_bursts,
            DEFAULT_MP_UNAVAILABLE_WARN_PERIOD_BURSTS
        );
        assert!(config.mp_unavailable_warn_period_bursts > 0);
    }

    #[test]
    fn test_register_memory_area() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);

        let result = service.register_memory_area(
            100,
            "mem_00".to_string(),
            3,
            vec![1, 2],
            None,
            MemoryMpMode::PatternOnly,
        );
        assert!(result);

        let areas = service.memory_areas.lock().unwrap();
        assert!(areas.contains_key(&100));
    }

    #[test]
    fn clear_memory_area_registrations_removes_stale_indexes_only() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-registration-reset-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);
        service.register_memory_area(
            16,
            "stale-memory".to_string(),
            1,
            vec![9],
            None,
            MemoryMpMode::PatternOnly,
        );
        service.pattern_detector.get_detector(16, 1);
        service.enqueue_commands_for_test(vec![PlasticityCommand::ResetMemoryNeuronsInArea {
            cortical_idx: 16,
        }]);

        service.clear_memory_area_registrations();

        assert!(service.memory_areas.lock().unwrap().is_empty());
        assert!(service.memory_lifecycle_configs.lock().unwrap().is_empty());
        assert!(service.memory_area_names.lock().unwrap().is_empty());
        assert!(service
            .pattern_detector
            .detectors
            .lock()
            .unwrap()
            .is_empty());
        assert!(service.command_queue.lock().unwrap().is_empty());
    }

    #[test]
    fn recreated_memory_area_starts_lifecycle_totals_at_zero() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-recreate-area-test-npu",
        ));
        let service = PlasticityService::new(config, cache.clone(), npu);
        service.register_memory_area(
            23,
            "mem_balance".to_string(),
            1,
            vec![16],
            None,
            MemoryMpMode::PatternOnly,
        );
        for _ in 0..5 {
            memory_stats_cache::on_neuron_created(&cache, "mem_balance");
        }
        assert_eq!(cache.read().get("mem_balance").unwrap().created_total, 5);

        service.unregister_memory_area(23);
        assert!(
            cache.read().get("mem_balance").is_none(),
            "deleting the area must drop its lifecycle stats"
        );

        service.register_memory_area(
            24,
            "mem_balance".to_string(),
            1,
            vec![16],
            None,
            MemoryMpMode::PatternOnly,
        );
        let stats = cache.read().get("mem_balance").cloned().unwrap();
        assert_eq!(stats.created_total, 0);
        assert_eq!(stats.neuron_count, 0);
    }

    #[test]
    fn unregister_memory_area_stops_that_index_only() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-unregister-area-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);
        service.register_memory_area(
            23,
            "deleted-memory".to_string(),
            1,
            vec![16],
            None,
            MemoryMpMode::PatternOnly,
        );
        service.register_memory_area(
            35,
            "live-memory".to_string(),
            1,
            vec![16],
            None,
            MemoryMpMode::PatternOnly,
        );
        service.pattern_detector.get_detector(23, 1);
        {
            let mut array = service.memory_neuron_array.lock().unwrap();
            let lifecycle = MemoryNeuronLifecycleConfig::default();
            array
                .create_memory_neuron(41, 23, 0, &lifecycle)
                .expect("memory neuron in the deleted area");
            array
                .create_memory_neuron(42, 35, 0, &lifecycle)
                .expect("memory neuron in the live area");
        }
        service.enqueue_commands_for_test(vec![PlasticityCommand::InjectMemoryNeuronToFCL {
            neuron_id: 41,
            area_idx: 23,
            membrane_potential: 1.5,
            pattern_hash: 7,
            is_reactivation: false,
            replay_frames: Vec::new(),
        }]);

        service.unregister_memory_area(23);

        let indexes = service.registered_memory_area_indexes();
        assert_eq!(indexes, vec![35]);
        assert!(service
            .pattern_detector
            .detectors
            .lock()
            .unwrap()
            .get(&23)
            .is_none());
        assert!(service.command_queue.lock().unwrap().is_empty());
        let array = service.memory_neuron_array.lock().unwrap();
        assert!(array.get_active_neurons_by_area(23).is_empty());
        assert_eq!(array.get_active_neurons_by_area(35).len(), 1);
    }

    #[test]
    fn reset_all_memory_state_discards_neurons_and_registrations() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-memory-state-reset-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);
        service.register_memory_area(
            8,
            "mem_reset".to_string(),
            1,
            vec![7],
            None,
            MemoryMpMode::PatternOnly,
        );
        {
            let mut array = service.memory_neuron_array.lock().unwrap();
            let lifecycle = MemoryNeuronLifecycleConfig::default();
            array
                .create_memory_neuron(11, 8, 0, &lifecycle)
                .expect("registered-area memory neuron");
            // A neuron whose cortical index belongs to the previous genome's index map.
            array
                .create_memory_neuron(22, 99, 0, &lifecycle)
                .expect("stale-area memory neuron");
            assert_eq!(array.get_stats().active_neurons, 2);
        }

        let discarded = service.reset_all_memory_state();

        assert_eq!(discarded, 2);
        assert_eq!(
            service
                .memory_neuron_array
                .lock()
                .unwrap()
                .get_stats()
                .active_neurons,
            0
        );
        assert!(service.export_long_term_memory_neurons().is_empty());
        assert!(service.memory_areas.lock().unwrap().is_empty());
        assert!(service.memory_area_names.lock().unwrap().is_empty());
        assert_eq!(
            memory_stats_cache::get_area_stats(&service.memory_stats_cache, "mem_reset")
                .expect("registered area keeps a stats entry")
                .neuron_count,
            0,
            "per-area neuron count must be settled for registered areas"
        );
    }

    #[test]
    fn test_ltm_conversion_preserves_active_memory_neuron_count() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(config, cache, npu);
        service.register_memory_area(
            100,
            "mem_ltm_test".to_string(),
            1,
            vec![1],
            None,
            MemoryMpMode::PatternOnly,
        );

        {
            let mut array = service.memory_neuron_array.lock().unwrap();
            let lifecycle = MemoryNeuronLifecycleConfig {
                longterm_threshold: 2,
                initial_lifespan: 2,
                ..Default::default()
            };
            assert!(array.create_memory_neuron(1, 100, 0, &lifecycle).is_some());
            assert!(array.create_memory_neuron(2, 100, 0, &lifecycle).is_some());
            let converted = array.check_longterm_conversion(2);
            assert_eq!(converted.len(), 2);
        }

        let runtime = service.memory_cortical_area_runtime_info(100);
        assert_eq!(runtime.short_term_neuron_count, 0);
        assert_eq!(runtime.long_term_neuron_count, 2);
        assert_eq!(runtime.active_memory_neuron_count(), 2);
        assert_eq!(runtime.effective_mp_mode.as_deref(), Some("pattern_only"));
        assert_eq!(
            service
                .memory_cortical_area_runtime_info(999)
                .effective_mp_mode,
            None
        );
    }

    #[test]
    fn test_runtime_info_reports_change_mode_disabled_at_depth_one() {
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            npu,
        );
        let diff = MemoryMpMode::Change(MpChangeEncoding::Differential { quantization: 1.0 });
        assert!(service.register_memory_area(100, "d1".into(), 1, vec![1], None, diff));
        assert!(service.register_memory_area(101, "d2".into(), 2, vec![1], None, diff));
        let effective = |idx| {
            service
                .memory_cortical_area_runtime_info(idx)
                .effective_mp_mode
        };
        assert_eq!(effective(100).as_deref(), Some("pattern_only"));
        assert_eq!(effective(101).as_deref(), Some("mp_differential"));
    }

    #[test]
    fn test_reset_memory_neurons_syncs_stats_cache() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(config, cache.clone(), npu);
        let area_name = "mem_reset_test";
        service.register_memory_area(
            100,
            area_name.to_string(),
            1,
            vec![1],
            None,
            MemoryMpMode::PatternOnly,
        );

        memory_stats_cache::on_neuron_created(&cache, area_name);
        memory_stats_cache::on_neuron_created(&cache, area_name);
        memory_stats_cache::on_neuron_created(&cache, area_name);

        {
            let mut array = service.memory_neuron_array.lock().unwrap();
            let lifecycle = MemoryNeuronLifecycleConfig::default();
            for pattern in 1..=3 {
                assert!(array
                    .create_memory_neuron(pattern, 100, 0, &lifecycle)
                    .is_some());
            }
        }

        let memory_neuron_id = {
            let array = service.memory_neuron_array.lock().unwrap();
            array.get_active_neurons_by_area(100)[0]
        };
        {
            let mut npu = service.npu.lock().unwrap();
            npu.add_synapse(
                feagi_npu_neural::types::NeuronId(7),
                feagi_npu_neural::types::NeuronId(memory_neuron_id),
                feagi_npu_neural::types::SynapticWeight(900.0),
                feagi_npu_neural::types::SynapticPsp(500.0),
                feagi_npu_neural::types::SynapseType::Excitatory,
                feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                1,
            )
            .expect("associative synapse");
            npu.rebuild_synapse_index();
            assert_eq!(npu.get_incoming_synapses(memory_neuron_id).len(), 1);
        }

        service.enqueue_commands_for_test(vec![PlasticityCommand::InjectMemoryNeuronToFCL {
            neuron_id: memory_neuron_id,
            area_idx: 100,
            membrane_potential: 1.0,
            pattern_hash: 1,
            is_reactivation: true,
            replay_frames: Vec::new(),
        }]);

        let reset_count = service.reset_memory_neurons_in_area(100);
        assert_eq!(reset_count, 3);
        assert!(
            service
                .npu
                .lock()
                .unwrap()
                .get_incoming_synapses(memory_neuron_id)
                .is_empty(),
            "reset must delete associative synapses onto the memory neuron"
        );
        assert!(
            service.command_queue.lock().unwrap().is_empty(),
            "reset must drop queued injections for the memory area"
        );

        let runtime = service.memory_cortical_area_runtime_info(100);
        assert_eq!(runtime.active_memory_neuron_count(), 0);
        assert_eq!(
            memory_stats_cache::get_area_stats(&cache, area_name)
                .map(|s| s.neuron_count)
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn reset_deletes_incoming_and_outgoing_associative_synapses() {
        use feagi_structures::genomic::cortical_area::CorticalID;

        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 32, 64, 8).unwrap(),
            "plasticity-associative-reset-test-npu",
        ));
        let service = PlasticityService::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            Arc::clone(&npu),
        );
        let memory_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let downstream_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let memory_area = 100u32;
        let downstream_area = 8u32;
        service.register_memory_area(
            memory_area,
            memory_id.as_base_64(),
            1,
            vec![downstream_area],
            None,
            MemoryMpMode::PatternOnly,
        );
        let (memory_neuron_id, downstream_neuron, orphan_id) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(memory_area, memory_id.as_base_64());
            guard.register_cortical_area(downstream_area, downstream_id.as_base_64());
            let downstream = guard
                .add_neuron(
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    0,
                    0,
                    false,
                    downstream_area,
                    0,
                    0,
                    0,
                )
                .expect("downstream neuron");
            let mut array = service.memory_neuron_array.lock().unwrap();
            let lifecycle = MemoryNeuronLifecycleConfig::default();
            array
                .create_memory_neuron(11, memory_area, 0, &lifecycle)
                .expect("memory neuron");
            drop(array);
            let memory_neuron_id = service
                .memory_neuron_array
                .lock()
                .unwrap()
                .get_active_neurons_by_area(memory_area)[0];
            let orphan_id = 50_000_099u32;
            guard.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
            guard.register_dynamic_neuron_mapping(orphan_id, memory_id);
            let weight = feagi_npu_neural::types::SynapticWeight(900.0);
            let psp = feagi_npu_neural::types::SynapticPsp(500.0);
            let excitatory = feagi_npu_neural::types::SynapseType::Excitatory;
            let associative = feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
            guard
                .add_synapse(
                    feagi_npu_neural::types::NeuronId(7),
                    feagi_npu_neural::types::NeuronId(memory_neuron_id),
                    weight,
                    psp,
                    excitatory,
                    associative,
                    1,
                )
                .expect("incoming associative synapse");
            guard
                .add_synapse(
                    feagi_npu_neural::types::NeuronId(memory_neuron_id),
                    downstream,
                    weight,
                    psp,
                    excitatory,
                    associative,
                    1,
                )
                .expect("outgoing associative synapse");
            guard
                .add_synapse(
                    feagi_npu_neural::types::NeuronId(9),
                    feagi_npu_neural::types::NeuronId(orphan_id),
                    weight,
                    psp,
                    excitatory,
                    associative,
                    1,
                )
                .expect("orphan associative synapse");
            guard.rebuild_synapse_index();
            (memory_neuron_id, downstream.0, orphan_id)
        };

        assert_eq!(service.reset_memory_neurons_in_area(memory_area), 1);
        let guard = npu.lock().unwrap();
        assert!(
            guard.get_incoming_synapses(memory_neuron_id).is_empty(),
            "incoming associative synapses must be deleted"
        );
        assert!(
            guard.get_outgoing_synapses(memory_neuron_id).is_empty(),
            "outgoing associative synapses must be deleted"
        );
        assert!(
            guard.get_incoming_synapses(downstream_neuron).is_empty(),
            "downstream neuron must lose the synapse from the reset memory area"
        );
        assert!(
            guard.get_incoming_synapses(orphan_id).is_empty(),
            "mapped memory ids that are no longer in the array must lose their synapses"
        );
        assert!(guard
            .dynamic_memory_neuron_ids_in_area(memory_area)
            .is_empty());
    }

    #[test]
    fn reset_of_interconnect_does_not_delete_its_synapses() {
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-interconnect-reset-test-npu",
        ));
        let service = PlasticityService::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            Arc::clone(&npu),
        );
        let dst = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(5, "Y2ludGVyYzE=".to_string());
            let src = guard
                .add_neuron(1.0, 1.0, 0.0, 0.0, 0.0, 0, 0, 1.0, 0, 0, false, 5, 0, 0, 0)
                .expect("source neuron");
            let dst = guard
                .add_neuron(1.0, 1.0, 0.0, 0.0, 0.0, 0, 0, 1.0, 0, 0, false, 5, 1, 0, 0)
                .expect("destination neuron");
            guard
                .add_synapse(
                    src,
                    dst,
                    feagi_npu_neural::types::SynapticWeight(1.0),
                    feagi_npu_neural::types::SynapticPsp(1.0),
                    feagi_npu_neural::types::SynapseType::Excitatory,
                    0,
                    1,
                )
                .expect("interconnect synapse");
            guard.rebuild_synapse_index();
            dst.0
        };

        assert_eq!(service.reset_memory_neurons_in_area(5), 0);
        assert_eq!(
            npu.lock().unwrap().get_incoming_synapses(dst).len(),
            1,
            "resetting an interconnect must keep its synapses"
        );
    }

    #[test]
    fn test_register_memory_area_sanitizes_zero_lifecycle_values() {
        let config = PlasticityConfig::default();
        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8).unwrap(),
            "plasticity-test-npu",
        ));
        let service = PlasticityService::new(config.clone(), cache, npu);
        let zeroed = MemoryNeuronLifecycleConfig {
            initial_lifespan: 0,
            lifespan_growth_rate: 0.0,
            longterm_threshold: 0,
            max_reactivations: 0,
            ..MemoryNeuronLifecycleConfig::default()
        };
        assert!(service.register_memory_area(
            100,
            "mem_sanitized".to_string(),
            1,
            vec![1],
            Some(zeroed),
            MemoryMpMode::PatternOnly,
        ));

        let lifecycle = service
            .memory_lifecycle_configs
            .lock()
            .unwrap()
            .get(&100)
            .copied()
            .expect("missing lifecycle config");
        assert_eq!(
            lifecycle.initial_lifespan,
            config.memory_lifecycle_config.initial_lifespan
        );
        assert_eq!(
            lifecycle.lifespan_growth_rate,
            config.memory_lifecycle_config.lifespan_growth_rate
        );
        assert_eq!(
            lifecycle.longterm_threshold,
            config.memory_lifecycle_config.longterm_threshold
        );
        assert_eq!(
            lifecycle.max_reactivations,
            config.memory_lifecycle_config.max_reactivations
        );
    }

    /// A kernel-mode match fires depth `z` of the class output. A different
    /// signature does not light it.
    #[test]
    fn episodic_scan_injects_match_into_bound_twin_only() {
        use std::collections::HashMap;

        const FIELD_IDX: u32 = 10;
        const KERNEL_IDX: u32 = 11;
        const TWIN_IDX: u32 = 12;
        const CLASS_CHANNEL: u32 = 1;
        const CLASS_COUNT: u32 = 3;

        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 64, 64, 8).unwrap(),
            "classifier-scan-injection-npu",
        ));
        let _service = PlasticityService::new(PlasticityConfig::default(), cache, Arc::clone(&npu));

        let (field_neuron, twin_match, twin_decoy, timestep) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(FIELD_IDX, "Y2ZpZWxkMDE=".to_string());
            guard.register_cortical_area(KERNEL_IDX, "bWttZW0wMDE=".to_string());
            guard.register_cortical_area(TWIN_IDX, "Y3R3aW4wMDE=".to_string());
            guard.configure_fire_ledger_window(FIELD_IDX, 1).unwrap();
            guard.configure_fire_ledger_window(TWIN_IDX, 1).unwrap();
            guard.enable_fire_ledger_mp_archival(TWIN_IDX).unwrap();
            let field_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FIELD_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            // The old one-hot location of the class. Single-layer twins never write it.
            let twin_decoy = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    TWIN_IDX,
                    0,
                    0,
                    CLASS_CHANNEL,
                )
                .unwrap();
            // Threshold far above the class potential: the write must bypass LIF.
            let twin_match = guard
                .add_neuron(
                    50.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    TWIN_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            guard.inject_sensory_with_potentials(&[(field_neuron, 2.0)]);
            let burst = guard.process_burst().unwrap();
            assert!(
                burst.fired_neurons.contains(&field_neuron),
                "the field must fire before the scan can match it"
            );
            (field_neuron, twin_match, twin_decoy, burst.burst)
        };

        let signature = super::spatial_signature_hash(&[vec![(0, 0, 0)]]);
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let neuron_idx = array
            .create_memory_neuron(0xC1A5, KERNEL_IDX, 0, &config)
            .unwrap();
        array.set_spatial_signature(neuron_idx, signature);
        array.bind_class_channel(neuron_idx, CLASS_CHANNEL);
        assert_eq!(array.check_longterm_conversion(100), vec![neuron_idx]);

        let scan = MemoryScanConfig {
            kernel: super::ScanKernel {
                width: 1,
                height: 1,
                depth: 1,
            },
            min_window_activity: 1,
            scan_skip_density: 1.0,
            class_channel_count: CLASS_COUNT,
            class_area_width: 1,
            class_area_height: 1,
            class_memory_area_idx: 99,
            sources: vec![MemoryScanSource {
                field_area_idx: FIELD_IDX,
                twin_area_idx: TWIN_IDX,
                field_width: 1,
                field_height: 1,
                field_depth: 1,
            }],
            scanner_mask: None,
            reward: None,
        };
        let mut areas = HashMap::new();
        areas.insert(
            KERNEL_IDX,
            MemoryAreaConfig {
                temporal_depth: 1,
                upstream_areas: vec![FIELD_IDX],
                mp_mode: MemoryMpMode::PatternOnly,
                scan: Some(scan),
            },
        );
        PlasticityService::run_episodic_scan(&npu, &mut array, &areas, timestep);
        let matched = npu.lock().unwrap().process_burst().unwrap();
        assert!(
            matched.fired_neurons.contains(&twin_decoy),
            "kernel mode fires the class depth, matching the class input"
        );
        assert!(
            !matched.fired_neurons.contains(&twin_match),
            "kernel mode does not stamp a potential on z 0"
        );
        assert!(
            !matched.fired_neurons.contains(&field_neuron),
            "the scan must not re-fire the field"
        );

        array.set_spatial_signature(neuron_idx, signature.wrapping_add(1));
        let missed_timestep = {
            let mut guard = npu.lock().unwrap();
            guard.inject_sensory_with_potentials(&[(field_neuron, 2.0)]);
            guard.process_burst().unwrap().burst
        };
        PlasticityService::run_episodic_scan(&npu, &mut array, &areas, missed_timestep);
        let missed = npu.lock().unwrap().process_burst().unwrap();
        assert!(
            !missed.fired_neurons.contains(&twin_match),
            "a signature that does not match long-term memory must not light the twin"
        );
    }

    /// A class label binds only to kernel patterns encoded in the same burst, so earlier
    /// patterns keep their own labels and recall does not tie across every class.
    #[test]
    fn class_label_binds_only_to_co_encoded_kernel_patterns() {
        const KERNEL_IDX: u32 = 11;
        const CLASS_MEM_IDX: u32 = 12;
        const CLASS_COUNT: u32 = 10;

        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let mut array = MemoryNeuronArray::new(16);
        let earlier = array
            .create_memory_neuron(0xA, KERNEL_IDX, 0, &config)
            .unwrap();
        let current = array
            .create_memory_neuron(0xB, KERNEL_IDX, 1, &config)
            .unwrap();
        let class_neuron = array
            .create_memory_neuron(0xC, CLASS_MEM_IDX, 1, &config)
            .unwrap();
        assert_eq!(array.check_longterm_conversion(100).len(), 3);
        array.bind_class_channel(earlier, 3);

        let mut areas = HashMap::new();
        areas.insert(
            KERNEL_IDX,
            MemoryAreaConfig {
                temporal_depth: 1,
                upstream_areas: vec![],
                mp_mode: MemoryMpMode::PatternOnly,
                scan: Some(MemoryScanConfig {
                    kernel: super::ScanKernel {
                        width: 1,
                        height: 1,
                        depth: 1,
                    },
                    min_window_activity: 1,
                    scan_skip_density: 1.0,
                    class_channel_count: CLASS_COUNT,
                    class_area_width: 1,
                    class_area_height: 1,
                    class_memory_area_idx: CLASS_MEM_IDX,
                    sources: vec![],
                    scanner_mask: None,
                    reward: None,
                }),
            },
        );
        let label_seven = ReplayFrame {
            offset: 0,
            upstream_area_idx: 0,
            coords: vec![(0, 0, 7)],
            membrane_potentials: None,
        };
        let encoded = vec![
            (KERNEL_IDX, current, Vec::new()),
            (CLASS_MEM_IDX, class_neuron, vec![label_seven]),
        ];
        PlasticityService::bind_classifier_class_channels(&mut array, &areas, &encoded);

        assert_eq!(array.get_class_channels(current), vec![7]);
        assert_eq!(
            array.get_class_channels(earlier),
            vec![3],
            "a pattern not encoded this burst must keep only its own label"
        );
    }

    /// Scanner training writes one memory neuron per labeled window and does not
    /// inject that window back into the kernel input.
    #[test]
    fn scanner_training_learns_mask_channel_without_kernel_injection() {
        const FIELD_IDX: u32 = 10;
        const KERNEL_IDX: u32 = 11;
        const MASK_IDX: u32 = 13;
        const CLASS_CHANNEL: u32 = 1;
        const CLASS_COUNT: u32 = 3;

        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 64, 64, 8).unwrap(),
            "classifier-scanner-training-npu",
        ));
        let service = PlasticityService::new(PlasticityConfig::default(), cache, Arc::clone(&npu));
        let lifecycle = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        assert!(service.register_memory_area(
            KERNEL_IDX,
            "kernel_mem".to_string(),
            1,
            vec![FIELD_IDX],
            Some(lifecycle),
            MemoryMpMode::PatternOnly,
        ));

        let (_labeled_neuron, _unlabeled_neuron, timestep) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(FIELD_IDX, "Y2ZpZWxkMDE=".to_string());
            guard.register_cortical_area(MASK_IDX, "Y21hc2swMDE=".to_string());
            guard.configure_fire_ledger_window(FIELD_IDX, 1).unwrap();
            guard.configure_fire_ledger_window(MASK_IDX, 1).unwrap();
            guard.enable_fire_ledger_mp_archival(MASK_IDX).unwrap();
            let labeled_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FIELD_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            let unlabeled_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FIELD_IDX,
                    1,
                    0,
                    0,
                )
                .unwrap();
            // Single-layer mask pixel: the class rides on the potential.
            let mask_neuron = guard
                .add_neuron(
                    0.0001,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    MASK_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            let class_potential = encode_class_potential(CLASS_CHANNEL, CLASS_COUNT).unwrap();
            guard.inject_sensory_with_potentials(&[
                (labeled_neuron, 2.0),
                (unlabeled_neuron, 2.0),
                (mask_neuron, class_potential),
            ]);
            let burst = guard.process_burst().unwrap();
            assert!(burst.fired_neurons.contains(&labeled_neuron));
            assert!(burst.fired_neurons.contains(&mask_neuron));
            (labeled_neuron, unlabeled_neuron, burst.burst)
        };

        let scan = MemoryScanConfig {
            kernel: super::ScanKernel {
                width: 1,
                height: 1,
                depth: 1,
            },
            min_window_activity: 1,
            scan_skip_density: 0.0,
            class_channel_count: CLASS_COUNT,
            class_area_width: 1,
            class_area_height: 1,
            class_memory_area_idx: 99,
            sources: vec![MemoryScanSource {
                field_area_idx: FIELD_IDX,
                twin_area_idx: 12,
                field_width: 2,
                field_height: 1,
                field_depth: 1,
            }],
            scanner_mask: Some(ScannerMaskSource {
                mask_area_idx: MASK_IDX,
                mask_width: 2,
                mask_height: 1,
            }),
            reward: None,
        };
        assert!(service.configure_memory_scan(KERNEL_IDX, Some(scan)));
        let areas = service.memory_areas.lock().unwrap().clone();
        let mut array = service.memory_neuron_array.lock().unwrap();
        let mut commands = Vec::new();
        PlasticityService::run_scanner_training(
            &service.npu,
            &mut array,
            &areas,
            &service.memory_lifecycle_configs,
            &service.memory_area_names,
            &service.memory_stats_cache,
            timestep,
            &mut commands,
            &service.stats,
            &service.creation_failure_warn_limiter,
            &std::collections::HashSet::new(),
            &std::collections::HashSet::new(),
        );

        let expected_hash = super::spatial_signature_hash(&[vec![(0, 0, 0)]]);
        assert_eq!(
            array.get_stats().active_neurons,
            1,
            "only the masked window is a training sample"
        );
        let learned = array
            .find_neuron_by_pattern(KERNEL_IDX, &expected_hash)
            .expect("the labeled window is stored under its spatial hash");
        assert_eq!(array.get_cortical_area_id(learned), Some(KERNEL_IDX));
        assert_eq!(array.get_class_channels(learned), vec![CLASS_CHANNEL]);
        assert!(commands.iter().any(|command| matches!(
            command,
            PlasticityCommand::RegisterMemoryNeuron { area_idx, .. } if *area_idx == KERNEL_IDX
        )));
        assert!(!commands
            .iter()
            .any(|command| matches!(command, PlasticityCommand::InjectMemoryNeuronToFCL { .. })));
        drop(array);
        drop(areas);
    }

    /// An ambiguous decision weakens only that kernel neuron's class channels.
    /// A single-channel decision, and a kernel that did not match, stay put.
    #[test]
    fn reward_training_pain_is_limited_to_the_ambiguous_decision() {
        const FIELD_IDX: u32 = 10;
        const KERNEL_IDX: u32 = 11;
        const TWIN_IDX: u32 = 12;
        const PAIN_IDX: u32 = 20;
        const PLEASURE_IDX: u32 = 21;

        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 64, 64, 8).unwrap(),
            "classifier-reward-pain-npu",
        ));
        let _service = PlasticityService::new(PlasticityConfig::default(), cache, Arc::clone(&npu));
        let (timestep, pain_neuron) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(FIELD_IDX, "Y2ZpZWxkMDE=".to_string());
            guard.register_cortical_area(KERNEL_IDX, "bWttZW0wMDE=".to_string());
            guard.register_cortical_area(TWIN_IDX, "Y3R3aW4wMDE=".to_string());
            guard.register_cortical_area(PAIN_IDX, "Y3BhaW4wMDE=".to_string());
            guard.register_cortical_area(PLEASURE_IDX, "Y3BsZWEwMDE=".to_string());
            bind_classifier_reward_drivers(&guard, PAIN_IDX, PLEASURE_IDX);
            guard.configure_fire_ledger_window(FIELD_IDX, 1).unwrap();
            let field_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FIELD_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    TWIN_IDX,
                    0,
                    0,
                    1,
                )
                .unwrap();
            guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    TWIN_IDX,
                    0,
                    0,
                    2,
                )
                .unwrap();
            let pain_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    PAIN_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    PLEASURE_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            guard.inject_sensory_with_potentials(&[(field_neuron, 2.0)]);
            (guard.process_burst().unwrap().burst, pain_neuron)
        };

        let signature = super::spatial_signature_hash(&[vec![(0, 0, 0)]]);
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let ambiguous = array
            .create_memory_neuron(0xA11, KERNEL_IDX, 0, &config)
            .unwrap();
        array.set_spatial_signature(ambiguous, signature);
        array.bind_class_channel(ambiguous, 1);
        array.bind_class_channel(ambiguous, 2);
        let quiet = array
            .create_memory_neuron(0xB22, KERNEL_IDX, 0, &config)
            .unwrap();
        array.set_spatial_signature(quiet, signature.wrapping_add(1));
        array.bind_class_channel(quiet, 1);
        assert_eq!(array.check_longterm_conversion(100), vec![ambiguous, quiet]);

        let scan = MemoryScanConfig {
            kernel: super::ScanKernel {
                width: 1,
                height: 1,
                depth: 1,
            },
            min_window_activity: 1,
            scan_skip_density: 1.0,
            class_channel_count: 3,
            class_area_width: 1,
            class_area_height: 1,
            class_memory_area_idx: 99,
            sources: vec![MemoryScanSource {
                field_area_idx: FIELD_IDX,
                twin_area_idx: TWIN_IDX,
                field_width: 1,
                field_height: 1,
                field_depth: 1,
            }],
            scanner_mask: None,
            reward: Some(ClassifierRewardConfig {
                pain_area_idx: PAIN_IDX,
                pleasure_area_idx: PLEASURE_IDX,
                feedback_area_idx: None,
                feedback_layout: AnswerFeedbackLayout::OutputColumn,
                feedback_width: 1,
                feedback_height: 1,
                answer_latency_bursts: 0,
                learn_area_idx: None,
                confidence_area_idx: None,
                confidence_width: 0,
                confidence_height: 0,
                confidence_depth: 0,
                firing_threshold: 1.0,
                pleasure_step: 1.0,
                pain_step: 1.0,
                max_weight: f32::INFINITY,
            }),
        };
        let mut areas = HashMap::new();
        areas.insert(
            KERNEL_IDX,
            MemoryAreaConfig {
                temporal_depth: 1,
                upstream_areas: vec![FIELD_IDX],
                mp_mode: MemoryMpMode::PatternOnly,
                scan: Some(scan),
            },
        );
        PlasticityService::run_episodic_scan(&npu, &mut array, &areas, timestep);
        assert!(array.get_class_channels(ambiguous).is_empty());
        assert_eq!(array.get_class_channels(quiet), vec![1]);
        let fired = npu.lock().unwrap().process_burst().unwrap();
        assert!(
            fired.fired_neurons.contains(&pain_neuron),
            "ambiguous decision stimulates the classifier pain area"
        );
    }

    /// Overlapping windows that disagree on a pixel write it once, with the
    /// strongest class. Ties go to the lower class id.
    #[test]
    fn detection_twin_writes_one_winner_per_pixel() {
        let mut votes: HashMap<(u32, u32), HashMap<u32, f32>> = HashMap::new();
        votes.entry((0, 0)).or_default().insert(4, 1.0);
        votes.entry((0, 0)).or_default().insert(7, 2.5);
        votes.entry((3, 1)).or_default().insert(5, 1.0);
        votes.entry((3, 1)).or_default().insert(2, 1.0);
        let (coords, potentials) = PlasticityService::detection_twin_writes(&votes, 19);
        assert_eq!(coords, vec![(0, 0, 0), (3, 1, 0)]);
        assert_eq!(
            potentials
                .iter()
                .map(|p| decode_class_potential(*p, 19))
                .collect::<Vec<_>>(),
            vec![Some(7), Some(2)]
        );
    }

    /// A correct-answer column confirms one channel and pains the other.
    /// The missed correct channel is bound under pleasure.
    #[test]
    fn reward_training_feedback_splits_pain_and_pleasure_on_one_instance() {
        const FIELD_IDX: u32 = 10;
        const KERNEL_IDX: u32 = 11;
        const TWIN_IDX: u32 = 12;
        const PAIN_IDX: u32 = 20;
        const PLEASURE_IDX: u32 = 21;
        const FEEDBACK_IDX: u32 = 22;

        let cache = create_memory_stats_cache();
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 64, 64, 8).unwrap(),
            "classifier-reward-feedback-npu",
        ));
        let _service = PlasticityService::new(PlasticityConfig::default(), cache, Arc::clone(&npu));
        let timestep = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(FIELD_IDX, "Y2ZpZWxkMDE=".to_string());
            guard.register_cortical_area(KERNEL_IDX, "bWttZW0wMDE=".to_string());
            guard.register_cortical_area(TWIN_IDX, "Y3R3aW4wMDE=".to_string());
            guard.register_cortical_area(PAIN_IDX, "Y3BhaW4wMDE=".to_string());
            guard.register_cortical_area(PLEASURE_IDX, "Y3BsZWEwMDE=".to_string());
            bind_classifier_reward_drivers(&guard, PAIN_IDX, PLEASURE_IDX);
            guard.register_cortical_area(FEEDBACK_IDX, "Y2ZlZWQwMDE=".to_string());
            guard.configure_fire_ledger_window(FIELD_IDX, 1).unwrap();
            guard.configure_fire_ledger_window(FEEDBACK_IDX, 1).unwrap();
            guard.enable_fire_ledger_mp_archival(FEEDBACK_IDX).unwrap();
            let field_neuron = guard
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FIELD_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            // Twin-shaped answer: one layer, class 2 of 3 carried as potential.
            let feedback_neuron = guard
                .add_neuron(
                    0.0001,
                    f32::MAX,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    false,
                    FEEDBACK_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            let answer = encode_class_potential(2, 3).unwrap();
            guard.inject_sensory_with_potentials(&[(field_neuron, 2.0), (feedback_neuron, answer)]);
            let burst = guard.process_burst().unwrap();
            assert!(burst.fired_neurons.contains(&feedback_neuron));
            burst.burst
        };

        let signature = super::spatial_signature_hash(&[vec![(0, 0, 0)]]);
        let mut array = MemoryNeuronArray::new(16);
        let config = MemoryNeuronLifecycleConfig {
            initial_lifespan: 100,
            longterm_threshold: 100,
            ..Default::default()
        };
        let neuron_idx = array
            .create_memory_neuron(0xC33, KERNEL_IDX, 0, &config)
            .unwrap();
        array.set_spatial_signature(neuron_idx, signature);
        array.bind_class_channel(neuron_idx, 1);
        assert_eq!(array.check_longterm_conversion(100), vec![neuron_idx]);

        let scan = MemoryScanConfig {
            kernel: super::ScanKernel {
                width: 1,
                height: 1,
                depth: 1,
            },
            min_window_activity: 1,
            scan_skip_density: 1.0,
            class_channel_count: 3,
            class_area_width: 1,
            class_area_height: 1,
            class_memory_area_idx: 99,
            sources: vec![MemoryScanSource {
                field_area_idx: FIELD_IDX,
                twin_area_idx: TWIN_IDX,
                field_width: 1,
                field_height: 1,
                field_depth: 1,
            }],
            scanner_mask: None,
            reward: Some(ClassifierRewardConfig {
                pain_area_idx: PAIN_IDX,
                pleasure_area_idx: PLEASURE_IDX,
                feedback_area_idx: Some(FEEDBACK_IDX),
                feedback_layout: AnswerFeedbackLayout::OutputColumn,
                feedback_width: 1,
                feedback_height: 1,
                answer_latency_bursts: 0,
                learn_area_idx: None,
                confidence_area_idx: None,
                confidence_width: 0,
                confidence_height: 0,
                confidence_depth: 0,
                firing_threshold: 1.0,
                pleasure_step: 1.0,
                pain_step: 1.0,
                max_weight: f32::INFINITY,
            }),
        };
        let mut areas = HashMap::new();
        areas.insert(
            KERNEL_IDX,
            MemoryAreaConfig {
                temporal_depth: 1,
                upstream_areas: vec![FIELD_IDX],
                mp_mode: MemoryMpMode::PatternOnly,
                scan: Some(scan),
            },
        );
        PlasticityService::run_episodic_scan(&npu, &mut array, &areas, timestep);
        assert_eq!(array.get_class_channels(neuron_idx), vec![2]);
        assert_eq!(array.class_channel_weight(neuron_idx, 2), Some(1.0));
        assert_eq!(array.class_channel_weight(neuron_idx, 1), None);
    }

    #[test]
    fn empty_replay_frames_are_a_fault_only_when_a_twin_exists() {
        assert!(!PlasticityService::empty_replay_is_fault(
            true, false, false
        ));
        assert!(!PlasticityService::empty_replay_is_fault(true, true, true));
        assert!(!PlasticityService::empty_replay_is_fault(
            false, false, true
        ));
        assert!(PlasticityService::empty_replay_is_fault(true, false, true));
    }

    // ---- Eviction and removal path, driven through compute_plasticity ----

    const UPSTREAM_IDX: u32 = 7;
    const MEM_IDX: u32 = 100;
    const DOWNSTREAM_IDX: u32 = 8;

    struct EvictionRig {
        npu: Arc<TracingMutex<DynamicNPU>>,
        service: PlasticityService,
        memory_cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        upstream: Vec<u32>,
        downstream_neuron: u32,
    }

    fn eviction_rig(lifecycle: MemoryNeuronLifecycleConfig) -> EvictionRig {
        use feagi_structures::genomic::cortical_area::CorticalID;
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 64, 256, 8).unwrap(),
            "plasticity-eviction-test-npu",
        ));
        let service = PlasticityService::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            Arc::clone(&npu),
        );
        let upstream_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
        let downstream_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();
        let memory_cortical_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let (upstream, downstream_neuron) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(UPSTREAM_IDX, upstream_id.as_base_64());
            guard.register_cortical_area(DOWNSTREAM_IDX, downstream_id.as_base_64());
            guard.register_cortical_area(MEM_IDX, memory_cortical_id.as_base_64());
            guard
                .create_cortical_area_neurons(
                    UPSTREAM_IDX,
                    4,
                    1,
                    1,
                    1,
                    0.1,
                    0.0,
                    0.0,
                    0.0,
                    f32::MAX,
                    0.0,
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
            let downstream = guard
                .add_neuron(
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    0,
                    0,
                    1.0,
                    0,
                    0,
                    false,
                    DOWNSTREAM_IDX,
                    0,
                    0,
                    0,
                )
                .unwrap();
            (
                guard.get_neurons_in_cortical_area(UPSTREAM_IDX),
                downstream.0,
            )
        };
        assert!(service.register_memory_area(
            MEM_IDX,
            memory_cortical_id.as_base_64(),
            1,
            vec![UPSTREAM_IDX],
            Some(lifecycle),
            MemoryMpMode::PatternOnly,
        ));
        EvictionRig {
            npu,
            service,
            memory_cortical_id,
            upstream,
            downstream_neuron,
        }
    }

    /// Per-neuron (id, long-term, lifespan, last activation, activation count) plus
    /// created, deleted, converted and aged counters.
    type FreezeSnapshot = (Vec<(u32, bool, u32, u64, u32)>, usize, usize, usize, usize);

    impl EvictionRig {
        /// Fire one upstream neuron (a distinct pattern per neuron) and run one plasticity pass.
        fn burst(&self, firing: Option<usize>) -> u64 {
            self.burst_driving(firing, false)
        }

        /// Like `burst`, optionally firing the downstream neuron as a modulator driver.
        fn burst_driving(&self, firing: Option<usize>, drive: bool) -> u64 {
            let burst = {
                let mut guard = self.npu.lock().unwrap();
                if let Some(which) = firing {
                    guard.inject_sensory_with_potentials(&[(
                        feagi_npu_neural::types::NeuronId(self.upstream[which]),
                        10.0,
                    )]);
                }
                if drive {
                    guard.inject_sensory_with_potentials(&[(
                        feagi_npu_neural::types::NeuronId(self.downstream_neuron),
                        1.0,
                    )]);
                }
                guard.process_burst().unwrap().burst
            };
            let limiter = Arc::clone(&self.service.creation_failure_warn_limiter);
            let pool = Arc::clone(&self.service.pool_counters);
            PlasticityService::compute_plasticity(
                burst,
                &self.service.npu,
                &self.service.memory_neuron_array,
                &self.service.memory_areas,
                &self.service.memory_lifecycle_configs,
                &self.service.memory_area_names,
                &self.service.pattern_detector,
                &self.service.command_queue,
                &self.service.stats,
                &self.service.config,
                &self.service.memory_stats_cache,
                &self.service.mp_window_warn_limiter,
                &limiter,
                &pool,
                &self.service.capture,
            );
            burst
        }

        /// Bind a `memory.formation` instance driven by the downstream neuron at -100%.
        fn bind_formation(&self, subscribe: bool) {
            use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
            let guard = self.npu.lock().unwrap();
            guard.set_modulator_bindings(vec![ModulatorBinding {
                instance_id: "no_new_memory".to_string(),
                kind: feagi_structures::genomic::ModulatorKind::MemoryFormation,
                magnitude_percent: -100.0,
                graded: false,
                full_scale_potential: 0.0,
                driver_cortical_idx: DOWNSTREAM_IDX,

                recency_window_bursts: None,
            }]);
            let mut subs = ahash::AHashMap::new();
            if subscribe {
                subs.insert(MEM_IDX, vec!["no_new_memory".to_string()]);
            }
            guard.set_modulator_area_subscriptions(subs);
        }

        /// Bind a `memory.freeze` instance driven by the downstream neuron at +100%.
        fn bind_freeze(&self) {
            use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
            let guard = self.npu.lock().unwrap();
            guard.set_modulator_bindings(vec![ModulatorBinding {
                instance_id: "hold".to_string(),
                kind: feagi_structures::genomic::ModulatorKind::MemoryFreeze,
                magnitude_percent: 100.0,
                graded: false,
                full_scale_potential: 0.0,
                driver_cortical_idx: DOWNSTREAM_IDX,

                recency_window_bursts: None,
            }]);
            let mut subs = ahash::AHashMap::new();
            subs.insert(MEM_IDX, vec!["hold".to_string()]);
            guard.set_modulator_area_subscriptions(subs);
        }

        fn bind_forget(&self, magnitude: f32, window: Option<u32>) {
            use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
            let guard = self.npu.lock().unwrap();
            guard.set_modulator_bindings(vec![ModulatorBinding {
                instance_id: "fade".to_string(),
                kind: feagi_structures::genomic::ModulatorKind::MemoryForget,
                magnitude_percent: magnitude,
                graded: false,
                full_scale_potential: 0.0,
                driver_cortical_idx: DOWNSTREAM_IDX,
                recency_window_bursts: window,
            }]);
            let mut subs = ahash::AHashMap::new();
            subs.insert(MEM_IDX, vec!["fade".to_string()]);
            guard.set_modulator_area_subscriptions(subs);
        }

        fn after_burst(&self, burst: u64) {
            let limiter = Arc::clone(&self.service.creation_failure_warn_limiter);
            let pool = Arc::clone(&self.service.pool_counters);
            PlasticityService::compute_plasticity(
                burst,
                &self.service.npu,
                &self.service.memory_neuron_array,
                &self.service.memory_areas,
                &self.service.memory_lifecycle_configs,
                &self.service.memory_area_names,
                &self.service.pattern_detector,
                &self.service.command_queue,
                &self.service.stats,
                &self.service.config,
                &self.service.memory_stats_cache,
                &self.service.mp_window_warn_limiter,
                &limiter,
                &pool,
                &self.service.capture,
            );
        }

        /// Everything a full snapshot must keep: per-neuron lifecycle fields plus counters.
        fn snapshot(&self) -> FreezeSnapshot {
            let ids = self.active_ids();
            let array = self.service.memory_neuron_array.lock().unwrap();
            let details = ids
                .iter()
                .map(|id| {
                    let d = array.get_memory_neuron_detail(*id).unwrap();
                    (
                        d.neuron_id,
                        d.is_longterm_memory,
                        d.lifespan_current,
                        d.last_activation_burst,
                        d.activation_count,
                    )
                })
                .collect();
            drop(array);
            let area = self.area_stats();
            let stats = self.service.get_stats();
            (
                details,
                area.created_total,
                area.deleted_total,
                stats.memory_neurons_converted_ltm,
                stats.memory_neurons_aged,
            )
        }

        fn area_stats(&self) -> memory_stats_cache::MemoryAreaStats {
            memory_stats_cache::get_area_stats(
                &self.service.memory_stats_cache,
                &self.memory_cortical_id.as_base_64(),
            )
            .unwrap_or_default()
        }

        fn active_ids(&self) -> Vec<u32> {
            let mut ids = self
                .service
                .memory_neuron_array
                .lock()
                .unwrap()
                .get_active_neurons_by_area(MEM_IDX);
            ids.sort_unstable();
            ids
        }

        /// Give a memory neuron the NPU footprint a consumer builds: mapping and synapses.
        fn attach_footprint(&self, memory_neuron: u32) {
            use feagi_npu_neural::types::{NeuronId, SynapseType, SynapticPsp, SynapticWeight};
            let mut guard = self.npu.lock().unwrap();
            guard.register_dynamic_neuron_mapping(memory_neuron, self.memory_cortical_id);
            guard.register_memory_replay_frames(memory_neuron, Vec::new());
            let associative = feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
            guard
                .add_synapse(
                    NeuronId(self.upstream[3]),
                    NeuronId(memory_neuron),
                    SynapticWeight(9.0),
                    SynapticPsp(5.0),
                    SynapseType::Excitatory,
                    associative,
                    1,
                )
                .unwrap();
            guard
                .add_synapse(
                    NeuronId(memory_neuron),
                    NeuronId(self.downstream_neuron),
                    SynapticWeight(9.0),
                    SynapticPsp(5.0),
                    SynapseType::Excitatory,
                    associative,
                    1,
                )
                .unwrap();
            guard.rebuild_synapse_index();
        }
    }

    fn cfg(cap: u32, eviction: LtmEviction, lifespan: u32) -> MemoryNeuronLifecycleConfig {
        MemoryNeuronLifecycleConfig {
            initial_lifespan: lifespan,
            lifespan_growth_rate: 1.0,
            longterm_threshold: 1000,
            max_reactivations: 1000,
            memory_neuron_cap: cap,
            ltm_eviction: eviction,
        }
    }

    #[test]
    fn cap_eviction_runs_the_full_removal_path() {
        let rig = eviction_rig(cfg(1, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        let first = rig.active_ids();
        assert_eq!(first.len(), 1);
        rig.attach_footprint(first[0]);

        // A distinct pattern at the cap evicts the first neuron and takes its place.
        rig.burst(Some(1));
        let second = rig.active_ids();
        assert_eq!(second.len(), 1);
        assert_ne!(second[0], first[0]);
        assert!(!rig.service.is_active_memory_neuron(first[0]));

        // NPU side: synapses, dynamic mapping and replay frames of the evicted id are gone.
        {
            let guard = rig.npu.lock().unwrap();
            assert!(guard.get_incoming_synapses(first[0]).is_empty());
            assert!(guard.get_outgoing_synapses(first[0]).is_empty());
            assert!(!guard
                .dynamic_memory_neuron_ids_in_area(MEM_IDX)
                .contains(&first[0]));
            assert!(guard.get_memory_replay_frames(first[0]).is_none());
        }

        // Downstream notice, and no stale registration for the evicted id left in the queue.
        let commands = rig.service.drain_commands();
        assert!(commands.iter().any(|c| matches!(
            c,
            PlasticityCommand::MemoryNeuronRemoved {
                neuron_id,
                area_idx: MEM_IDX,
                reason: MemoryNeuronRemovalReason::Evicted,
            } if *neuron_id == first[0]
        )));
        assert!(!commands.iter().any(|c| command_targets_neuron(c, first[0])));
        assert!(commands.iter().any(|c| matches!(
            c,
            PlasticityCommand::InjectMemoryNeuronToFCL { neuron_id, .. } if *neuron_id == second[0]
        )));

        // Counters and pool.
        let stats = memory_stats_cache::get_area_stats(
            &rig.service.memory_stats_cache,
            &rig.memory_cortical_id.as_base_64(),
        )
        .unwrap();
        assert_eq!(
            (
                stats.created_total,
                stats.evicted_total,
                stats.deleted_total,
                stats.neuron_count,
                stats.creation_failed_total
            ),
            (2, 1, 1, 1, 0)
        );
        let info = rig.service.memory_cortical_area_runtime_info(MEM_IDX);
        assert_eq!((info.evicted_total, info.creation_failed_total), (1, 0));
        assert_eq!(rig.service.memory_pool_snapshot().pool_in_use, 1);
        assert_eq!(
            rig.service.memory_pool_snapshot().pool_capacity,
            PlasticityConfig::default().memory_array_capacity
        );
    }

    #[test]
    fn none_eviction_counts_the_failed_creation() {
        let rig = eviction_rig(cfg(1, LtmEviction::None, 50));
        rig.burst(Some(0));
        let first = rig.active_ids();
        rig.burst(Some(1));
        rig.burst(Some(2));
        assert_eq!(rig.active_ids(), first, "nothing was evicted");
        let stats = memory_stats_cache::get_area_stats(
            &rig.service.memory_stats_cache,
            &rig.memory_cortical_id.as_base_64(),
        )
        .unwrap();
        assert_eq!(stats.creation_failed_total, 2);
        assert_eq!((stats.created_total, stats.evicted_total), (1, 0));
        assert!(!rig
            .service
            .drain_commands()
            .iter()
            .any(|c| matches!(c, PlasticityCommand::MemoryNeuronRemoved { .. })));
    }

    #[test]
    fn memory_formation_driver_blocks_new_neurons_and_counts_them() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.bind_formation(true);
        rig.burst_driving(Some(0), true);
        rig.burst_driving(Some(1), true);
        assert!(
            rig.active_ids().is_empty(),
            "no neuron forms while suppressed"
        );
        let stats = rig.area_stats();
        assert_eq!(stats.created_total, 0);
        assert_eq!(stats.creation_failed_total, 0);
        assert_eq!(stats.formation_suppressed_total, 2);
        let info = rig.service.memory_cortical_area_runtime_info(MEM_IDX);
        assert_eq!(info.formation_suppressed_total, 2);
        assert_eq!(info.creation_failed_total, 0);
    }

    #[test]
    fn memory_formation_forms_normally_when_driver_idle_or_unsubscribed() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.bind_formation(true);
        rig.burst_driving(Some(0), false);
        assert_eq!(rig.active_ids().len(), 1, "driver silent: factor 1");
        assert_eq!(rig.area_stats().formation_suppressed_total, 0);

        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.bind_formation(false);
        rig.burst_driving(Some(0), true);
        assert_eq!(rig.active_ids().len(), 1, "no subscription: no effect");
        let stats = rig.area_stats();
        assert_eq!(
            (stats.created_total, stats.formation_suppressed_total),
            (1, 0)
        );
    }

    #[test]
    fn memory_formation_suppression_keeps_existing_memories_firing() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.bind_formation(true);
        rig.burst_driving(Some(0), false);
        let first = rig.active_ids();
        assert_eq!(first.len(), 1);
        let before = rig.service.get_stats().memory_neurons_reactivated;
        // Known pattern reactivates while suppressed; a new pattern does not form.
        rig.burst_driving(Some(0), true);
        rig.burst_driving(Some(1), true);
        assert_eq!(
            rig.active_ids(),
            first,
            "existing neuron survives, none added"
        );
        assert_eq!(
            rig.service.get_stats().memory_neurons_reactivated,
            before + 1
        );
        let stats = rig.area_stats();
        assert_eq!(
            (stats.created_total, stats.formation_suppressed_total),
            (1, 1)
        );
        // Releasing the driver lets the new pattern form.
        rig.burst_driving(Some(1), false);
        assert_eq!(rig.active_ids().len(), 2);
    }

    /// Drive the same sequence of novel patterns and reactivations; with `freeze` the area
    /// is a full snapshot, without it the lifecycle runs.
    fn run_freeze_sequence(freeze: bool) -> (EvictionRig, [Vec<u32>; 2]) {
        run_freeze_sequence_by(freeze, false)
    }

    /// `by_switch` freezes through the brain's learning-freeze switch instead of the modulator.
    fn run_freeze_sequence_by(freeze: bool, by_switch: bool) -> (EvictionRig, [Vec<u32>; 2]) {
        let lifecycle = MemoryNeuronLifecycleConfig {
            longterm_threshold: 4,
            ..cfg(0, LtmEviction::Lru, 3)
        };
        let rig = eviction_rig(lifecycle);
        rig.burst(Some(0));
        rig.burst(Some(1));
        let before = rig.active_ids();
        assert_eq!(before.len(), 2);
        if freeze && by_switch {
            rig.npu
                .lock()
                .unwrap()
                .set_area_learning_frozen(MEM_IDX, true);
        } else if freeze {
            rig.bind_freeze();
            // The driver's signal is committed at the end of a burst and read in the next.
            rig.burst_driving(None, true);
        }
        let drive = freeze && !by_switch;
        let snapshot = rig.snapshot();
        let _ = rig.service.drain_commands();
        let reactivated_before = rig.service.get_stats().memory_neurons_reactivated;
        for pattern in [
            Some(0),
            Some(2),
            Some(0),
            Some(3),
            None,
            Some(1),
            Some(0),
            Some(2),
        ]
        .into_iter()
        .cycle()
        .take(24)
        {
            rig.burst_driving(pattern, drive);
        }
        if freeze {
            assert_eq!(rig.snapshot(), snapshot, "frozen area must be unchanged");
            assert!(
                rig.area_stats().reactivated_total > 0,
                "reactivated_total keeps counting in a frozen area"
            );
            assert_eq!(rig.area_stats().evicted_total, 0);
            assert!(rig.service.get_stats().memory_neurons_reactivated > reactivated_before);
            assert!(
                rig.service.drain_commands().iter().any(|c| matches!(
                    c,
                    PlasticityCommand::InjectMemoryNeuronToFCL {
                        is_reactivation: true,
                        ..
                    }
                )),
                "reactivated neurons must still fire"
            );
            assert!(rig.area_stats().formation_suppressed_total > 0);
        } else {
            assert_ne!(rig.snapshot(), snapshot, "control must change");
        }
        let after = rig.active_ids();
        (rig, [before, after])
    }

    #[test]
    fn memory_freeze_modulator_keeps_the_area_a_full_snapshot() {
        let (_rig, [before, after]) = run_freeze_sequence(true);
        assert_eq!(before, after, "same neurons, none created, none expired");
    }

    #[test]
    fn learning_frozen_switch_keeps_the_area_a_full_snapshot() {
        let (_rig, [before, after]) = run_freeze_sequence_by(true, true);
        assert_eq!(before, after, "same neurons, none created, none expired");
    }

    #[test]
    fn memory_freeze_control_without_modulator_changes_the_area() {
        let (_rig, [before, after]) = run_freeze_sequence(false);
        assert_ne!(before, after);
    }

    #[test]
    fn short_term_expiry_removes_the_footprint_and_emits_removed() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 1));
        rig.burst(Some(0));
        let ids = rig.active_ids();
        assert_eq!(ids.len(), 1);
        rig.attach_footprint(ids[0]);
        rig.service.drain_commands();

        rig.burst(None); // unseen for one burst: lifespan 1 runs out
        assert!(rig.active_ids().is_empty());
        {
            let guard = rig.npu.lock().unwrap();
            assert!(guard.get_incoming_synapses(ids[0]).is_empty());
            assert!(guard.get_outgoing_synapses(ids[0]).is_empty());
            assert!(guard.dynamic_memory_neuron_ids_in_area(MEM_IDX).is_empty());
        }
        let commands = rig.service.drain_commands();
        assert!(commands.iter().any(|c| matches!(
            c,
            PlasticityCommand::MemoryNeuronRemoved {
                neuron_id,
                reason: MemoryNeuronRemovalReason::Expired,
                ..
            } if *neuron_id == ids[0]
        )));
        let stats = memory_stats_cache::get_area_stats(
            &rig.service.memory_stats_cache,
            &rig.memory_cortical_id.as_base_64(),
        )
        .unwrap();
        assert_eq!((stats.deleted_total, stats.evicted_total), (1, 0));
    }

    #[test]
    fn episodic_reactivation_is_counted_in_stats_and_runtime_info() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        assert_eq!(rig.area_stats().reactivated_total, 0);
        rig.burst(Some(0));
        rig.burst(Some(0));
        rig.burst(Some(1)); // new pattern: not a reactivation
        assert_eq!(rig.area_stats().reactivated_total, 2);
        let info = rig.service.memory_cortical_area_runtime_info(MEM_IDX);
        assert_eq!(info.reactivated_total, 2);
    }

    #[test]
    fn delete_by_id_removes_only_those_neurons_and_their_footprint() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let ids = rig.active_ids();
        assert_eq!(ids.len(), 2);
        rig.attach_footprint(ids[0]);
        rig.attach_footprint(ids[1]);
        rig.service.drain_commands();

        assert_eq!(
            rig.service.delete_memory_neurons_by_id(MEM_IDX, &[ids[0]]),
            Ok(1)
        );
        assert!(!rig.service.is_active_memory_neuron(ids[0]));
        assert!(rig.service.is_active_memory_neuron(ids[1]));
        {
            let guard = rig.npu.lock().unwrap();
            assert!(guard.get_incoming_synapses(ids[0]).is_empty());
            assert!(guard.get_outgoing_synapses(ids[0]).is_empty());
            assert!(guard.get_memory_replay_frames(ids[0]).is_none());
            // The survivor keeps its synapses and replay frames.
            assert!(!guard.get_incoming_synapses(ids[1]).is_empty());
            assert!(!guard.get_outgoing_synapses(ids[1]).is_empty());
            assert!(guard.get_memory_replay_frames(ids[1]).is_some());
        }
        let stats = rig.area_stats();
        assert_eq!(
            (stats.neuron_count, stats.deleted_total, stats.evicted_total),
            (1, 1, 0)
        );
        let commands = rig.service.drain_commands();
        assert!(commands.iter().any(|c| matches!(
            c,
            PlasticityCommand::MemoryNeuronRemoved {
                neuron_id,
                reason: MemoryNeuronRemovalReason::Requested,
                ..
            } if *neuron_id == ids[0]
        )));
    }

    #[test]
    fn delete_by_id_refuses_ids_outside_the_area_and_removes_nothing() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        let ids = rig.active_ids();
        let foreign = 777_000_000u32;
        let err = rig
            .service
            .delete_memory_neurons_by_id(MEM_IDX, &[ids[0], foreign])
            .unwrap_err();
        assert!(err.contains(&foreign.to_string()), "{err}");
        assert!(!err.contains(&ids[0].to_string()), "{err}");
        // Right id, wrong area.
        assert!(rig
            .service
            .delete_memory_neurons_by_id(MEM_IDX + 1, &[ids[0]])
            .is_err());
        assert!(rig.service.is_active_memory_neuron(ids[0]));
        assert_eq!(rig.area_stats().deleted_total, 0);
    }

    #[test]
    fn updating_cap_and_eviction_keeps_existing_neurons() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let before = rig.active_ids();
        assert_eq!(before.len(), 2);

        // Same registration call the genome service uses for a settings update.
        assert!(rig.service.register_memory_area(
            MEM_IDX,
            rig.memory_cortical_id.as_base_64(),
            1,
            vec![UPSTREAM_IDX],
            Some(cfg(1, LtmEviction::None, 50)),
            MemoryMpMode::PatternOnly,
        ));
        assert_eq!(rig.active_ids(), before, "neurons survive the re-register");
        let applied = *rig
            .service
            .memory_lifecycle_configs
            .lock()
            .unwrap()
            .get(&MEM_IDX)
            .unwrap();
        assert_eq!(applied.memory_neuron_cap, 1);
        assert_eq!(applied.ltm_eviction, LtmEviction::None);

        // Over the new cap with eviction none: a new pattern fails, nothing is evicted.
        rig.burst(Some(2));
        assert_eq!(rig.active_ids(), before);
    }

    #[test]
    fn lowering_temporal_depth_removes_neurons_with_deeper_frames_only() {
        use crate::memory_shape::MemoryAreaShape;
        use feagi_npu_burst_engine::npu::MemoryReplayFrame;

        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 50));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let ids = rig.active_ids();
        assert_eq!(ids.len(), 2);
        let (deep, shallow) = (ids[0], ids[1]);
        let frame = |offset| MemoryReplayFrame {
            offset,
            upstream_area_idx: UPSTREAM_IDX,
            coords: vec![(0, 0, 0)],
            membrane_potentials: None,
        };
        {
            let mut npu = rig.npu.lock().unwrap();
            npu.register_memory_replay_frames(deep, vec![frame(0), frame(1)]);
            npu.register_memory_replay_frames(shallow, vec![frame(0)]);
        }
        // The area was learned at depth 2.
        assert!(rig.service.register_memory_area(
            MEM_IDX,
            rig.memory_cortical_id.as_base_64(),
            2,
            vec![UPSTREAM_IDX],
            None,
            MemoryMpMode::PatternOnly,
        ));

        // A cap/eviction/lifespan-only change keeps the shape, so nothing is judged.
        let same = MemoryAreaShape::new(2, vec![UPSTREAM_IDX], MemoryMpMode::PatternOnly);
        assert_eq!(
            rig.service.purge_neurons_outside_shape(MEM_IDX, &same),
            MemoryShapePurge::default()
        );
        assert_eq!(rig.active_ids().len(), 2);

        let lowered = MemoryAreaShape::new(1, vec![UPSTREAM_IDX], MemoryMpMode::PatternOnly);
        let purge = rig.service.purge_neurons_outside_shape(MEM_IDX, &lowered);
        assert_eq!(purge.removed, 1);
        assert_eq!(
            purge.reasons.get("replay_offset_exceeds_temporal_depth"),
            Some(&1)
        );
        assert_eq!(rig.active_ids(), vec![shallow]);
        let npu = rig.npu.lock().unwrap();
        assert!(
            npu.get_memory_replay_frames(deep).is_none(),
            "NPU state cleared"
        );
        assert!(npu.get_memory_replay_frames(shallow).is_some());
        drop(npu);
        assert!(
            rig.service
                .command_queue
                .lock()
                .unwrap()
                .iter()
                .any(|c| matches!(
                    c,
                    PlasticityCommand::MemoryNeuronRemoved {
                        neuron_id,
                        reason: MemoryNeuronRemovalReason::ShapeChanged,
                        ..
                    } if *neuron_id == deep
                )),
            "downstream consumers get a removal notice"
        );
    }

    // ---- Classifier-shaped rig: sample/class inputs and memories joined associatively ----

    const SAMPLE_IN_IDX: u32 = 21;
    const CLASS_IN_IDX: u32 = 22;
    const SAMPLE_MEM_IDX: u32 = 23;
    const CLASS_MEM_IDX: u32 = 24;
    /// Window shared by the memories' temporal depth and the associative mapping.
    const CLASSIFIER_WINDOW: usize = 1;

    /// What one burst of the classifier rig did, for failure messages and assertions.
    struct ClassifierBurst {
        burst: u64,
        /// Memory neurons (ids at or above `MEMORY_NEURON_ID_START`) that fired this burst.
        fired_memory: Vec<u32>,
    }

    struct ClassifierRig {
        npu: Arc<TracingMutex<DynamicNPU>>,
        service: PlasticityService,
        sample_in: Vec<u32>,
        class_in: Vec<u32>,
        sample_mem_cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        class_mem_cortical_id: feagi_structures::genomic::cortical_area::CorticalID,
        log: std::cell::RefCell<Vec<ClassifierBurst>>,
    }

    /// Sample input 2x1x1 and class input 1x1x2 feeding a sample memory and a class memory
    /// (temporal depth 1) by episodic encode, joined by a plastic `associative_memory`
    /// mapping sample memory -> class memory (the shape `classifier_mapping_rule` stores).
    fn classifier_rig() -> ClassifierRig {
        use feagi_npu_burst_engine::npu::{PlasticityMode, StdpMappingParams};
        use feagi_structures::genomic::cortical_area::CorticalID;
        let npu = Arc::new(TracingMutex::new(
            DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 256, 4096, 8).unwrap(),
            "plasticity-classifier-test-npu",
        ));
        let service = PlasticityService::new(
            PlasticityConfig::default(),
            create_memory_stats_cache(),
            Arc::clone(&npu),
        );
        let sample_in_id = CorticalID::try_from_bytes(b"csmp0001").unwrap();
        let class_in_id = CorticalID::try_from_bytes(b"ccls0001").unwrap();
        let sample_mem_cortical_id = CorticalID::try_from_bytes(b"msmp0001").unwrap();
        let class_mem_cortical_id = CorticalID::try_from_bytes(b"mcls0001").unwrap();
        let (sample_in, class_in) = {
            let mut guard = npu.lock().unwrap();
            guard.register_cortical_area(SAMPLE_IN_IDX, sample_in_id.as_base_64());
            guard.register_cortical_area(CLASS_IN_IDX, class_in_id.as_base_64());
            guard.register_cortical_area(SAMPLE_MEM_IDX, sample_mem_cortical_id.as_base_64());
            guard.register_cortical_area(CLASS_MEM_IDX, class_mem_cortical_id.as_base_64());
            for (idx, w, d) in [(SAMPLE_IN_IDX, 2, 1), (CLASS_IN_IDX, 1, 2)] {
                guard
                    .create_cortical_area_neurons(
                        idx,
                        w,
                        1,
                        d,
                        1,
                        0.1,
                        0.0,
                        0.0,
                        0.0,
                        f32::MAX,
                        0.0,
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
            // Same registration `register_stdp_mapping_for_rule` performs for the rule.
            guard
                .register_stdp_mapping(
                    SAMPLE_MEM_IDX,
                    CLASS_MEM_IDX,
                    StdpMappingParams {
                        plasticity_window: CLASSIFIER_WINDOW,
                        plasticity_constant: 1,
                        ltp_multiplier: 1,
                        ltd_multiplier: 1,
                        associative_memory_mapping: true,
                        synapse_psp: 1.0,
                        plasticity_mode: PlasticityMode::Stdp,
                        ..StdpMappingParams::default()
                    },
                )
                .unwrap();
            for idx in [SAMPLE_MEM_IDX, CLASS_MEM_IDX] {
                guard
                    .configure_fire_ledger_window(idx, CLASSIFIER_WINDOW)
                    .unwrap();
            }
            (
                guard.get_neurons_in_cortical_area(SAMPLE_IN_IDX),
                guard.get_neurons_in_cortical_area(CLASS_IN_IDX),
            )
        };
        for (idx, id, upstream) in [
            (SAMPLE_MEM_IDX, sample_mem_cortical_id, SAMPLE_IN_IDX),
            (CLASS_MEM_IDX, class_mem_cortical_id, CLASS_IN_IDX),
        ] {
            assert!(service.register_memory_area(
                idx,
                id.as_base_64(),
                1,
                vec![upstream],
                Some(cfg(0, LtmEviction::Lru, 1000)),
                MemoryMpMode::PatternOnly,
            ));
        }
        ClassifierRig {
            npu,
            service,
            sample_in,
            class_in,
            sample_mem_cortical_id,
            class_mem_cortical_id,
            log: std::cell::RefCell::new(Vec::new()),
        }
    }

    impl ClassifierRig {
        /// One burst: fire the listed sample and class input neurons, run the plasticity pass,
        /// then apply its commands the way the runtime does (map the new memory neuron to its
        /// area and inject it, so it fires on the next burst).
        fn burst(&self, sample: &[usize], class: &[usize]) -> u64 {
            let (burst, fired_memory) = {
                let mut guard = self.npu.lock().unwrap();
                let injected: Vec<_> = sample
                    .iter()
                    .map(|&i| self.sample_in[i])
                    .chain(class.iter().map(|&i| self.class_in[i]))
                    .map(|id| (feagi_npu_neural::types::NeuronId(id), 10.0))
                    .collect();
                if !injected.is_empty() {
                    guard.inject_sensory_with_potentials(&injected);
                }
                let result = guard.process_burst().unwrap();
                let fired_memory: Vec<u32> = result
                    .fired_neurons
                    .iter()
                    .map(|n| n.0)
                    .filter(|&id| id >= crate::neuron_id_manager::MEMORY_NEURON_ID_START)
                    .collect();
                (result.burst, fired_memory)
            };
            let limiter = Arc::clone(&self.service.creation_failure_warn_limiter);
            let pool = Arc::clone(&self.service.pool_counters);
            PlasticityService::compute_plasticity(
                burst,
                &self.service.npu,
                &self.service.memory_neuron_array,
                &self.service.memory_areas,
                &self.service.memory_lifecycle_configs,
                &self.service.memory_area_names,
                &self.service.pattern_detector,
                &self.service.command_queue,
                &self.service.stats,
                &self.service.config,
                &self.service.memory_stats_cache,
                &self.service.mp_window_warn_limiter,
                &limiter,
                &pool,
                &self.service.capture,
            );
            for command in self.service.drain_commands() {
                if let PlasticityCommand::InjectMemoryNeuronToFCL {
                    neuron_id,
                    area_idx,
                    membrane_potential,
                    ..
                } = command
                {
                    let cortical_id = if area_idx == SAMPLE_MEM_IDX {
                        self.sample_mem_cortical_id
                    } else {
                        self.class_mem_cortical_id
                    };
                    let mut guard = self.npu.lock().unwrap();
                    guard.register_dynamic_neuron_mapping(neuron_id, cortical_id);
                    guard.inject_memory_neuron_to_fcl(neuron_id, area_idx, membrane_potential);
                }
            }
            self.log.borrow_mut().push(ClassifierBurst {
                burst,
                fired_memory,
            });
            burst
        }

        /// Fire the same inputs for `bursts` bursts.
        fn present(&self, sample: &[usize], class: &[usize], bursts: usize) {
            for _ in 0..bursts {
                self.burst(sample, class);
            }
        }

        /// Quiet bursts, long enough for every window to empty.
        fn silence(&self, bursts: usize) {
            self.present(&[], &[], bursts);
        }

        fn memory_ids(&self, area_idx: u32) -> Vec<u32> {
            let mut ids = self
                .service
                .memory_neuron_array
                .lock()
                .unwrap()
                .get_active_neurons_by_area(area_idx);
            ids.sort_unstable();
            ids
        }

        /// Memory neurons of `area_idx` not in `known`.
        fn new_memory_ids(&self, area_idx: u32, known: &[u32]) -> Vec<u32> {
            self.memory_ids(area_idx)
                .into_iter()
                .filter(|id| !known.contains(id))
                .collect()
        }

        fn has_synapse(&self, source: u32, target: u32) -> bool {
            self.npu
                .lock()
                .unwrap()
                .get_outgoing_synapses(source)
                .iter()
                .any(|(t, _, _, _)| *t == target)
        }

        fn targets_of(&self, source: u32) -> Vec<u32> {
            let mut targets: Vec<u32> = self
                .npu
                .lock()
                .unwrap()
                .get_outgoing_synapses(source)
                .iter()
                .map(|(t, _, _, _)| *t)
                .collect();
            targets.sort_unstable();
            targets
        }

        /// Bursts (from the log index `from`) in which `neuron` fired.
        fn fires_of_since(&self, neuron: u32, from: usize) -> Vec<u64> {
            self.log
                .borrow()
                .iter()
                .skip(from)
                .filter(|b| b.fired_memory.contains(&neuron))
                .map(|b| b.burst)
                .collect()
        }

        fn log_len(&self) -> usize {
            self.log.borrow().len()
        }

        /// Memory neurons that fired since log index `from`, as `(burst, ids)` for messages.
        fn memory_fires_since(&self, from: usize) -> Vec<(u64, Vec<u32>)> {
            self.log
                .borrow()
                .iter()
                .skip(from)
                .filter(|b| !b.fired_memory.is_empty())
                .map(|b| (b.burst, b.fired_memory.clone()))
                .collect()
        }
    }

    /// The two trained pairs of a classifier rig: sample memory and class memory neurons.
    struct TrainedPairs {
        sample_mem: [u32; 2],
        class_mem: [u32; 2],
    }

    /// Train (sample 0 + class 0), a silent gap longer than the window, then (sample 1 +
    /// class 1), and a second gap, leaving one memory neuron per pattern.
    fn train_two_separated_pairs(rig: &ClassifierRig) -> TrainedPairs {
        rig.present(&[0], &[0], 4);
        rig.silence(4);
        let s0 = rig.memory_ids(SAMPLE_MEM_IDX);
        let c0 = rig.memory_ids(CLASS_MEM_IDX);
        assert_eq!((s0.len(), c0.len()), (1, 1), "pair 0 makes one neuron each");

        rig.present(&[1], &[1], 4);
        rig.silence(4);
        let s1 = rig.new_memory_ids(SAMPLE_MEM_IDX, &s0);
        let c1 = rig.new_memory_ids(CLASS_MEM_IDX, &c0);
        assert_eq!((s1.len(), c1.len()), (1, 1), "pair 1 makes one neuron each");

        let pairs = TrainedPairs {
            sample_mem: [s0[0], s1[0]],
            class_mem: [c0[0], c1[0]],
        };
        assert!(rig.has_synapse(pairs.sample_mem[0], pairs.class_mem[0]));
        assert!(rig.has_synapse(pairs.sample_mem[1], pairs.class_mem[1]));
        pairs
    }

    /// The user's scenario: both samples on together, class input silent, is an unseen
    /// pattern and must not recall either trained class.
    #[test]
    fn combined_unseen_sample_does_not_recall_a_trained_class() {
        let rig = classifier_rig();
        let pairs = train_two_separated_pairs(&rig);
        let before = rig.log_len();
        let known: Vec<u32> = pairs.sample_mem.to_vec();

        rig.present(&[0, 1], &[], 6);

        let combined = rig.new_memory_ids(SAMPLE_MEM_IDX, &known);
        for class in pairs.class_mem {
            assert!(
                rig.fires_of_since(class, before).is_empty(),
                "class memory neuron {class} fired for an unseen combined sample; \
                 memory fires (burst, ids): {:?}; combined sample neurons {combined:?} \
                 target {:?}",
                rig.memory_fires_since(before),
                combined
                    .iter()
                    .map(|&c| rig.targets_of(c))
                    .collect::<Vec<_>>(),
            );
        }
    }

    /// Sample 0 arrives one burst before sample 1. The first burst is exactly the trained
    /// pattern, so the trained sample neuron fires and recalls class 0 through its
    /// associative synapse. That recall is not encoding: the combined-pattern neuron must not
    /// be linked to class 0, and the combined pattern alone must not recall it afterward.
    #[test]
    fn staggered_onset_does_not_link_recalled_class() {
        let rig = classifier_rig();
        let pairs = train_two_separated_pairs(&rig);
        let known: Vec<u32> = pairs.sample_mem.to_vec();

        rig.burst(&[0], &[]);
        rig.present(&[0, 1], &[], 5);
        let combined = rig.new_memory_ids(SAMPLE_MEM_IDX, &known);
        assert_eq!(
            combined.len(),
            1,
            "the combined pattern gets its own neuron"
        );
        for class in pairs.class_mem {
            assert!(
                !rig.has_synapse(combined[0], class),
                "combined sample neuron {} links to class neuron {class}; targets {:?}",
                combined[0],
                rig.targets_of(combined[0])
            );
        }

        rig.silence(4);
        let before = rig.log_len();
        rig.present(&[0, 1], &[], 4);
        for class in pairs.class_mem {
            assert!(
                rig.fires_of_since(class, before).is_empty(),
                "combined pattern alone recalled class neuron {class}; memory fires: {:?}",
                rig.memory_fires_since(before)
            );
        }
    }

    /// Training one pair right after the other, with no silent gap, must not link a sample
    /// to the other pair's class.
    #[test]
    fn back_to_back_training_creates_no_cross_link() {
        let rig = classifier_rig();
        rig.present(&[0], &[0], 4);
        let s0 = rig.memory_ids(SAMPLE_MEM_IDX);
        let c0 = rig.memory_ids(CLASS_MEM_IDX);
        rig.present(&[1], &[1], 4);
        rig.silence(4);
        let s1 = rig.new_memory_ids(SAMPLE_MEM_IDX, &s0);
        let c1 = rig.new_memory_ids(CLASS_MEM_IDX, &c0);
        assert_eq!((s0.len(), c0.len()), (1, 1));
        assert_eq!((s1.len(), c1.len()), (1, 1));

        assert!(rig.has_synapse(s0[0], c0[0]), "own-pair link 0 exists");
        assert!(rig.has_synapse(s1[0], c1[0]), "own-pair link 1 exists");
        assert!(
            !rig.has_synapse(s1[0], c0[0]),
            "sample 1 neuron {} links to class 0 neuron {}; its targets {:?}",
            s1[0],
            c0[0],
            rig.targets_of(s1[0])
        );
        assert!(
            !rig.has_synapse(s0[0], c1[0]),
            "sample 0 neuron {} links to class 1 neuron {}; its targets {:?}",
            s0[0],
            c1[0],
            rig.targets_of(s0[0])
        );
    }

    /// While testing, the class input is still driving class 0. The combined sample then
    /// co-fires with class 0 and is taught as a new sample of that class. Records whether the
    /// link forms and survives the class input going quiet.
    #[test]
    fn class_input_active_during_test_links_new_sample_to_class() {
        let rig = classifier_rig();
        let pairs = train_two_separated_pairs(&rig);
        let known: Vec<u32> = pairs.sample_mem.to_vec();

        rig.present(&[0, 1], &[0], 6);
        let combined = rig.new_memory_ids(SAMPLE_MEM_IDX, &known);
        assert_eq!(
            combined.len(),
            1,
            "the combined pattern gets its own neuron"
        );
        assert!(
            rig.has_synapse(combined[0], pairs.class_mem[0]),
            "combined sample neuron {} should be linked to class 0 neuron {}; targets {:?}",
            combined[0],
            pairs.class_mem[0],
            rig.targets_of(combined[0])
        );

        // Class input quiet again: the combined sample alone now recalls class 0.
        rig.silence(4);
        let before = rig.log_len();
        rig.present(&[0, 1], &[], 4);
        assert!(
            !rig.fires_of_since(pairs.class_mem[0], before).is_empty(),
            "combined sample should recall class 0 after being linked; memory fires: {:?}",
            rig.memory_fires_since(before)
        );
    }

    #[test]
    fn change_record_keeps_encoded_ids_and_needs_no_npu() {
        let encoding = MpChangeEncoding::Differential { quantization: 1.0 };
        let frame = |entries: &[(u32, f32)]| -> crate::mp_change_encoder::MpFrame {
            entries.iter().copied().collect()
        };
        // Two steps over two upstream areas, step-major; the second area is silent in step 0.
        let steps = vec![
            encoding.encode_step(
                &frame(&[(11, 1.0), (4, 2.0)]),
                &frame(&[(11, 4.0), (4, 2.0)]),
            ),
            ChangeStep::new(),
            encoding.encode_step(&frame(&[(9, 1.0)]), &frame(&[(9, 3.0)])),
            encoding.encode_step(&frame(&[]), &frame(&[(20, 5.0)])),
        ];
        // The signature takes no NPU handle, so the call itself shows creation needs none.
        let record =
            PlasticityService::change_record_from_steps(&[5, 6], &steps).expect("record is built");
        assert_eq!(record.upstream_areas, vec![5, 6]);
        assert_eq!(record.steps.len(), 2);
        assert_eq!(record.steps[0][0], vec![(4, 0), (11, 3)]);
        assert!(record.steps[0][1].is_empty(), "empty steps are kept");
        assert_eq!(record.steps[1][0], vec![(9, 2)]);
        assert_eq!(record.steps[1][1], vec![(20, 5)]);
        assert!(PlasticityService::change_record_from_steps(&[5, 6], &steps[..3]).is_none());
        assert!(PlasticityService::change_record_from_steps(&[], &steps).is_none());
    }

    /// Structural check: the creation-side builder and its call site take no NPU argument and
    /// make no area-wide call. Resolving ids is the export's job.
    #[test]
    fn change_record_creation_path_takes_no_npu_and_no_area_wide_call() {
        let source = include_str!("service.rs");
        let tests_start = source
            .find("#[cfg(test)]\nmod tests")
            .expect("tests module");
        let production = &source[..tests_start];
        let start = production
            .find("fn change_record_from_steps(")
            .expect("builder exists");
        let end = start + production[start..].find("\n    }\n").expect("builder end");
        let builder = &production[start..end];
        let signature = &builder[..builder.find('{').expect("body")];
        for forbidden in ["npu", "Npu", "NPU", "Arc<"] {
            assert!(
                !signature.contains(forbidden),
                "signature mentions {forbidden}"
            );
        }
        for forbidden in [
            "npu",
            "get_neurons_in_cortical_area",
            "get_neuron_coordinates",
            "lock(",
        ] {
            assert!(!builder.contains(forbidden), "builder uses {forbidden}");
        }
        let call_site = production
            .find("Self::change_record_from_steps(&upstream_sorted, steps)")
            .expect("call site");
        let call = &production[call_site.saturating_sub(40)..call_site + 80];
        assert!(!call.contains("npu"), "call site passes an NPU handle");
    }

    #[test]
    fn a_recall_fire_on_burst_t_is_stamped_on_that_same_pass() {
        use feagi_npu_burst_engine::{FIRE_KIND_ASSOCIATIVE_RECALL, FIRE_KIND_CHAIN_RECALL};
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 20));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let mut ids = rig.active_ids();
        ids.sort_unstable();
        assert_eq!(ids.len(), 2);
        rig.bind_forget(50.0, Some(6));
        let burst = {
            let mut guard = rig.npu.lock().unwrap();
            guard.inject_memory_neuron_to_fcl_with_kind(
                ids[0],
                MEM_IDX,
                1.5,
                FIRE_KIND_CHAIN_RECALL,
            );
            guard.inject_memory_neuron_to_fcl_with_kind(
                ids[1],
                MEM_IDX,
                1.5,
                FIRE_KIND_ASSOCIATIVE_RECALL,
            );
            let burst = guard.process_burst().unwrap().burst;
            drop(guard);
            rig.after_burst(burst);
            burst
        };
        let array = rig.service.memory_neuron_array.lock().unwrap();
        assert_eq!(array.last_recall_burst_of(ids[0]), Some(burst));
        assert_eq!(array.last_recall_burst_of(ids[1]), Some(burst));
    }

    #[test]
    fn forget_window_uses_initial_lifespan_and_not_a_frequency() {
        use feagi_npu_burst_engine::modulator_engine::MemoryForgetCommit;
        let commit = MemoryForgetCommit {
            signal: 1.0,
            explicit_window: None,
            uses_initial_lifespan: true,
        };
        assert_eq!(forget_recency_window(&commit, 7), 7);
        let mixed = MemoryForgetCommit {
            signal: 1.0,
            explicit_window: Some(3),
            uses_initial_lifespan: true,
        };
        assert_eq!(forget_recency_window(&mixed, 9), 9);
        let explicit = MemoryForgetCommit {
            signal: 1.0,
            explicit_window: Some(4),
            uses_initial_lifespan: false,
        };
        assert_eq!(forget_recency_window(&explicit, 9), 4);
    }

    #[test]
    fn full_strength_erases_unmatched_stm_and_leaves_unrecalled_ltm() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 8));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let ids = rig.active_ids();
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.promote_to_longterm_by_id(ids[1]).unwrap();
        }
        rig.bind_forget(100.0, Some(2));
        rig.burst_driving(None, true);
        let left = rig.active_ids();
        assert_eq!(left, vec![ids[1]]);
        let array = rig.service.memory_neuron_array.lock().unwrap();
        assert!(
            array
                .get_memory_neuron_detail(ids[1])
                .unwrap()
                .is_longterm_memory
        );
        assert_eq!(rig.service.get_stats().memory_neurons_demoted, 0);
    }

    #[test]
    fn an_idle_forget_driver_ages_by_one_only() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 8));
        rig.burst(Some(0));
        let id = rig.active_ids()[0];
        rig.bind_forget(100.0, Some(4));
        rig.burst_driving(None, false);
        let life = rig
            .service
            .memory_neuron_array
            .lock()
            .unwrap()
            .get_memory_neuron_detail(id)
            .unwrap()
            .lifespan_current;
        assert_eq!(life, 7);
    }

    #[test]
    fn reward_promotion_is_spared_then_a_later_recall_demotes_it() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 30));
        rig.burst(Some(0));
        let id = rig.active_ids()[0];
        rig.bind_forget(100.0, Some(8));
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.stamp_last_recall_burst(id, 1);
        }
        rig.npu
            .lock()
            .unwrap()
            .mark_reward_consolidated_memory_neuron(id);
        let promoted = rig.burst_driving(None, true);
        {
            let array = rig.service.memory_neuron_array.lock().unwrap();
            assert!(
                array
                    .get_memory_neuron_detail(id)
                    .unwrap()
                    .is_longterm_memory
            );
        }
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.stamp_last_recall_burst(id, promoted);
        }
        rig.burst_driving(None, true);
        let detail = rig
            .service
            .memory_neuron_array
            .lock()
            .unwrap()
            .get_memory_neuron_detail(id)
            .unwrap();
        assert!(!detail.is_longterm_memory);
        assert_eq!(detail.lifespan_current, 1);
        assert_eq!(rig.service.get_stats().memory_neurons_demoted, 1);
        assert!(rig
            .service
            .capture
            .lock()
            .unwrap()
            .areas_marked_dirty()
            .contains(&MEM_IDX));
    }

    #[test]
    fn an_open_piece_member_and_a_fresh_episode_survive_full_strength() {
        use feagi_npu_burst_engine::{CaptureEvent, CaptureEventKind};
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 6));
        rig.burst(Some(0));
        rig.burst(Some(1));
        rig.burst(Some(2));
        let ids = rig.active_ids();
        let open_member = ids[0];
        let episode_member = ids[1];
        let other = ids[2];
        let next = rig.npu.lock().unwrap().get_burst_count() + 1;
        {
            let mut capture = rig.service.capture.lock().unwrap();
            capture.begin_pass(
                next,
                vec![CaptureEvent {
                    area_idx: MEM_IDX,
                    kind: CaptureEventKind::SessionStart,
                    session: 1,
                    piece: 0,
                    burst: next,
                }],
                std::iter::empty(),
                std::collections::HashMap::new(),
            );
            capture.note_state(MEM_IDX, open_member, next);
        }
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            let cfg = cfg(0, LtmEviction::Lru, 6);
            let created = array.create_episode_neuron(
                &[episode_member],
                MEM_IDX,
                next,
                &cfg,
                &std::collections::HashSet::new(),
            );
            assert!(matches!(
                created,
                crate::memory_neuron_array::EpisodeCreate::Created(_)
            ));
        }
        rig.bind_forget(100.0, Some(4));
        rig.burst_driving(None, true);
        let array = rig.service.memory_neuron_array.lock().unwrap();
        assert!(array.is_active_memory_neuron(open_member));
        assert!(array.is_active_memory_neuron(episode_member));
        assert!(!array.is_active_memory_neuron(other));
    }

    #[test]
    fn active_freeze_blocks_forget_loss_and_demotion() {
        use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 8));
        rig.burst(Some(0));
        let id = rig.active_ids()[0];
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.promote_to_longterm_by_id(id).unwrap();
            array.stamp_last_recall_burst(id, 1);
        }
        {
            let guard = rig.npu.lock().unwrap();
            guard.set_modulator_bindings(vec![
                ModulatorBinding {
                    instance_id: "hold".to_string(),
                    kind: feagi_structures::genomic::ModulatorKind::MemoryFreeze,
                    magnitude_percent: 100.0,
                    graded: false,
                    full_scale_potential: 0.0,
                    driver_cortical_idx: DOWNSTREAM_IDX,
                    recency_window_bursts: None,
                },
                ModulatorBinding {
                    instance_id: "fade".to_string(),
                    kind: feagi_structures::genomic::ModulatorKind::MemoryForget,
                    magnitude_percent: 100.0,
                    graded: false,
                    full_scale_potential: 0.0,
                    driver_cortical_idx: DOWNSTREAM_IDX,
                    recency_window_bursts: Some(20),
                },
            ]);
            let mut subs = ahash::AHashMap::new();
            subs.insert(MEM_IDX, vec!["hold".to_string(), "fade".to_string()]);
            guard.set_modulator_area_subscriptions(subs);
        }
        let before = rig.snapshot();
        rig.burst_driving(None, true);
        assert_eq!(rig.snapshot().0, before.0);
        assert_eq!(rig.service.get_stats().memory_neurons_demoted, 0);
    }

    #[test]
    fn omitted_window_matches_the_area_initial_lifespan() {
        let rig = eviction_rig(cfg(0, LtmEviction::Lru, 4));
        rig.burst(Some(0));
        rig.burst(Some(1));
        let ids = rig.active_ids();
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.promote_to_longterm_by_id(ids[0]).unwrap();
            array.promote_to_longterm_by_id(ids[1]).unwrap();
        }
        for _ in 0..6 {
            rig.burst(None);
        }
        rig.bind_forget(100.0, None);
        let burst = rig.burst_driving(None, true);
        let upcoming = burst + 1;
        {
            let mut array = rig.service.memory_neuron_array.lock().unwrap();
            array.stamp_last_recall_burst(ids[0], upcoming - 4);
            array.stamp_last_recall_burst(ids[1], upcoming - 5);
        }
        rig.burst_driving(None, true);
        let array = rig.service.memory_neuron_array.lock().unwrap();
        let inside = array.get_memory_neuron_detail(ids[0]).unwrap();
        let outside = array.get_memory_neuron_detail(ids[1]).unwrap();
        assert!(
            !inside.is_longterm_memory,
            "current-N is inside initial_lifespan"
        );
        assert!(outside.is_longterm_memory, "current-N-1 is outside");
    }
}
