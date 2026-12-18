// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*
 * Copyright 2025 Neuraville Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 */

//! # Complete Rust NPU
//!
//! Integrates all burst processing phases into a single high-performance NPU.
//!
//! ## Architecture
//! ```text
//! ┌─────────────────────────────────────┐
//! │ RustNPU                            │
//! ├─────────────────────────────────────┤
//! │ - NeuronArray                      │
//! │ - SynapseArray                     │
//! │ - FireCandidateList (FCL)          │
//! │ - FireQueue (current & previous)   │
//! │ - FireLedger                       │
//! │ - SynapticPropagationEngine        │
//! └─────────────────────────────────────┘
//!          ↓
//!     process_burst()
//!          ↓
//! Phase 1: Injection → Phase 2: Dynamics → Phase 3: Archival → Phase 5: Cleanup
//! ```

use crate::chain_latency_trace::{emit_area_cortical_fire_detail, emit_chain_latency_trace};
use crate::fire_ledger::FireLedger;
use crate::fire_structures::{
    FireQueue, FiringNeuron, FIRE_KIND_ASSOCIATIVE_RECALL, FIRE_KIND_CHAIN_RECALL,
    FIRE_KIND_EPISODIC_MEMORY, FIRE_KIND_STDP_ELIGIBLE,
};
use crate::fq_sampler::{FQSampler, SamplingMode};
use crate::modulator_engine::ModulatorEngine;
use crate::neural_dynamics::*;
use crate::rate_modulated_leak::RateModulatedLeakRegistry;
use crate::sparse_memory_lif::{
    MemoryAssociativeLifParams, MemoryAssociativeLifParamsByArea, SparseMemoryAssociativeLifStates,
};
use crate::synaptic_propagation::SynapticPropagationEngine;
use ahash::AHashMap;
use ahash::AHashSet;
use feagi_npu_neural::synapse::{
    compute_synaptic_contribution, SYNAPSE_EDGE_ASSOCIATIVE_MEMORY, SYNAPSE_EDGE_SEQUENTIAL_MEMORY,
};
use feagi_npu_neural::types::*;
use feagi_structures::genomic::cortical_area::CorticalID;
use roaring::RoaringBitmap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, error, info, trace, warn};

// Import Runtime trait for generic runtime abstraction
use feagi_npu_runtime::{NeuronStorage, Runtime, SynapseStorage};

// Import StdRuntime only for backward compatibility and tests
#[cfg(test)]
use feagi_npu_runtime::StdRuntime;

/// Type alias for fire queue sample data structure
type FireQueueSample = AHashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>;

/// Key for a cortical mapping A→B (cortical_idx indices).
type CorticalMappingKey = (u32, u32);

/// Boxed predicate for memory-neuron plasticity filters (stored on the NPU).
type MemoryNeuronPredicate = Arc<dyn Fn(u32) -> bool + Send + Sync>;

const WARN_THROTTLE_INTERVAL_MS: u64 = 10_000;
static LAST_PHASE1_SENSORY_WARN_MS: AtomicU64 = AtomicU64::new(0);
static LAST_PHASE1_POWER_WARN_MS: AtomicU64 = AtomicU64::new(0);

/// Append manual authoritative fires using real neuron storage indices and coordinates.
/// Skips neurons already present in `fq` to avoid duplicate queue entries in the same burst.
fn merge_authoritative_fires_into_fire_queue<N, T>(
    fq: &mut FireQueue,
    pending: Vec<(NeuronId, f32)>,
    neuron_storage: &N,
) where
    N: NeuronStorage<Value = T>,
    T: NeuralValue,
{
    if pending.is_empty() {
        return;
    }
    let mut already: AHashSet<u32> = fq.get_all_neuron_ids().into_iter().map(|n| n.0).collect();
    for (nid, mp) in pending {
        if already.contains(&nid.0) {
            continue;
        }
        let idx = nid.0 as usize;
        if idx >= neuron_storage.count() || !neuron_storage.valid_mask()[idx] {
            continue;
        }
        let cortical_idx = neuron_storage.cortical_areas()[idx];
        let cbase = idx * 3;
        let coords = neuron_storage.coordinates();
        if cbase + 2 >= coords.len() {
            continue;
        }
        let x = coords[cbase];
        let y = coords[cbase + 1];
        let z = coords[cbase + 2];
        fq.add_neuron(FiringNeuron {
            neuron_id: nid,
            membrane_potential: mp,
            cortical_idx,
            x,
            y,
            z,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        already.insert(nid.0);
    }
}

fn should_emit_throttled_warning(last_emitted_ms: &AtomicU64, interval_ms: u64) -> bool {
    let now_ms_u128 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let now_ms = u64::try_from(now_ms_u128).unwrap_or(u64::MAX);
    let previous_ms = last_emitted_ms.load(Ordering::Relaxed);
    if now_ms.saturating_sub(previous_ms) < interval_ms {
        return false;
    }
    last_emitted_ms.store(now_ms, Ordering::Relaxed);
    true
}

/// Plasticity mode for a cortical mapping A→B.
///
/// Drives the burst-engine plasticity loop:
/// - `Off`: no weight updates, no eligibility tracking.
/// - `Stdp`: pure correlation-based STDP. Equivalent to the legacy plasticity_flag=true path.
///   Internally implemented via the eligibility-trace machinery with full reset each burst
///   and `R(t)=1`, which preserves legacy STDP numerics.
/// - `RStdp`: reward-modulated STDP. Eligibility traces persist across bursts (decaying with
///   `eligibility_decay_bursts`), and weight commits are gated by
///   `R(t)` = the summed signal of the `synaptic.reward` modulators the mapping subscribes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlasticityMode {
    #[default]
    Off,
    Stdp,
    RStdp,
}

/// How a plastic mapping treats one-sided firing (only one end of a synapse fired in the
/// plasticity window) when updating the eligibility trace `e_ij`.
///
/// - `Decrement` (default): one-sided firing lowers the trace by 1 (the historical behavior).
/// - `Ignore`: one-sided firing leaves the trace unchanged; only co-firing (+1) and decay act.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OneSidedFiring {
    #[default]
    Decrement,
    Ignore,
}

impl OneSidedFiring {
    /// Parses the rule value `"decrement"` or `"ignore"` (case-insensitive).
    pub fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("decrement") {
            Some(Self::Decrement)
        } else if value.eq_ignore_ascii_case("ignore") {
            Some(Self::Ignore)
        } else {
            None
        }
    }

    /// The rule value this variant is stored as.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decrement => "decrement",
            Self::Ignore => "ignore",
        }
    }
}

/// STDP / R-STDP parameters for a plastic cortical mapping A→B.
///
/// Note: New synapse weight from LTP uses `delta_plus_u8()` cast to `f32`; PSP is float-valued.
///
/// For R-STDP, the burst engine maintains a per-synapse eligibility trace `e_ij`, a unitless
/// event count (+1 per co-firing burst, -1 per one-sided-firing burst, decayed each burst), then
/// commits weight as `w_ij += plasticity_eta * R(t) * e_ij * step` at end-of-burst (timing
/// option (a)). `step` is `delta_plus` (LTP) for reward on a co-firing trace and `delta_minus`
/// (LTD) for punishment on a co-firing trace and for reward on a one-sided trace; punishment on
/// a one-sided trace is skipped. `plasticity_eta` defaults to `1.0` and is a separate f32 from
/// the integer LTP/LTD `delta_plus` / `delta_minus` (see `delta_plus_u8`); this gives sub-unit
/// scaling of weight updates, which is useful when the multipliers are stored as `i8`.
/// The wireheading lint enforces that the driver areas of a mapping's reward modulators
/// receive no plastic input, so the policy cannot drive its own reward.
#[derive(Debug, Clone, Copy)]
pub struct StdpMappingParams {
    pub plasticity_window: usize,
    pub plasticity_constant: i64,
    /// Per-event LTP scale factor, multiplied with `plasticity_constant` to form `delta_plus`
    /// (clamped to `u8` for the trace update). Stored as `i8` to match the effective range
    /// (product is always clamped to 255) while keeping the struct compact for RTOS/embedded
    /// targets; JSON layers validate `-128..=127`.
    pub ltp_multiplier: i8,
    /// See `ltp_multiplier` (LTD / `delta_minus` path).
    pub ltd_multiplier: i8,
    pub bidirectional_stdp: bool,
    /// Enables directed associative synaptogenesis without pre-existing synapses.
    pub associative_memory_mapping: bool,
    pub synapse_psp: f32,
    pub synapse_type: SynapseType,
    /// Synaptic delay in bursts (>= 1) stamped on synapses this mapping creates through
    /// associative synaptogenesis. Mirrors the rule's `synaptic_delay_bursts`.
    pub synapse_delay_bursts: u8,
    /// Plasticity mode (Off / Stdp / RStdp). See `PlasticityMode`.
    pub plasticity_mode: PlasticityMode,
    /// Eligibility-trace decay constant in bursts. `0` means "no persistence" (STDP-equivalent
    /// full reset each burst). For R-STDP, typical values are 5-50 bursts depending on the
    /// task's reward latency. Ignored when `plasticity_mode == Off`.
    pub eligibility_decay_bursts: u32,
    /// Upper bound applied to `w_ij` after a positive (potentiating) commit in the unified
    /// plasticity update path. Prevents runaway weight growth under sustained reward when the
    /// integer-valued `delta_plus` and persistent eligibility traces would otherwise compound
    /// without bound (see runaway-PSP postmortem in feagi-mcp/docs/FAQ.md).
    ///
    /// Semantics:
    /// - `f32::INFINITY` (default): no clamp; legacy behaviour preserved.
    /// - Finite, strictly positive: each potentiating commit produces
    ///   `w_ij_new = (w_ij_old + delta_w).min(max_weight)`.
    /// - `NaN`, zero, or negative values are rejected at JSON parse time (BDU layer).
    ///
    /// Negative (depressing) commits are NOT affected by this field; they are still floored at
    /// `0.0` as before, so LTD / punishment can always drive a synapse all the way to zero.
    pub max_weight: f32,
    /// Scales the end-of-burst weight commit in the unified plasticity path:
    /// `w_ij += plasticity_eta * R(t) * e_ij * step` (Stdp: R=1.0; RStdp: R=summed reward
    /// modulators; `e_ij` is an event count and `step` is the LTP or LTD magnitude).
    /// `1.0` preserves the historical magnitude; use `(0, 1]` to slow runaway R-STDP when
    /// integer `ltp`/`ltd` cannot be fractional, complementary to `max_weight`.
    /// Rejected in the BDU at parse time if not finite, `<= 0`, or non-finite/NaN. Omitted
    /// from JSON is treated as `1.0`.
    pub plasticity_eta: f32,
    /// Synaptic modulator group stamped onto this mapping's synapses. `0` means none.
    pub modulation_group: u16,
    /// Effect of one-sided firing on the eligibility trace. See `OneSidedFiring`. Associative
    /// memory mappings never decrement regardless of this setting.
    pub one_sided_firing: OneSidedFiring,
}

impl Default for StdpMappingParams {
    fn default() -> Self {
        Self {
            plasticity_window: 1,
            plasticity_constant: 0,
            ltp_multiplier: 0,
            ltd_multiplier: 0,
            bidirectional_stdp: false,
            associative_memory_mapping: false,
            synapse_psp: 0.0,
            synapse_type: SynapseType::Excitatory,
            synapse_delay_bursts: 1,
            plasticity_mode: PlasticityMode::Off,
            eligibility_decay_bursts: 0,
            max_weight: f32::INFINITY,
            plasticity_eta: 1.0,
            modulation_group: 0,
            one_sided_firing: OneSidedFiring::Decrement,
        }
    }
}

impl StdpMappingParams {
    pub fn delta_plus_u8(&self) -> u8 {
        let delta = self
            .plasticity_constant
            .saturating_mul(self.ltp_multiplier as i64);
        delta.clamp(0, u8::MAX as i64) as u8
    }

    pub fn delta_minus_u8(&self) -> u8 {
        let delta = self
            .plasticity_constant
            .saturating_mul(self.ltd_multiplier as i64);
        delta.clamp(0, u8::MAX as i64) as u8
    }

    /// Multiplicative trace-decay factor applied each burst BEFORE the new co-fire delta is
    /// added. For `eligibility_decay_bursts == 0` the trace is fully reset (STDP semantics).
    /// For `>0`, returns `exp(-1 / decay_bursts)`.
    pub fn trace_decay_factor(&self) -> f32 {
        if self.eligibility_decay_bursts == 0 {
            0.0
        } else {
            (-1.0_f32 / self.eligibility_decay_bursts as f32).exp()
        }
    }

    /// Whether plasticity is active for this mapping (either STDP or R-STDP).
    pub fn is_plastic(&self) -> bool {
        !matches!(self.plasticity_mode, PlasticityMode::Off)
    }
}

/// Burst processing result
#[derive(Debug, Clone)]
pub struct BurstResult {
    /// Neurons that fired this burst
    pub fired_neurons: Vec<NeuronId>,

    /// Number of neurons that fired
    pub neuron_count: usize,

    /// Burst number
    pub burst: u64,

    /// Fire queue sample (for visualization/motor, built while lock is held)
    /// This avoids needing to acquire NPU lock again in burst loop
    pub fire_queue_sample: Option<FireQueueSample>,

    /// Performance metrics
    pub power_injections: usize,
    pub synaptic_injections: usize,
    pub neurons_processed: usize,
    pub neurons_in_refractory: usize,
}

/// Complete Rust Neural Processing Unit with Fine-Grained Locking
///
/// ## Generic Type Parameters
///
/// - **R: Runtime**: The runtime implementation (StdRuntime, EmbeddedRuntime, CudaRuntime, etc.)
/// - **T: NeuralValue**: The numeric type for membrane potentials, thresholds, and resting potentials
///   - `f32`: 32-bit floating point (default, highest precision)
///   - `INT8Value`: 8-bit integer (memory efficient, 42% memory reduction)
///   - `f16`: 16-bit floating point (future, GPU-optimized)
/// - **B: ComputeBackend**: The compute backend (CPUBackend, CUDABackend, WGPUBackend, etc.)
///
/// ## Locking Strategy (Performance-Critical)
///
/// This structure uses fine-grained locking to enable concurrent operations:
///
/// - **RwLock<R::NeuronStorage<T>>**: Multiple readers (burst processing reads many neurons),
///   exclusive writer (neurogenesis, parameter updates)
/// - **RwLock<R::SynapseStorage>**: Multiple readers (burst processing reads synapses),
///   exclusive writer (synaptogenesis, plasticity)
/// - **Mutex<FireStructures>**: Exclusive access (FCL clear, FQ swap, sensory injection)
/// - **AtomicU64**: Lock-free stats (burst_count, neuron_count, etc.)
///
/// ## Benefits
///
/// - Sensory injection locks only fire structures, not neurons/synapses
/// - Burst processing can read neurons while sensory data is being injected
/// - Visualization can sample fire queue without blocking burst processing
/// - Stats queries never block any operation
/// - No dynamic dispatch (backend is monomorphized at compile time)
///
/// ## Multi-Core Performance
///
/// With 30 Hz burst rate + 30 FPS video injection:
/// - **Before**: All operations serialized on one mutex (API unresponsive)
/// - **After**: Concurrent sensory injection + burst processing + API queries
pub struct RustNPU<
    R: Runtime,
    T: NeuralValue,
    B: crate::backend::ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>,
> {
    // Runtime (provides platform-specific storage)
    #[allow(dead_code)]
    runtime: std::sync::Arc<R>,

    // Core data structures (RwLock: many readers, one writer)
    pub(crate) neuron_storage: std::sync::RwLock<R::NeuronStorage<T>>,
    pub(crate) synapse_storage: std::sync::RwLock<R::SynapseStorage>,

    // Fire structures (Mutex: exclusive access for FCL/FQ operations)
    pub(crate) fire_structures: std::sync::Mutex<FireStructures>,

    // Cortical area mapping (RwLock: frequent reads, rare writes)
    pub(crate) area_id_to_name: std::sync::RwLock<AHashMap<u32, String>>,

    // Propagation engine (RwLock: burst reads, rare updates)
    pub(crate) propagation_engine: std::sync::RwLock<SynapticPropagationEngine>,

    // STDP configuration/index (RwLock: burst reads, rare writes on genome/mapping updates)
    pub(crate) stdp_mappings: std::sync::RwLock<AHashMap<CorticalMappingKey, StdpMappingParams>>,
    pub(crate) stdp_mapping_index: std::sync::RwLock<AHashMap<CorticalMappingKey, Vec<usize>>>,
    /// Brain-instance learning-freeze switches (runtime state, saved with the connectome, not
    /// the genome). A frozen mapping skips the whole plasticity pass: no trace update, no
    /// weight commit, no associative synthesis. A frozen memory area takes no part in
    /// learning: mappings into and out of it are skipped and its neurons keep their snapshot.
    pub(crate) learning_frozen_mappings:
        std::sync::RwLock<std::collections::HashSet<CorticalMappingKey>>,
    pub(crate) learning_frozen_areas: std::sync::RwLock<std::collections::HashSet<u32>>,

    // Compute backend (Mutex: exclusive access during burst processing)
    // No longer Box<dyn> - monomorphized for better performance
    #[allow(dead_code)]
    pub(crate) backend: std::sync::Mutex<B>,

    // Memory replay: neuron -> replay frames (per memory neuron)
    pub(crate) memory_replay_frames:
        std::sync::RwLock<AHashMap<u32, std::sync::Arc<Vec<MemoryReplayFrame>>>>,
    // Memory replay: (memory area idx, upstream area idx) -> twin area + potential
    pub(crate) memory_replay_twin_map: std::sync::RwLock<AHashMap<(u32, u32), MemoryReplayTarget>>,

    // Atomic stats (lock-free reads)
    burst_count: std::sync::atomic::AtomicU64,

    // Configuration (AtomicU32 for f32 as u32 bits)
    power_amount: std::sync::atomic::AtomicU32, // f32::to_bits()

    // Fatigue state (atomic for lock-free reads during burst injection)
    fatigue_active: std::sync::atomic::AtomicBool,
    /// Cached power neuron ID (core area 1). Updated during neurogenesis.
    power_neuron_id: std::sync::atomic::AtomicU32,

    /// Optional filter for forward memory↔memory associative STDP. When `Some`, both endpoints must
    /// pass (plasticity: typically `is_active`). When `None`, legacy behavior: any co-firing pair in
    /// the memory global id range qualifies without calling plasticity.
    memory_neuron_assoc_predicate: std::sync::RwLock<Option<MemoryNeuronPredicate>>,
    /// Memory-neuron ids whose associative synapse committed reward-gated LTP since the last
    /// drain. The plasticity service drains it each burst and promotes them to long-term
    /// memory (see `apply_stdp_updates_for_burst`). A set, so it stays bounded by the number
    /// of distinct memory neurons even when nothing drains it.
    reward_consolidated_memory_neurons: std::sync::Mutex<AHashSet<u32>>,
    /// Long-term memory predicate (wired by plasticity from memory neuron state). Reciprocal
    /// associative edges are not synthesized in STDP; register a second mapping for B→A if needed.
    memory_neuron_longterm_predicate: std::sync::RwLock<Option<MemoryNeuronPredicate>>,
    /// @cursor:critical-path — only allocated when at least one cortical area enables rate-modulated leak.
    rate_modulated_leak: std::sync::Mutex<RateModulatedLeakRegistry>,
    /// @cursor:critical-path — idle when no modulator bindings and no spike trains are registered.
    modulator_engine: std::sync::Mutex<ModulatorEngine>,
    /// `memory.capture` recording state and `sequential_memory` loop parameters (see
    /// `memory_capture.rs`). Idle for a brain with no capture subscription and no loop.
    memory_capture: std::sync::Mutex<crate::memory_capture::MemoryCaptureState>,

    /// Classifier class pairs checked against this burst's fire queue.
    classifier_error_watches: std::sync::RwLock<Vec<ClassifierErrorWatch>>,
}

/// One class input and the class output created for it.
#[derive(Debug, Clone)]
pub struct ClassifierErrorPair {
    pub input_area_idx: u32,
    pub output_area_idx: u32,
}

/// Error and correct areas plus the class pairs that raise them.
///
/// Each class output is compared with its class input from `answer_delay_bursts` earlier,
/// the time the classifier takes to answer.
#[derive(Debug, Clone)]
pub struct ClassifierErrorWatch {
    pub error_area_idx: u32,
    pub correct_area_idx: Option<u32>,
    pub answer_delay_bursts: u32,
    pub pairs: Vec<ClassifierErrorPair>,
    /// Recent class-input firing per pair, newest last. Filled by the burst loop.
    pub input_history: std::collections::VecDeque<Vec<Vec<(u32, u32, u32)>>>,
}

const POWER_NEURON_UNSET: u32 = u32::MAX;

/// Global id range for plasticity memory neurons (not dense [`NeuronStorage`] indices).
const MEMORY_NEURON_ID_START: u32 = 50_000_000;

/// Fire-related structures grouped together for single mutex
pub(crate) struct FireStructures {
    pub(crate) fire_candidate_list: FireCandidateList,
    pub(crate) current_fire_queue: FireQueue,
    pub(crate) previous_fire_queue: FireQueue,
    pub(crate) fire_ledger: FireLedger,
    /// Episodic-only memory neuron fires (pattern injection path); independent of STDP ledger.
    pub(crate) episodic_memory_fire_ledger: FireLedger,
    pub(crate) fq_sampler: FQSampler,
    pub(crate) pending_sensory_injections: Vec<(NeuronId, f32)>,
    /// Staged memory neuron injections to be applied at the start of the next burst.
    ///
    /// Memory neurons live in a reserved ID range (50_000_000+) and are not present in the
    /// regular `NeuronStorage` array. They are executed via a dedicated forced-fire path
    /// in `neural_dynamics`.
    pub(crate) pending_memory_injections: Vec<(NeuronId, u32, f32, u8)>, // (id, cortical_idx, potential, fire_kind)
    /// Per-burst metadata for memory neuron candidates (id -> cortical_idx).
    /// Populated during Phase 1 from `pending_memory_injections` and cleared each burst.
    pub(crate) memory_candidate_cortical_idx: AHashMap<u32, u32>,
    /// Per-burst fire_kind for staged memory injections (id -> kind). Propagation-sourced memory
    /// candidates omit entries here and default to STDP-eligible in dynamics.
    pub(crate) memory_candidate_fire_kind: AHashMap<u32, u8>,
    /// Per-burst associative PSP sums for memory neuron ids (synapse `SYNAPSE_EDGE_ASSOCIATIVE_MEMORY`).
    pub(crate) memory_associative_fcl_input: AHashMap<u32, f32>,
    /// Sparse associative LIF state (§10); allocated when a neuron first receives associative input.
    pub(crate) sparse_memory_associative_lif: SparseMemoryAssociativeLifStates,
    /// Default LIF parameters per memory `cortical_idx` for the associative path.
    pub(crate) memory_associative_lif_params: MemoryAssociativeLifParamsByArea,
    pub(crate) last_fcl_snapshot: Vec<(NeuronId, f32)>,
    /// PSP arrivals keyed by future burst index (see `docs/SYNAPTIC_DELAY_ARCHITECTURE.md`).
    pub(crate) synaptic_arrival_schedule: crate::synaptic_arrival_schedule::SynapticArrivalSchedule,
    /// Scheduled replay injections (burst target -> twin area coords).
    pub(crate) pending_replay_injections: Vec<ReplayInjection>,
    /// Real storage-backed neuron IDs that must appear in the fire queue this burst (manual force).
    /// Merged after Phase 2 so LIF/refractory/excitability do not apply.
    pub(crate) pending_authoritative_fq: Vec<(NeuronId, f32)>,
    /// Chain replay state of `sequential_memory` loops: lockout, chain head, visited set, ranked
    /// successors. Transient or derived; idle for a brain with no loop and no recording.
    pub(crate) replay_chains: crate::memory_chain::ReplayChains,
}

/// Replay frame captured from upstream activity for memory replay.
#[derive(Debug, Clone)]
pub struct MemoryReplayFrame {
    pub offset: u32,
    pub upstream_area_idx: u32,
    pub coords: Vec<(u32, u32, u32)>,
    /// Per-coordinate membrane potentials for MP-aware replay.
    /// When Some, replay injects each coordinate at its stored potential.
    /// When None, replay force-fires the stored coordinates (pattern-only).
    pub membrane_potentials: Option<Vec<f32>>,
}

#[derive(Debug, Clone)]
pub(crate) struct MemoryReplayTarget {
    twin_area_idx: u32,
    potential: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct ReplayInjection {
    target_burst: u64,
    twin_area_idx: u32,
    coords: Vec<(u32, u32, u32)>,
    /// Pattern-only force-fire vs MP-aware per-coordinate injection.
    potentials: ReplayPotentialMode,
}

/// How twin-area replay is applied on the scheduled burst.
#[derive(Debug, Clone)]
pub(crate) enum ReplayPotentialMode {
    /// Pattern-only replay: force-fire each stored coord, bypassing LIF/threshold.
    ForceFire,
    /// MP-aware replay: inject stored per-coordinate potentials through LIF.
    PerCoordinate(Vec<f32>),
    /// Force-fire each coord with exactly its potential, bypassing LIF/threshold.
    /// The fire queue, fire ledger, and `mp_driven_psp` all see that exact value.
    ForceFireWithPotentials(Vec<f32>),
}

/// Potentials written onto the twin when a memory neuron fires.
///
/// Stored per-coordinate values stay the MP-learning replay. Pattern-only replay
/// force-fires unless the memory area has `mp_driven_psp`, in which case every
/// replayed coordinate carries that neuron's firing membrane potential.
fn replay_potentials_for_frame(
    frame: &MemoryReplayFrame,
    firing_membrane_potential: f32,
    mp_driven_psp: bool,
) -> ReplayPotentialMode {
    if mp_driven_psp && frame.membrane_potentials.is_none() {
        return ReplayPotentialMode::ForceFireWithPotentials(vec![
            firing_membrane_potential;
            frame.coords.len()
        ]);
    }
    match &frame.membrane_potentials {
        Some(mps) => ReplayPotentialMode::PerCoordinate(mps.clone()),
        None => ReplayPotentialMode::ForceFire,
    }
}

impl<
        R: Runtime,
        T: NeuralValue,
        B: crate::backend::ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>,
    > RustNPU<R, T, B>
{
    /// Create a new Rust NPU with specified capacities
    ///
    /// # Type Parameters
    /// - `R: Runtime`: Runtime implementation (StdRuntime, EmbeddedRuntime, etc.)
    /// - `T: NeuralValue`: Numeric type for membrane potentials (f32, INT8Value, etc.)
    /// - `B: ComputeBackend`: Compute backend implementation (CPUBackend, CUDABackend, etc.)
    ///
    /// # Arguments
    /// * `runtime` - Runtime implementation providing storage
    /// * `backend` - Compute backend for processing
    /// * `neuron_capacity` - Maximum number of neurons
    /// * `synapse_capacity` - Maximum number of synapses
    /// * `fire_ledger_window` - Fire ledger history window size
    pub fn new(
        runtime: R,
        backend: B,
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        // Create storage using runtime
        let neuron_storage = runtime
            .create_neuron_storage(neuron_capacity)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Failed to create neuron storage: {:?}", e))
            })?;
        let synapse_storage = runtime
            .create_synapse_storage(synapse_capacity)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Failed to create synapse storage: {:?}", e))
            })?;

        Ok(Self {
            runtime: std::sync::Arc::new(runtime),
            neuron_storage: std::sync::RwLock::new(neuron_storage),
            synapse_storage: std::sync::RwLock::new(synapse_storage),
            fire_structures: std::sync::Mutex::new(FireStructures {
                fire_candidate_list: FireCandidateList::new(),
                current_fire_queue: FireQueue::new(),
                previous_fire_queue: FireQueue::new(),
                fire_ledger: FireLedger::new(fire_ledger_window),
                episodic_memory_fire_ledger: FireLedger::new(fire_ledger_window),
                fq_sampler: FQSampler::new(1000.0, SamplingMode::Unified),
                pending_sensory_injections: Vec::with_capacity(10000),
                pending_memory_injections: Vec::with_capacity(1024),
                memory_candidate_cortical_idx: AHashMap::new(),
                memory_candidate_fire_kind: AHashMap::new(),
                memory_associative_fcl_input: AHashMap::new(),
                sparse_memory_associative_lif: AHashMap::new(),
                memory_associative_lif_params: AHashMap::new(),
                last_fcl_snapshot: Vec::new(),
                synaptic_arrival_schedule:
                    crate::synaptic_arrival_schedule::SynapticArrivalSchedule::default(),
                pending_replay_injections: Vec::new(),
                pending_authoritative_fq: Vec::with_capacity(256),
                replay_chains: Default::default(),
            }),
            area_id_to_name: std::sync::RwLock::new(AHashMap::new()),
            propagation_engine: std::sync::RwLock::new(SynapticPropagationEngine::new()),
            stdp_mappings: std::sync::RwLock::new(AHashMap::new()),
            stdp_mapping_index: std::sync::RwLock::new(AHashMap::new()),
            learning_frozen_mappings: std::sync::RwLock::new(std::collections::HashSet::new()),
            learning_frozen_areas: std::sync::RwLock::new(std::collections::HashSet::new()),
            backend: std::sync::Mutex::new(backend),
            memory_replay_frames: std::sync::RwLock::new(AHashMap::new()),
            memory_replay_twin_map: std::sync::RwLock::new(AHashMap::new()),
            burst_count: std::sync::atomic::AtomicU64::new(0),
            power_amount: std::sync::atomic::AtomicU32::new(1.0f32.to_bits()),
            fatigue_active: std::sync::atomic::AtomicBool::new(false),
            power_neuron_id: std::sync::atomic::AtomicU32::new(POWER_NEURON_UNSET),
            memory_neuron_assoc_predicate: std::sync::RwLock::new(None),
            reward_consolidated_memory_neurons: std::sync::Mutex::new(AHashSet::new()),
            memory_neuron_longterm_predicate: std::sync::RwLock::new(None),
            rate_modulated_leak: std::sync::Mutex::new(RateModulatedLeakRegistry::default()),
            modulator_engine: std::sync::Mutex::new(ModulatorEngine::default()),
            memory_capture: std::sync::Mutex::new(Default::default()),
            classifier_error_watches: std::sync::RwLock::new(Vec::new()),
        })
    }
}

// Test helper methods (only in test builds)
#[cfg(test)]
impl RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend> {
    /// Create a CPU-only NPU for testing with f32 precision (convenience method)
    pub fn new_cpu_only(
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Self {
        use crate::backend::CPUBackend;
        use feagi_npu_runtime::StdRuntime;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();

        Self::new(
            runtime,
            backend,
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )
        .expect("Failed to create test NPU")
    }
}

#[cfg(test)]
impl RustNPU<feagi_npu_runtime::StdRuntime, INT8Value, crate::backend::CPUBackend> {
    /// Create a CPU-only NPU for testing with INT8 precision (convenience method)
    pub fn new_cpu_only(
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Self {
        use crate::backend::CPUBackend;
        use feagi_npu_runtime::StdRuntime;

        let runtime = StdRuntime;
        let backend = CPUBackend::new();

        Self::new(
            runtime,
            backend,
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )
        .expect("Failed to create test NPU")
    }
}

// Backward compatibility: StdRuntime with f32 and CPUBackend
// This is DEPRECATED and only provided for backward compatibility.
// New code should use the generic `RustNPU::new()` and pass the runtime explicitly.
#[cfg(test)]
impl RustNPU<StdRuntime, f32, crate::backend::CPUBackend> {
    /// Create a new Rust NPU with StdRuntime, f32, and CPU backend (backward compatible)
    ///
    /// # Deprecation Notice
    /// This method is DEPRECATED. Use the generic `RustNPU::new()` instead:
    ///
    /// ```ignore
    /// use feagi_npu_runtime::StdRuntime;
    /// use feagi_npu_burst_engine::RustNPU;
    ///
    /// let runtime = StdRuntime::new();
    /// let backend = CPUBackend::new();
    /// let npu = RustNPU::new(runtime, backend, 1000, 10000, 20)?;
    /// ```
    pub fn new_std_cpu(
        neuron_capacity: usize,
        synapse_capacity: usize,
        fire_ledger_window: usize,
    ) -> Result<Self> {
        let backend = crate::backend::CPUBackend::new();
        Self::new(
            StdRuntime::new(),
            backend,
            neuron_capacity,
            synapse_capacity,
            fire_ledger_window,
        )
    }
}

impl<
        R: Runtime,
        T: NeuralValue,
        B: crate::backend::ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>,
    > RustNPU<R, T, B>
{
    /// Set power injection amount (lock-free atomic operation)
    pub fn set_power_amount(&self, amount: f32) {
        self.power_amount
            .store(amount.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Get power injection amount (lock-free atomic operation)
    pub fn get_power_amount(&self) -> f32 {
        f32::from_bits(self.power_amount.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Set fatigue active state (lock-free atomic operation)
    pub fn set_fatigue_active(&self, active: bool) {
        self.fatigue_active
            .store(active, std::sync::atomic::Ordering::Release);
    }

    /// Get fatigue active state (lock-free atomic operation)
    pub fn is_fatigue_active(&self) -> bool {
        self.fatigue_active
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Get burst count (lock-free atomic operation)
    pub fn get_burst_count(&self) -> u64 {
        self.burst_count.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Reset all runtime state so a new genome can be loaded cleanly.
    ///
    /// This clears neuron/synapse storage and all derived runtime caches/indexes while
    /// preserving allocated capacities to avoid repeated large allocations between reloads.
    pub fn reset_for_new_genome(&mut self) -> Result<()> {
        let neuron_capacity = self.neuron_storage.read().unwrap().capacity();
        let synapse_capacity = self.synapse_storage.read().unwrap().capacity();

        let new_neuron_storage = self
            .runtime
            .create_neuron_storage(neuron_capacity)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Failed to reset neuron storage: {:?}", e))
            })?;
        let new_synapse_storage = self
            .runtime
            .create_synapse_storage(synapse_capacity)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Failed to reset synapse storage: {:?}", e))
            })?;

        {
            let mut neurons = self.neuron_storage.write().unwrap();
            *neurons = new_neuron_storage;
        }
        {
            let mut synapses = self.synapse_storage.write().unwrap();
            *synapses = new_synapse_storage;
        }

        let fire_ledger_capacity_hint = {
            let fire_structures = self.fire_structures.lock().unwrap();
            fire_structures
                .fire_ledger
                .get_tracked_windows()
                .iter()
                .map(|(_, window)| *window)
                .max()
                .unwrap_or(16)
                .max(
                    fire_structures
                        .episodic_memory_fire_ledger
                        .get_tracked_windows()
                        .iter()
                        .map(|(_, window)| *window)
                        .max()
                        .unwrap_or(0),
                )
        };

        {
            let mut fire_structures = self.fire_structures.lock().unwrap();
            *fire_structures = FireStructures {
                fire_candidate_list: FireCandidateList::new(),
                current_fire_queue: FireQueue::new(),
                previous_fire_queue: FireQueue::new(),
                fire_ledger: FireLedger::new(fire_ledger_capacity_hint),
                episodic_memory_fire_ledger: FireLedger::new(fire_ledger_capacity_hint),
                fq_sampler: FQSampler::new(1000.0, SamplingMode::Unified),
                pending_sensory_injections: Vec::with_capacity(10000),
                pending_memory_injections: Vec::with_capacity(1024),
                memory_candidate_cortical_idx: AHashMap::new(),
                memory_candidate_fire_kind: AHashMap::new(),
                memory_associative_fcl_input: AHashMap::new(),
                sparse_memory_associative_lif: AHashMap::new(),
                memory_associative_lif_params: AHashMap::new(),
                last_fcl_snapshot: Vec::new(),
                synaptic_arrival_schedule:
                    crate::synaptic_arrival_schedule::SynapticArrivalSchedule::default(),
                pending_replay_injections: Vec::new(),
                pending_authoritative_fq: Vec::with_capacity(256),
                replay_chains: Default::default(),
            };
        }

        self.area_id_to_name.write().unwrap().clear();
        *self.propagation_engine.write().unwrap() = SynapticPropagationEngine::new();
        self.stdp_mappings.write().unwrap().clear();
        self.stdp_mapping_index.write().unwrap().clear();
        self.learning_frozen_mappings.write().unwrap().clear();
        self.learning_frozen_areas.write().unwrap().clear();
        self.memory_replay_frames.write().unwrap().clear();
        self.memory_replay_twin_map.write().unwrap().clear();
        self.burst_count
            .store(0, std::sync::atomic::Ordering::SeqCst);
        self.fatigue_active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.power_neuron_id
            .store(POWER_NEURON_UNSET, std::sync::atomic::Ordering::SeqCst);
        *self.memory_neuron_assoc_predicate.write().unwrap() = None;
        *self.memory_neuron_longterm_predicate.write().unwrap() = None;
        // Registry holds neuron storage indices, which this reset invalidates.
        self.rate_modulated_leak.lock().unwrap().clear();
        // Cached modulator baselines describe the old neurons: drop them without restoring.
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .clear_baselines();
        // Loops, caps and sessions belong to the previous genome; the new one registers its own.
        self.memory_capture
            .lock()
            .expect("memory capture lock")
            .clear_all();

        Ok(())
    }

    /// Register optional forward filter; `None` restores legacy permissive memory↔memory STDP.
    pub fn set_memory_neuron_assoc_predicate(&self, pred: Option<MemoryNeuronPredicate>) {
        *self.memory_neuron_assoc_predicate.write().unwrap() = pred;
    }

    /// Set LTM predicate for plasticity-backed state (see field docs).
    pub fn set_memory_neuron_longterm_predicate(&self, pred: Option<MemoryNeuronPredicate>) {
        *self.memory_neuron_longterm_predicate.write().unwrap() = pred;
    }

    /// Increment burst count (lock-free atomic operation)
    fn increment_burst_count(&self) -> u64 {
        self.burst_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1
    }

    /// Add a neuron to the NPU (LIF model with genome leak only)
    #[allow(clippy::too_many_arguments)]
    pub fn add_neuron(
        &mut self,
        threshold: T,          // Quantized threshold
        threshold_limit: T,    // Quantized threshold limit (MAX = no limit, SIMD-friendly encoding)
        leak_coefficient: f32, // Kept as f32 for precision
        constant_leak: f32,    // Charge removed per burst, independent of V (0 disables)
        resting_potential: T,  // Quantized resting potential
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
        let neuron_idx = self
            .neuron_storage
            .write()
            .unwrap()
            .add_neuron(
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
            )
            .map_err(|e| FeagiError::RuntimeError(format!("Failed to add neuron: {:?}", e)))?;

        let neuron_id = NeuronId(neuron_idx as u32);

        // CRITICAL: Add to propagation engine's neuron-to-area mapping
        // Get the cortical ID from the area_id_to_name mapping
        let area_name = self
            .area_id_to_name
            .read()
            .unwrap()
            .get(&cortical_area)
            .ok_or_else(|| {
                FeagiError::ComputationError(format!(
                    "No cortical area registered for index {}",
                    cortical_area
                ))
            })?
            .clone();
        let cortical_id = CorticalID::try_from_base_64(&area_name).map_err(|e| {
            FeagiError::ComputationError(format!(
                "Failed to convert area name '{}' to CorticalID: {}",
                area_name, e
            ))
        })?;
        self.propagation_engine
            .write()
            .unwrap()
            .neuron_to_area
            .insert(neuron_id, cortical_id);

        if cortical_area == 1 {
            self.update_power_neuron_cache(neuron_id);
        }

        Ok(neuron_id)
    }

    fn update_power_neuron_cache(&self, neuron_id: NeuronId) {
        use std::sync::atomic::Ordering;
        let new_id = neuron_id.0;
        let mut current = self.power_neuron_id.load(Ordering::Relaxed);
        loop {
            let next = if current == POWER_NEURON_UNSET || new_id < current {
                new_id
            } else {
                current
            };
            if next == current {
                break;
            }
            match self.power_neuron_id.compare_exchange(
                current,
                next,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }

    /// Batch add neurons (optimized for neurogenesis)
    ///
    /// Creates multiple neurons in a single operation with optimal performance.
    /// This is 50-100x faster than calling add_neuron() in a loop.
    ///
    /// Performance benefits:
    /// - Single function call overhead (vs N calls)
    /// - Single lock acquisition (vs N locks from Python)
    /// - Contiguous SoA memory writes
    /// - Batch propagation engine updates
    ///
    /// Returns: (neuron_ids, failed_indices)
    #[allow(clippy::too_many_arguments)]
    pub fn add_neurons_batch(
        &mut self,
        thresholds: Vec<T>,          // Quantized thresholds
        threshold_limits: Vec<T>, // Quantized threshold limits (MAX = no limit, SIMD-friendly encoding)
        leak_coefficients: Vec<f32>, // Kept as f32 for precision
        constant_leaks: Vec<f32>, // Charge removed per burst, independent of V (0 disables)
        resting_potentials: Vec<T>, // Quantized resting potentials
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
        let n = x_coords.len();

        // Get the starting neuron index before adding neurons
        let start_idx = self.neuron_storage.read().unwrap().count();

        // Call the TRUE batch method on neuron_storage (100-1000x faster!)
        match self.neuron_storage.write().unwrap().add_neurons_batch(
            &thresholds,
            &threshold_limits,
            &leak_coefficients,
            &constant_leaks,
            &resting_potentials,
            &neuron_types,
            &refractory_periods,
            &excitabilities,
            &consecutive_fire_limits,
            &snooze_periods,
            &mp_charge_accumulations,
            &cortical_areas,
            &x_coords,
            &y_coords,
            &z_coords,
        ) {
            Ok(()) => {
                // Generate neuron IDs based on the starting index
                let neuron_ids: Vec<NeuronId> = (start_idx..start_idx + n)
                    .map(|idx| NeuronId(idx as u32))
                    .collect();

                // BULK update propagation engine's neuron-to-area mapping
                // Reserve capacity upfront to minimize rehashing
                use std::time::Instant;
                let prop_start = Instant::now();
                self.propagation_engine
                    .write()
                    .unwrap()
                    .neuron_to_area
                    .reserve(n);
                let reserve_time = prop_start.elapsed();

                let insert_start = Instant::now();
                // Get the cortical ID from the area_id_to_name mapping
                // cortical_areas[i] is a numeric index, we need to look up the actual CorticalID string
                let area_name_map = self.area_id_to_name.read().unwrap();
                for (i, neuron_id) in neuron_ids.iter().enumerate() {
                    if let Some(area_name) = area_name_map.get(&cortical_areas[i]) {
                        if let Ok(cortical_id) = CorticalID::try_from_base_64(area_name) {
                            self.propagation_engine
                                .write()
                                .unwrap()
                                .neuron_to_area
                                .insert(*neuron_id, cortical_id);
                        } else {
                            tracing::error!(
                                "Failed to convert area name '{}' to CorticalID",
                                area_name
                            );
                        }
                    } else {
                        tracing::error!(
                            "No cortical area registered for index {}",
                            cortical_areas[i]
                        );
                    }
                }
                let insert_time = insert_start.elapsed();

                debug!(
                    n,
                    reserve_ns = reserve_time.as_nanos(),
                    inserts_ns = insert_time.as_nanos(),
                    mapping_size = self
                        .propagation_engine
                        .write()
                        .unwrap()
                        .neuron_to_area
                        .len(),
                    "[PROP-ENGINE] Neuron-to-area mapping updated"
                );

                // Cache power neuron ID (cortical_area = 1) for O(1) injection access.
                let mut power_candidate: Option<u32> = None;
                for (i, area_id) in cortical_areas.iter().enumerate() {
                    if *area_id == 1 {
                        let neuron_id = (start_idx + i) as u32;
                        power_candidate = Some(match power_candidate {
                            Some(current) => current.min(neuron_id),
                            None => neuron_id,
                        });
                    }
                }
                if let Some(power_id) = power_candidate {
                    self.update_power_neuron_cache(NeuronId(power_id));
                }

                // ✅ ARCHITECTURE FIX: Return only success COUNT, not full Vec<u32> of IDs
                // Python doesn't need IDs - Rust owns all neuron data!
                // This eliminates expensive PyO3 Vec→list conversion (was 4s bottleneck!)
                (neuron_ids.len() as u32, Vec::new())
            }
            Err(_) => {
                // All failed - return 0 success count and all indices as failed
                (0, (0..n).collect())
            }
        }
    }

    /// Create neurons for a cortical area with uniform properties
    ///
    /// This is the CORRECT architecture - Python passes only scalars, Rust generates everything
    ///
    /// # Arguments
    /// * `cortical_idx` - Cortical area index
    /// * `width` - X dimension
    /// * `height` - Y dimension
    /// * `depth` - Z dimension
    /// * `neurons_per_voxel` - Neurons per spatial position
    /// * `default_threshold` - Base firing threshold at (0,0,0) position
    /// * `threshold_increment_x` - Threshold increment per X position
    /// * `threshold_increment_y` - Threshold increment per Y position
    /// * `threshold_increment_z` - Threshold increment per Z position
    /// * `default_threshold_limit` - Default firing threshold limit (maximum MP to fire, MAX = no limit, SIMD-friendly encoding)
    /// * `default_leak_coefficient` - Default leak `g` (fraction of V lost per burst): `V_t = V_{t-1} * (1 - g) + I_t`, applied lazily as `V * (1 - g)^(t - t_last)` at the next input
    /// * `default_constant_leak` - Default constant leak `c` (charge removed per burst, independent of V, never below 0; 0 disables)
    /// * `default_resting_potential` - Default resting potential
    /// * `default_neuron_type` - Default neuron type
    /// * `default_refractory_period` - Default refractory period
    /// * `default_excitability` - Default excitability
    /// * `default_consecutive_fire_limit` - Default consecutive fire limit
    /// * `default_snooze_period` - Default snooze period
    /// * `default_mp_charge_accumulation` - Default MP charge accumulation flag
    ///
    /// # Returns
    /// * `Ok(count)` - Number of neurons created
    /// * `Err` - If capacity exceeded or other error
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
            0, // z_offset = 0 (start at z=0)
        )
    }

    /// Create neurons for a cortical area with optional z-offset (for batched creation)
    /// z_offset: Starting z-coordinate (allows creating neurons at specific depth layers)
    /// y_offset: Starting y-coordinate (allows creating neurons at specific row ranges)
    /// This enables batched neuron creation that releases the NPU lock between batches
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
    /// This enables fine-grained batched neuron creation that releases the NPU lock frequently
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
        use std::time::Instant;
        let fn_start = Instant::now();

        // Calculate total neurons
        let total_neurons = (width * height * depth * neurons_per_voxel) as usize;

        // Performance diagnostic - only visible with --debug flag
        debug!(
            cortical_idx,
            total_neurons, "[NEUROGENESIS] Creating neurons for cortical area"
        );

        if total_neurons == 0 {
            return Ok(0);
        }

        let alloc_start = Instant::now();
        // ✅ SPATIAL GRADIENT: Calculate thresholds based on (x,y,z) position
        // Base threshold at (0,0,0), incremented by position dot product with increment vector
        // threshold(x,y,z) = base + x*increment_x + y*increment_y + z*increment_z
        let mut thresholds = Vec::with_capacity(total_neurons);
        let mut exact_thresholds = Vec::with_capacity(total_neurons);
        let mut threshold_limits = Vec::with_capacity(total_neurons);

        // Pre-compute if we have spatial gradients
        let has_x_gradient = threshold_increment_x.abs() > f32::EPSILON;
        let has_y_gradient = threshold_increment_y.abs() > f32::EPSILON;
        let has_z_gradient = threshold_increment_z.abs() > f32::EPSILON;
        let has_any_gradient = has_x_gradient || has_y_gradient || has_z_gradient;

        if has_any_gradient {
            // Calculate position-based thresholds (spatial gradient)
            for x in 0..width {
                for y in 0..height {
                    for z in 0..depth {
                        // Calculate threshold for this voxel position (with y_offset and z_offset)
                        let actual_y = y + y_offset;
                        let actual_z = z + z_offset;
                        let threshold_at_pos = default_threshold
                            + (x as f32 * threshold_increment_x)
                            + (actual_y as f32 * threshold_increment_y)
                            + (actual_z as f32 * threshold_increment_z);

                        // Apply to all neurons in this voxel
                        for _ in 0..neurons_per_voxel {
                            exact_thresholds.push(threshold_at_pos);
                            thresholds.push(T::from_f32(threshold_at_pos));
                            // SIMD-friendly encoding: 0.0 means no limit, convert to MAX
                            let threshold_limit = if default_threshold_limit == 0.0 {
                                T::max_value()
                            } else {
                                T::from_f32(default_threshold_limit)
                            };
                            threshold_limits.push(threshold_limit);
                        }
                    }
                }
            }
        } else {
            // Uniform thresholds (no spatial gradient) - faster path
            exact_thresholds.resize(total_neurons, default_threshold);
            thresholds.resize(total_neurons, T::from_f32(default_threshold));
            // SIMD-friendly encoding: 0.0 means no limit, convert to MAX
            let threshold_limit = if default_threshold_limit == 0.0 {
                T::max_value()
            } else {
                T::from_f32(default_threshold_limit)
            };
            threshold_limits.resize(total_neurons, threshold_limit);
        }

        // ✅ SIMD-OPTIMIZED: Fill uniform values with bulk operations (LLVM auto-vectorizes!)
        let leak_coefficients = vec![default_leak_coefficient; total_neurons];
        let constant_leaks = vec![default_constant_leak; total_neurons];
        let resting_potentials = vec![T::from_f32(default_resting_potential); total_neurons];
        let neuron_types = vec![default_neuron_type; total_neurons];
        let refractory_periods = vec![default_refractory_period; total_neurons];
        let excitabilities = vec![default_excitability; total_neurons];
        // SIMD-friendly encoding: 0 means no limit, convert to MAX
        let consecutive_fire_limit = if default_consecutive_fire_limit == 0 {
            u16::MAX
        } else {
            default_consecutive_fire_limit
        };
        let consecutive_fire_limits = vec![consecutive_fire_limit; total_neurons];
        let snooze_periods = vec![default_snooze_period; total_neurons];
        let mp_charge_accumulations = vec![default_mp_charge_accumulation; total_neurons];
        let cortical_areas = vec![cortical_idx; total_neurons];

        // ✅ OPTIMIZED: Pre-size coordinate vectors, fill with direct indexing (no bounds checking!)
        let mut x_coords = vec![0u32; total_neurons];
        let mut y_coords = vec![0u32; total_neurons];
        let mut z_coords = vec![0u32; total_neurons];

        // Generate coordinates in cache-friendly order with direct writes (with y_offset and z_offset)
        let mut idx = 0;
        for x in 0..width {
            for y in 0..height {
                for z in 0..depth {
                    for _ in 0..neurons_per_voxel {
                        x_coords[idx] = x;
                        y_coords[idx] = y + y_offset; // Apply y_offset to actual y-coordinate
                        z_coords[idx] = z + z_offset; // Apply z_offset to actual z-coordinate
                        idx += 1;
                    }
                }
            }
        }
        let alloc_time = alloc_start.elapsed();

        let batch_start = Instant::now();
        let start_idx = self.neuron_storage.read().unwrap().count();
        // Call existing batch creation (already optimized with SIMD)
        let (success_count, failed) = self.add_neurons_batch(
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
        if failed.is_empty() {
            self.write_threshold_charges(start_idx, &exact_thresholds);
        }

        let batch_time = batch_start.elapsed();
        let total_time = fn_start.elapsed();

        // Performance metrics - only visible with --debug flag
        debug!(
            total_neurons,
            alloc_us = alloc_time.as_micros(),
            batch_us = batch_time.as_micros(),
            total_us = total_time.as_micros(),
            "[NEUROGENESIS] Neuron creation timing"
        );

        if !failed.is_empty() {
            let current_count = self.neuron_storage.read().unwrap().count();
            let capacity = self.neuron_storage.read().unwrap().capacity();
            return Err(FeagiError::ComputationError(format!(
                "Failed to create {} neurons (requested: {}, succeeded: {}, current: {}/{} capacity) - NPU CAPACITY EXCEEDED",
                failed.len(),
                total_neurons,
                success_count,
                current_count,
                capacity
            )));
        }

        Ok(success_count)
    }

    /// Add a synapse to the NPU (`edge_flag`: `feagi_npu_neural::synapse` packed flags, e.g.
    /// [`SYNAPSE_EDGE_ASSOCIATIVE_MEMORY`]; use `0` for ordinary edges).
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
        let result = self
            .synapse_storage
            .write()
            .unwrap()
            .add_synapse(
                source.0,
                target.0,
                weight.0,
                psp.0,
                synapse_type as u8,
                edge_flag,
                delay_bursts,
            )
            .map_err(|e| FeagiError::RuntimeError(format!("Failed to add synapse: {:?}", e)))?;

        // NOTE: This does NOT rebuild the synapse index for performance reasons.
        // Callers should call rebuild_synapse_index() once after bulk synapse additions.
        // For single synapse additions in tests, call rebuild_synapse_index() manually.

        Ok(result)
    }

    /// Batch add synapses (SIMD-optimized)
    ///
    /// Creates multiple synapses in a single operation with optimal performance.
    /// This is 50-100x faster than calling add_synapse() in a loop.
    ///
    /// Performance:
    /// - Single function call overhead (vs N calls)
    /// - Contiguous SoA memory writes
    /// - Batch source_index updates
    ///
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
        // Convert NeuronId/Weight types to raw u32/f32 for SynapseArray
        let source_ids: Vec<u32> = sources.iter().map(|n| n.0).collect();
        let target_ids: Vec<u32> = targets.iter().map(|n| n.0).collect();
        let weight_vals: Vec<f32> = weights.iter().map(|w| w.0).collect();
        let psp_vals: Vec<f32> = postsynaptic_potentials.iter().map(|c| c.0).collect();
        let type_vals: Vec<u8> = synapse_types
            .iter()
            .map(|t| match t {
                SynapseType::Excitatory => 0,
                SynapseType::Inhibitory => 1,
            })
            .collect();

        let flags_slice = edge_flags.as_deref();

        self.synapse_storage
            .write()
            .unwrap()
            .add_synapses_batch(
                &source_ids,
                &target_ids,
                &weight_vals,
                &psp_vals,
                &type_vals,
                flags_slice,
                &delay_bursts,
            )
            .map_err(|e| FeagiError::RuntimeError(format!("Failed to add synapses batch: {:?}", e)))
    }

    /// Invalidate every synapse whose source or target is in `neuron_ids`, then rebuild the index.
    ///
    /// Memory-neuron ids sit outside neuron storage, so this scans synapse endpoints directly
    /// instead of a dense mark array indexed by storage slot.
    pub fn remove_synapses_touching_neuron_ids(&mut self, neuron_ids: &[u32]) -> usize {
        if neuron_ids.is_empty() {
            return 0;
        }
        let mut removed = 0usize;
        {
            let mut synapse_storage = self.synapse_storage.write().unwrap();
            for &neuron_id in neuron_ids {
                removed += synapse_storage
                    .remove_synapses_touching_neuron(neuron_id)
                    .unwrap_or(0);
            }
        }
        if removed > 0 {
            self.rebuild_synapse_index();
        }
        removed
    }

    /// Drop stored replay frames for memory neurons that are being reset.
    pub fn clear_memory_replay_frames(&mut self, neuron_ids: &[u32]) {
        if neuron_ids.is_empty() {
            return;
        }
        let mut replay_frames = self.memory_replay_frames.write().unwrap();
        for neuron_id in neuron_ids {
            replay_frames.remove(neuron_id);
        }
    }

    /// Drop sparse associative LIF charge for memory neurons that are being reset.
    pub fn clear_sparse_memory_associative_state(&mut self, neuron_ids: &[u32]) {
        if neuron_ids.is_empty() {
            return;
        }
        let mut fire_structures = self.fire_structures.lock().unwrap();
        for neuron_id in neuron_ids {
            fire_structures
                .sparse_memory_associative_lif
                .remove(neuron_id);
            fire_structures
                .memory_associative_fcl_input
                .remove(neuron_id);
        }
    }

    /// Memory-neuron ids currently mapped into `cortical_idx` for propagation.
    ///
    /// These ids live outside neuron storage. Associative synapses address them
    /// directly, so a reset must discover them from the mapping rather than from
    /// the dense neuron array.
    pub fn dynamic_memory_neuron_ids_in_area(&self, cortical_idx: u32) -> Vec<u32> {
        let Some(cortical_id) = self.cortical_id_for_index(cortical_idx) else {
            return Vec::new();
        };
        let engine = self.propagation_engine.read().unwrap();
        let mut ids: Vec<u32> = engine
            .neuron_to_area
            .iter()
            .filter_map(|(neuron_id, mapped)| {
                if neuron_id.0 >= MEMORY_NEURON_ID_START && *mapped == cortical_id {
                    Some(neuron_id.0)
                } else {
                    None
                }
            })
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Remove propagation mappings for memory neurons in one cortical area.
    ///
    /// Returns how many mappings were removed. Without this, a leftover mapping
    /// lets a surviving or recreated associative synapse place that id back into
    /// the area's fire candidate list.
    pub fn forget_dynamic_memory_neuron_mappings(&mut self, cortical_idx: u32) -> usize {
        let ids = self.dynamic_memory_neuron_ids_in_area(cortical_idx);
        if ids.is_empty() {
            return 0;
        }
        let mut engine = self.propagation_engine.write().unwrap();
        for neuron_id in &ids {
            engine.neuron_to_area.remove(&NeuronId(*neuron_id));
        }
        ids.len()
    }

    /// Drop STDP and episodic firing history, staged injections, and queued fires
    /// for one cortical area.
    ///
    /// `neuron_ids` are the memory and storage ids whose pending PSP and candidate
    /// rows must not survive the reset. The tracked ledger windows stay in place.
    pub fn clear_memory_area_activation_records(&mut self, cortical_idx: u32, neuron_ids: &[u32]) {
        let ids: AHashSet<u32> = neuron_ids.iter().copied().collect();
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures
            .fire_ledger
            .clear_recorded_activity(cortical_idx);
        fire_structures
            .episodic_memory_fire_ledger
            .clear_recorded_activity(cortical_idx);
        fire_structures
            .current_fire_queue
            .remove_cortical_area(cortical_idx);
        fire_structures
            .previous_fire_queue
            .remove_cortical_area(cortical_idx);
        fire_structures
            .pending_memory_injections
            .retain(|(_, area_idx, _, _)| *area_idx != cortical_idx);
        fire_structures
            .pending_replay_injections
            .retain(|replay| replay.twin_area_idx != cortical_idx);
        fire_structures
            .last_fcl_snapshot
            .retain(|(neuron_id, _)| !ids.contains(&neuron_id.0));
        for neuron_id in &ids {
            fire_structures
                .fire_candidate_list
                .remove_candidate(NeuronId(*neuron_id));
            fire_structures
                .sparse_memory_associative_lif
                .remove(neuron_id);
            fire_structures
                .memory_associative_fcl_input
                .remove(neuron_id);
        }
        fire_structures
            .memory_candidate_cortical_idx
            .retain(|neuron_id, area_idx| *area_idx != cortical_idx && !ids.contains(neuron_id));
        let remaining_candidates: AHashSet<u32> = fire_structures
            .memory_candidate_cortical_idx
            .keys()
            .copied()
            .collect();
        fire_structures
            .memory_candidate_fire_kind
            .retain(|neuron_id, _| remaining_candidates.contains(neuron_id));
        fire_structures
            .synaptic_arrival_schedule
            .remove_pending_for_neuron_targets(&ids);
    }

    /// Remove the runtime footprint of individual memory neurons that were deleted or evicted.
    ///
    /// Per-neuron counterpart of the area-wide reset: synapses into and out of each id, its
    /// propagation mapping, replay frames, pending arrivals, staged injections and fire
    /// history. `removals` holds `(cortical_idx, memory_neuron_id)`. Cost is proportional to
    /// the removed neurons' own synapses; no pass over all synapses and no index rebuild
    /// (stale index entries are skipped through the synapse valid mask).
    ///
    /// Returns the number of synapses invalidated.
    pub fn remove_memory_neuron_runtime_state(&mut self, removals: &[(u32, u32)]) -> usize {
        if removals.is_empty() {
            return 0;
        }
        let ids: Vec<u32> = removals.iter().map(|&(_, id)| id).collect();
        let id_set: AHashSet<u32> = ids.iter().copied().collect();
        let mut by_area: AHashMap<u32, Vec<u32>> = AHashMap::new();
        for &(cortical_idx, neuron_id) in removals {
            by_area.entry(cortical_idx).or_default().push(neuron_id);
        }

        let removed = {
            let mut synapse_storage = self.synapse_storage.write().unwrap();
            synapse_storage
                .remove_synapses_touching_memory_neurons(&ids)
                .unwrap_or(0)
        };
        {
            let mut engine = self.propagation_engine.write().unwrap();
            for &neuron_id in &ids {
                engine.synapse_index.remove(&NeuronId(neuron_id));
                engine.neuron_to_area.remove(&NeuronId(neuron_id));
            }
        }
        self.clear_memory_replay_frames(&ids);

        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures
            .synaptic_arrival_schedule
            .remove_pending_for_neuron_targets(&id_set);
        for (cortical_idx, area_ids) in &by_area {
            fire_structures
                .fire_ledger
                .forget_neuron_ids(*cortical_idx, area_ids);
            fire_structures
                .episodic_memory_fire_ledger
                .forget_neuron_ids(*cortical_idx, area_ids);
        }
        fire_structures
            .pending_memory_injections
            .retain(|(neuron_id, _, _, _)| !id_set.contains(&neuron_id.0));
        fire_structures
            .last_fcl_snapshot
            .retain(|(neuron_id, _)| !id_set.contains(&neuron_id.0));
        for &neuron_id in &ids {
            fire_structures
                .fire_candidate_list
                .remove_candidate(NeuronId(neuron_id));
            fire_structures
                .sparse_memory_associative_lif
                .remove(&neuron_id);
            fire_structures
                .memory_associative_fcl_input
                .remove(&neuron_id);
            fire_structures
                .memory_candidate_cortical_idx
                .remove(&neuron_id);
            fire_structures
                .memory_candidate_fire_kind
                .remove(&neuron_id);
        }
        removed
    }

    fn cortical_id_for_index(&self, cortical_idx: u32) -> Option<CorticalID> {
        let area_name = self.get_cortical_area_name(cortical_idx)?;
        CorticalID::try_from_base_64(&area_name).ok()
    }

    /// Remove a synapse by source and target
    ///
    /// Remove a synapse by source and target
    ///
    /// NOTE: This does NOT rebuild the synapse index for performance reasons.
    /// Callers should call rebuild_synapse_index() once after bulk removals.
    /// Until rebuilt, propagation engine will skip deleted synapses via valid_mask check,
    /// but this wastes CPU cycles iterating stale index entries.
    ///
    /// The lookup uses the per-source synapse index (O(out-degree)) and skips invalidated
    /// synapses.
    pub fn remove_synapse(&mut self, source: NeuronId, target: NeuronId) -> bool {
        let idx = self
            .synapse_storage
            .read()
            .unwrap()
            .find_synapse(source.0, target.0);

        if let Some(idx) = idx {
            self.synapse_storage
                .write()
                .unwrap()
                .remove_synapse(idx)
                .map(|_| true)
                .unwrap_or(false)
        } else {
            false
        }
    }

    /// Batch remove all synapses from specified source neurons (SIMD-optimized)
    ///
    /// Performance: 50-100x faster than individual deletions for cortical mapping removal
    /// Returns: number of synapses deleted
    pub fn remove_synapses_from_sources(&mut self, sources: Vec<NeuronId>) -> usize {
        let source_ids: Vec<u32> = sources.iter().map(|n| n.0).collect();
        self.synapse_storage
            .write()
            .unwrap()
            .remove_synapses_from_sources(&source_ids)
            .unwrap_or_else(|e| {
                panic!(
                    "Invariant violation: remove_synapses_from_sources failed (sources={}): {e:?}",
                    source_ids.len()
                )
            })
    }

    /// Number of valid synapses from neurons of `source_area` to neurons of `target_area`.
    pub fn count_synapses_between_areas(&self, source_area: u32, target_area: u32) -> usize {
        let neurons = self.neuron_storage.read().unwrap();
        let synapses = self.synapse_storage.read().unwrap();
        let areas = neurons.cortical_areas();
        let area_of = |neuron: u32| areas.get(neuron as usize).copied();
        (0..synapses.count())
            .filter(|&idx| {
                synapses.valid_mask()[idx]
                    && area_of(synapses.source_neurons()[idx]) == Some(source_area)
                    && area_of(synapses.target_neurons()[idx]) == Some(target_area)
            })
            .count()
    }

    /// Batch remove synapses between source and target neuron sets
    ///
    /// NOTE: This does NOT rebuild the synapse index. Call rebuild_synapse_index() after bulk removals.
    ///
    /// Performs a single pass over synapse storage and removes entries where
    /// source ∈ sources AND target ∈ targets.
    ///
    /// Returns: number of synapses deleted
    pub fn remove_synapses_between(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
    ) -> usize {
        if sources.is_empty() || targets.is_empty() {
            return 0;
        }

        let source_set: AHashSet<u32> = sources.into_iter().map(|n| n.0).collect();
        let target_set: AHashSet<u32> = targets.into_iter().map(|n| n.0).collect();

        let mut synapse_storage = self.synapse_storage.write().unwrap();
        let mut to_remove = Vec::new();
        for idx in 0..synapse_storage.count() {
            if !synapse_storage.valid_mask()[idx] {
                continue;
            }
            if source_set.contains(&synapse_storage.source_neurons()[idx])
                && target_set.contains(&synapse_storage.target_neurons()[idx])
            {
                to_remove.push(idx);
            }
        }

        let mut total_removed = 0usize;
        for idx in to_remove {
            if synapse_storage.remove_synapse(idx).is_ok() {
                total_removed += 1;
            }
        }

        total_removed
    }

    /// Efficiently remove synapses from a set of source neurons to a set of target neurons.
    ///
    /// This is intended for cortical mapping updates/removals where synapses must be pruned
    /// deterministically without destroying other outgoing synapses from the same source area.
    ///
    /// Implementation detail:
    /// - Uses the propagation engine's `synapse_index` to iterate only synapses reachable from
    ///   the given source neurons.
    /// - Marks matching synapses invalid via `valid_mask` (no compaction).
    ///
    /// NOTE: This does NOT rebuild the synapse index. Call `rebuild_synapse_index()` after bulk removals.
    pub fn remove_synapses_from_sources_to_targets(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
    ) -> usize {
        if sources.is_empty() || targets.is_empty() {
            return 0;
        }

        let target_set: AHashSet<u32> = targets.into_iter().map(|n| n.0).collect();

        // Lock order: synapse_storage -> propagation_engine (matches rebuild path to avoid deadlocks)
        let mut synapse_storage = self.synapse_storage.write().unwrap();
        let prop_engine = self.propagation_engine.read().unwrap();

        let mut removed = 0usize;
        for source in sources {
            let Some(indices) = prop_engine.synapse_index.get(&source) else {
                continue;
            };
            for &syn_idx in indices {
                if syn_idx >= synapse_storage.count() {
                    continue;
                }
                if !synapse_storage.valid_mask()[syn_idx] {
                    continue;
                }
                let target = synapse_storage.target_neurons()[syn_idx];
                if target_set.contains(&target) && synapse_storage.remove_synapse(syn_idx).is_ok() {
                    removed += 1;
                }
            }
        }

        removed
    }

    /// Update synapse weight
    ///
    /// The lookup uses the per-source synapse index (O(out-degree)).
    pub fn update_synapse_weight(
        &mut self,
        source: NeuronId,
        target: NeuronId,
        new_weight: SynapticWeight,
    ) -> bool {
        let idx = self
            .synapse_storage
            .read()
            .unwrap()
            .find_synapse(source.0, target.0);

        if let Some(idx) = idx {
            self.synapse_storage
                .write()
                .unwrap()
                .update_weight(idx, new_weight.0)
                .map(|_| true)
                .unwrap_or(false)
        } else {
            false
        }
    }

    /// Set R-STDP eligibility trace for a synapse index.
    ///
    /// Returns `true` when the index exists and the trace is updated.
    pub fn set_synapse_eligibility_trace(&mut self, synapse_idx: usize, trace: f32) -> bool {
        let mut synapse_storage = self.synapse_storage.write().unwrap();
        if synapse_idx >= synapse_storage.count() {
            return false;
        }
        synapse_storage.eligibility_traces_mut()[synapse_idx] = trace;
        true
    }

    /// Set R-STDP eligibility traces for the contiguous synapse indices `start..start + traces.len()`.
    ///
    /// Returns `false` (and writes nothing) when the range exceeds the stored synapse count.
    pub fn set_synapse_eligibility_traces_from(&mut self, start: usize, traces: &[f32]) -> bool {
        let mut synapse_storage = self.synapse_storage.write().unwrap();
        let end = start.saturating_add(traces.len());
        if end > synapse_storage.count() {
            return false;
        }
        synapse_storage.eligibility_traces_mut()[start..end].copy_from_slice(traces);
        true
    }

    /// Read the R-STDP eligibility trace of a synapse index (`None` when out of range).
    pub fn get_synapse_eligibility_trace(&self, synapse_idx: usize) -> Option<f32> {
        let synapse_storage = self.synapse_storage.read().unwrap();
        if synapse_idx >= synapse_storage.count() {
            return None;
        }
        Some(synapse_storage.eligibility_traces()[synapse_idx])
    }

    /// Rebuild indexes after modifications (call after bulk modifications)
    pub fn rebuild_indexes(&mut self) {
        // ZERO-COPY: Pass synapse_storage by reference
        let synapse_storage_read = self.synapse_storage.read().unwrap();
        self.propagation_engine
            .write()
            .unwrap()
            .build_synapse_index(&*synapse_storage_read);
    }

    /// Set neuron to cortical area mapping for propagation engine
    pub fn set_neuron_mapping(&mut self, mapping: AHashMap<NeuronId, CorticalID>) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_neuron_mapping(mapping);
    }

    /// Set mp_driven_psp flags for cortical areas
    /// When enabled for an area, synaptic PSP will be dynamically set from source neuron's membrane potential
    pub fn set_mp_driven_psp_flags(&mut self, flags: AHashMap<CorticalID, bool>) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_mp_driven_psp_flags(flags);
    }

    /// Set mp_driven_psp for a single cortical area (in-place).
    pub fn set_mp_driven_psp_flag(&mut self, cortical_id: CorticalID, enabled: bool) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_mp_driven_psp_flag(cortical_id, enabled);
    }

    /// Set psp_uniform_distribution flags for cortical areas
    /// When false (default): PSP value is divided among all outgoing synapses from the source neuron
    /// When true: Full PSP value is applied to each outgoing synapse
    pub fn set_psp_uniform_distribution_flags(&mut self, flags: AHashMap<CorticalID, bool>) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_psp_uniform_distribution_flags(flags);
    }

    /// Set psp_uniform_distribution for a single cortical area (in-place).
    pub fn set_psp_uniform_distribution_flag(&mut self, cortical_id: CorticalID, enabled: bool) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_psp_uniform_distribution_flag(cortical_id, enabled);
    }

    /// Set configured baseline PSP values for cortical areas.
    ///
    /// These values are used when restoring an area's outgoing synapses on reset.
    pub fn set_postsynaptic_current_flags(&mut self, flags: AHashMap<CorticalID, f32>) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_postsynaptic_current_flags(flags);
    }

    /// Set configured baseline PSP for one cortical area.
    pub fn set_postsynaptic_current_flag(&mut self, cortical_id: CorticalID, postsynaptic: f32) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_postsynaptic_current_flag(cortical_id, postsynaptic);
    }

    /// Set degeneration coefficients for cortical areas.
    ///
    /// Coefficients <= 0 are treated as disabled.
    pub fn set_degeneration_flags(&mut self, flags: AHashMap<CorticalID, f32>) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_degeneration_flags(flags);
    }

    /// Set degeneration coefficient for a single cortical area (in-place).
    ///
    /// Coefficients <= 0 disable degeneration for that area.
    pub fn set_degeneration_flag(&mut self, cortical_id: CorticalID, degeneration: f32) {
        self.propagation_engine
            .write()
            .unwrap()
            .set_degeneration_flag(cortical_id, degeneration);
    }

    // ===== SENSORY INJECTION API =====

    /// Inject sensory neurons into FCL (called from Rust sensory threads)
    /// This is the PRIMARY method for Rust-native sensory injection
    pub fn inject_sensory_batch(&mut self, neuron_ids: &[NeuronId], potential: f32) {
        // 🔍 DEBUG: Log first batch injection
        static FIRST_BATCH_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !FIRST_BATCH_LOGGED.load(std::sync::atomic::Ordering::Relaxed) && !neuron_ids.is_empty()
        {
            debug!(
                "[NPU-INJECT] 🔍 First batch: count={}, potential={}",
                neuron_ids.len(),
                potential
            );
            info!(
                "[NPU-INJECT]    First 5 NeuronIds: {:?}",
                &neuron_ids[0..neuron_ids.len().min(5)]
            );
            info!(
                "[NPU-INJECT]    FCL size before: {}",
                self.fire_structures
                    .lock()
                    .unwrap()
                    .fire_candidate_list
                    .len()
            );
            FIRST_BATCH_LOGGED.store(true, std::sync::atomic::Ordering::Relaxed);
        }

        for &neuron_id in neuron_ids {
            self.fire_structures
                .lock()
                .unwrap()
                .fire_candidate_list
                .add_candidate(neuron_id, potential);
        }

        // 🔍 DEBUG: Log FCL size after first injection
        static FIRST_BATCH_AFTER_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !FIRST_BATCH_AFTER_LOGGED.load(std::sync::atomic::Ordering::Relaxed)
            && !neuron_ids.is_empty()
        {
            info!(
                "[NPU-INJECT]    FCL size after: {}",
                self.fire_structures
                    .lock()
                    .unwrap()
                    .fire_candidate_list
                    .len()
            );
            FIRST_BATCH_AFTER_LOGGED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Stage sensory neurons for next burst (thread-safe, prevents FCL clear race)
    /// XYZP data from agents is staged here and injected AFTER fcl.clear() in Phase 1
    /// NOTE: Prefer inject_sensory_xyzp() for cleaner architecture
    pub fn inject_sensory_with_potentials(&mut self, neurons: &[(NeuronId, f32)]) {
        let mut fire_structures = self.fire_structures.lock().unwrap();
        if let Some(pending) = Some(&mut fire_structures.pending_sensory_injections) {
            // OPTIMIZATION: Reserve capacity to avoid reallocations during extend_from_slice
            // This reduces memory allocations and improves performance for high-frequency sensory streams
            let current_len = pending.len();
            let additional_capacity = neurons.len();
            if pending.capacity() < current_len + additional_capacity {
                pending.reserve(additional_capacity);
            }
            pending.extend_from_slice(neurons);

            // 🔍 DEBUG: Log first staging
            static FIRST_STAGING_LOGGED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !FIRST_STAGING_LOGGED.load(std::sync::atomic::Ordering::Relaxed)
                && !neurons.is_empty()
            {
                info!("[NPU-STAGE] 🎯 Staged {} sensory neurons for next burst (prevents FCL clear race)", neurons.len());
                info!(
                    "[NPU-STAGE]    Queue now has {} pending injections",
                    pending.len()
                );
                FIRST_STAGING_LOGGED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// Get a clone of the FCL for inspection (debugging only)
    pub fn get_fcl_clone(&self) -> FireCandidateList {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_candidate_list
            .clone()
    }

    /// Batch coordinate lookup - converts multiple (x,y,z) coordinates to neuron IDs
    /// Much faster than calling get_neuron_at_coordinates in a loop (1000x speedup for 4410 lookups)
    pub fn batch_get_neuron_ids_from_coordinates(
        &self,
        cortical_area: u32,
        coordinates: &[(u32, u32, u32)],
    ) -> Vec<NeuronId> {
        self.neuron_storage
            .read()
            .unwrap()
            .batch_coordinate_lookup(cortical_area, coordinates)
            .into_iter()
            .filter_map(|opt_idx| opt_idx.map(|idx| NeuronId(idx as u32)))
            .collect()
    }

    /// Batch coordinate lookup preserving indices - returns Option<NeuronId> for each input coordinate
    /// This preserves the index mapping (None if neuron not found at that coordinate)
    pub fn batch_get_neuron_ids_from_coordinates_with_none(
        &self,
        cortical_area: u32,
        coordinates: &[(u32, u32, u32)],
    ) -> Vec<Option<NeuronId>> {
        self.neuron_storage
            .read()
            .unwrap()
            .batch_coordinate_lookup(cortical_area, coordinates)
            .into_iter()
            .map(|opt_idx| opt_idx.map(|idx| NeuronId(idx as u32)))
            .collect()
    }

    /// Get last FCL snapshot (captured before clear in previous burst)
    /// Returns Vec of (NeuronId, potential) pairs
    pub fn get_last_fcl_snapshot(&self) -> Vec<(NeuronId, f32)> {
        self.fire_structures
            .lock()
            .unwrap()
            .last_fcl_snapshot
            .clone()
    }

    /// Get last FCL snapshot (captured before clear in previous burst), including cortical_idx resolution.
    ///
    /// Determinism/strictness:
    /// - Memory neurons are resolved via `memory_candidate_cortical_idx` (they are not in `neuron_storage`).
    /// - Regular neurons are resolved via `neuron_storage` cortical area mapping.
    /// - If any neuron cannot be resolved, this returns an error (no silent fallback to core areas).
    pub fn get_last_fcl_snapshot_with_cortical_idx(
        &self,
    ) -> core::result::Result<Vec<(NeuronId, u32, f32)>, FeagiError> {
        // Clone snapshot + memory map under a single lock so they remain consistent.
        let (snapshot, memory_map) = {
            let fire_structures = self.fire_structures.lock().unwrap();
            (
                fire_structures.last_fcl_snapshot.clone(),
                fire_structures.memory_candidate_cortical_idx.clone(),
            )
        };

        let neuron_storage = self.neuron_storage.read().unwrap();
        let mut out = Vec::with_capacity(snapshot.len());

        for (neuron_id, potential) in snapshot {
            let cortical_idx = if let Some(&idx) = memory_map.get(&neuron_id.0) {
                idx
            } else {
                neuron_storage
                    .get_cortical_area(neuron_id.0 as usize)
                    .ok_or_else(|| {
                        FeagiError::RuntimeError(format!(
                            "Unresolvable neuron cortical area in FCL snapshot: neuron_id={}",
                            neuron_id.0
                        ))
                    })?
            };

            out.push((neuron_id, cortical_idx, potential));
        }

        Ok(out)
    }

    // ===== END SENSORY INJECTION API =====

    // ===== MEMORY NEURON INJECTION API =====

    /// Stage a memory neuron injection to be applied at the start of the next burst.
    ///
    /// Memory neurons are identified by an ID in the reserved memory range (50_000_000+). They are
    /// not stored in the regular neuron array; instead they are force-fired by the dynamics layer.
    pub fn inject_memory_neuron_to_fcl(
        &mut self,
        neuron_id: u32,
        cortical_idx: u32,
        potential: f32,
    ) {
        self.inject_memory_neuron_to_fcl_with_kind(
            neuron_id,
            cortical_idx,
            potential,
            FIRE_KIND_EPISODIC_MEMORY,
        );
    }

    /// Same staging as [`Self::inject_memory_neuron_to_fcl`] but supplies an explicit
    /// [`FiringNeuron::fire_kind`] (default injection uses [`FIRE_KIND_EPISODIC_MEMORY`], which
    /// still feeds the STDP fire ledger for associative plasticity).
    pub fn inject_memory_neuron_to_fcl_with_kind(
        &mut self,
        neuron_id: u32,
        cortical_idx: u32,
        potential: f32,
        fire_kind: u8,
    ) {
        let mut fire_structures = self.fire_structures.lock().unwrap();
        tracing::debug!(
            "[NPU] Staging memory injection: neuron_id={} area_idx={} potential={} fire_kind={}",
            neuron_id,
            cortical_idx,
            potential,
            fire_kind
        );
        fire_structures.pending_memory_injections.push((
            NeuronId(neuron_id),
            cortical_idx,
            potential,
            fire_kind,
        ));
    }

    /// Stage regular cortical-area neurons for guaranteed inclusion in the next burst fire queue.
    ///
    /// Uses real neuron storage indices. Entries are merged into the fire queue after Phase 2,
    /// bypassing LIF, refractory, and excitability so manual stimulation is authoritative.
    pub fn inject_force_fire_by_coordinates(
        &mut self,
        cortical_id: &CorticalID,
        xyzp_data: &[(u32, u32, u32, f32)],
    ) -> usize {
        let cortical_id_str = cortical_id.to_string();
        let cortical_id_base64 = cortical_id.as_base_64();
        let cortical_area = match self.get_cortical_area_id(&cortical_id_str) {
            Some(id) => id,
            None => match self.get_cortical_area_id(&cortical_id_base64) {
                Some(id) => id,
                None => return 0,
            },
        };

        let coords: Vec<(u32, u32, u32)> =
            xyzp_data.iter().map(|(x, y, z, _)| (*x, *y, *z)).collect();
        let neuron_ids = self
            .neuron_storage
            .read()
            .unwrap()
            .batch_coordinate_lookup(cortical_area, &coords);

        let mut fire_structures = self.fire_structures.lock().unwrap();
        let mut injected_count = 0usize;
        for (i, maybe_idx) in neuron_ids.iter().enumerate() {
            let Some(idx) = *maybe_idx else {
                continue;
            };
            let potential = xyzp_data.get(i).map_or(100.0, |(_, _, _, p)| *p);
            if !potential.is_finite() || potential == 0.0 {
                continue;
            }
            fire_structures
                .pending_authoritative_fq
                .push((NeuronId(idx as u32), potential));
            injected_count += 1;
        }
        injected_count
    }

    /// Register a dynamic (non-storage-backed) neuron’s cortical mapping for synaptic propagation.
    ///
    /// Required for memory neuron IDs (50_000_000+) so propagation can resolve source/destination areas.
    pub fn register_dynamic_neuron_mapping(&mut self, neuron_id: u32, cortical_id: CorticalID) {
        let mut engine = self.propagation_engine.write().unwrap();
        engine
            .neuron_to_area
            .insert(NeuronId(neuron_id), cortical_id);
    }

    /// Register replay frames for a memory neuron.
    ///
    /// The replay frames are used to drive the twin cortical area when the memory neuron fires.
    pub fn register_memory_replay_frames(
        &mut self,
        neuron_id: u32,
        frames: Vec<MemoryReplayFrame>,
    ) {
        let mut replay_frames = self.memory_replay_frames.write().unwrap();
        replay_frames.insert(neuron_id, std::sync::Arc::new(frames));
    }

    /// Get stored replay frames for a memory neuron (for EMA averaging on reactivation).
    pub fn get_memory_replay_frames(
        &self,
        neuron_id: u32,
    ) -> Option<std::sync::Arc<Vec<MemoryReplayFrame>>> {
        let replay_frames = self.memory_replay_frames.read().unwrap();
        replay_frames.get(&neuron_id).cloned()
    }

    /// Export all stored replay frames. The service layer keeps LTM ids only.
    pub fn export_memory_replay_frames(&self) -> Vec<(u32, Vec<MemoryReplayFrame>)> {
        let replay_frames = self.memory_replay_frames.read().unwrap();
        let mut exported: Vec<(u32, Vec<MemoryReplayFrame>)> = replay_frames
            .iter()
            .map(|(neuron_id, frames)| (*neuron_id, (**frames).clone()))
            .collect();
        exported.sort_by_key(|(neuron_id, _)| *neuron_id);
        exported
    }

    /// Restore replay frames after connectome apply. Replaces frames for each given neuron id.
    pub fn restore_memory_replay_frames(&mut self, frames: &[(u32, Vec<MemoryReplayFrame>)]) {
        for (neuron_id, neuron_frames) in frames {
            self.register_memory_replay_frames(*neuron_id, neuron_frames.clone());
        }
    }

    /// Query the replay twin registered for one memory/upstream pair.
    pub fn get_memory_twin_mapping(
        &self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
    ) -> Option<(u32, f32)> {
        self.memory_replay_twin_map
            .read()
            .unwrap()
            .get(&(memory_area_idx, upstream_area_idx))
            .map(|target| (target.twin_area_idx, target.potential))
    }

    /// Answer delay (bursts) of each registered classifier error watch, in registration order.
    pub fn classifier_error_watch_answer_delays(&self) -> Vec<u32> {
        self.classifier_error_watches
            .read()
            .unwrap()
            .iter()
            .map(|watch| watch.answer_delay_bursts)
            .collect()
    }

    /// Replace the classifier error watches checked after each burst.
    pub fn set_classifier_error_watches(&self, watches: Vec<ClassifierErrorWatch>) {
        *self.classifier_error_watches.write().unwrap() = watches;
    }

    /// Class output that mismatches its delayed class input, or has more than one firing
    /// neuron, fires the error area next burst. A fully answered burst fires the correct area.
    ///
    /// `process_burst` already holds `fire_structures`. Queue the injection on that
    /// guard. Locking the mutex again deadlocks the burst loop.
    fn schedule_classifier_error_outputs(
        &self,
        fire_queue: &FireQueue,
        burst_count: u64,
        fire_structures: &mut FireStructures,
    ) {
        use feagi_structures::genomic::classifiers::{
            classifier_reports_correct, classifier_reports_error, ClassPairFiring,
        };

        let mut watches = self.classifier_error_watches.write().unwrap();
        if watches.is_empty() {
            return;
        }
        let coords_for = |area_idx: u32| -> Vec<(u32, u32, u32)> {
            fire_queue
                .neurons_by_area
                .get(&area_idx)
                .map(|neurons| {
                    neurons
                        .iter()
                        .map(|neuron| (neuron.x, neuron.y, neuron.z))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut fired_areas: Vec<u32> = Vec::new();
        for watch in watches.iter_mut() {
            let inputs: Vec<Vec<(u32, u32, u32)>> = watch
                .pairs
                .iter()
                .map(|pair| coords_for(pair.input_area_idx))
                .collect();
            watch.input_history.push_back(inputs);
            let keep = watch.answer_delay_bursts as usize + 1;
            while watch.input_history.len() > keep {
                watch.input_history.pop_front();
            }
            if watch.input_history.len() < keep {
                continue;
            }
            let delayed = &watch.input_history[0];
            let pairs: Vec<ClassPairFiring> = watch
                .pairs
                .iter()
                .enumerate()
                .map(|(index, pair)| ClassPairFiring {
                    input_coords: delayed.get(index).cloned().unwrap_or_default(),
                    output_coords: coords_for(pair.output_area_idx),
                })
                .collect();
            if classifier_reports_error(&pairs) {
                fired_areas.push(watch.error_area_idx);
            } else if let Some(correct_area_idx) = watch.correct_area_idx {
                if classifier_reports_correct(&pairs) {
                    fired_areas.push(correct_area_idx);
                }
            }
        }
        drop(watches);
        for error_area_idx in fired_areas {
            fire_structures
                .pending_replay_injections
                .push(ReplayInjection {
                    target_burst: burst_count.saturating_add(1),
                    twin_area_idx: error_area_idx,
                    coords: vec![(0, 0, 0)],
                    potentials: ReplayPotentialMode::ForceFire,
                });
        }
    }

    /// Register the twin cortical area for replay from a memory area and upstream area.
    pub fn register_memory_twin_mapping(
        &mut self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
        twin_area_idx: u32,
        potential: f32,
    ) {
        let mut map = self.memory_replay_twin_map.write().unwrap();
        map.insert(
            (memory_area_idx, upstream_area_idx),
            MemoryReplayTarget {
                twin_area_idx,
                potential,
            },
        );
    }

    /// Queue a class-map stamp or motif replay onto a twin for a future burst.
    pub fn schedule_replay_injection(
        &self,
        target_burst: u64,
        twin_area_idx: u32,
        coords: Vec<(u32, u32, u32)>,
        membrane_potentials: Option<Vec<f32>>,
    ) {
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures
            .pending_replay_injections
            .push(ReplayInjection {
                target_burst,
                twin_area_idx,
                coords,
                potentials: match membrane_potentials {
                    Some(mps) => ReplayPotentialMode::PerCoordinate(mps),
                    None => ReplayPotentialMode::ForceFire,
                },
            });
    }

    /// Queue coords that fire on `target_burst` with exactly `potentials[i]`.
    ///
    /// Used for value-coded maps (e.g. classifier detection twins) where the potential
    /// is the payload and must not be reshaped by threshold, leak, or accumulation.
    pub fn schedule_valued_force_fire(
        &self,
        target_burst: u64,
        area_idx: u32,
        coords: Vec<(u32, u32, u32)>,
        potentials: Vec<f32>,
    ) -> Result<()> {
        if coords.len() != potentials.len() {
            return Err(FeagiError::RuntimeError(format!(
                "valued force-fire needs one potential per coord ({} coords, {} potentials)",
                coords.len(),
                potentials.len()
            )));
        }
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures
            .pending_replay_injections
            .push(ReplayInjection {
                target_burst,
                twin_area_idx: area_idx,
                coords,
                potentials: ReplayPotentialMode::ForceFireWithPotentials(potentials),
            });
        Ok(())
    }

    /// Remove the replay target owned by one memory/upstream cortical-area pair.
    ///
    /// Returns `true` when a runtime replay route was present.
    pub fn unregister_memory_twin_mapping(
        &mut self,
        memory_area_idx: u32,
        upstream_area_idx: u32,
    ) -> bool {
        self.memory_replay_twin_map
            .write()
            .unwrap()
            .remove(&(memory_area_idx, upstream_area_idx))
            .is_some()
    }

    /// Strongest successor of `head` through its live flagged links that has not played yet:
    /// the first of the ranked order, ties (and unranked links) by neuron id. Returns the
    /// target and the link's delay in bursts.
    fn best_chain_successor(
        order: &AHashMap<u32, Vec<u32>>,
        synapse_storage: &impl SynapseStorage,
        propagation_engine: &SynapticPropagationEngine,
        head: u32,
        visited: &AHashSet<u32>,
    ) -> Option<(u32, u32)> {
        let indices = propagation_engine.synapse_index.get(&NeuronId(head))?;
        let mut best: Option<(usize, u32, u32)> = None;
        for &i in indices {
            if i >= synapse_storage.count()
                || !synapse_storage.valid_mask()[i]
                || synapse_storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY == 0
            {
                continue;
            }
            let target = synapse_storage.target_neurons()[i];
            if visited.contains(&target) {
                continue;
            }
            let rank = crate::memory_chain::rank_in(order, head, target);
            let delay = synapse_storage.delay_bursts()[i].max(1) as u32;
            let better = match best {
                None => true,
                Some((best_rank, best_target, _)) => (rank, target) < (best_rank, best_target),
            };
            if better {
                best = Some((rank, target, delay));
            }
        }
        best.map(|(_, target, delay)| (target, delay))
    }

    /// Delay in bursts of the live flagged link `source -> target`, if there is one.
    fn chain_link_delay(
        synapse_storage: &impl SynapseStorage,
        propagation_engine: &SynapticPropagationEngine,
        source: u32,
        target: u32,
    ) -> Option<u32> {
        let indices = propagation_engine.synapse_index.get(&NeuronId(source))?;
        indices.iter().find_map(|&i| {
            (i < synapse_storage.count()
                && synapse_storage.valid_mask()[i]
                && synapse_storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0
                && synapse_storage.target_neurons()[i] == target)
                .then(|| synapse_storage.delay_bursts()[i].max(1) as u32)
        })
    }

    /// Chain replay for one burst, for the areas that have a `sequential_memory` loop or record.
    ///
    /// - A chain is started only by a recall fire of a state that has a successor.
    /// - While a chain runs in an area, every other replay of that area is blocked (lockout),
    ///   window echoes included; the chain's own steps are not.
    /// - While an area records, no new replay of any kind starts in it. A chain that is already
    ///   running keeps stepping and its queued frames play on.
    /// - Several starts in one burst: the lowest neuron id wins, the rest are blocked.
    ///
    /// Blocked fires are left in `replay_chains.suppressed` for the frame scheduler.
    fn memory_chain_pass(
        &self,
        fire_queue: &mut FireQueue,
        burst_count: u64,
        fire_structures: &mut FireStructures,
        propagation_engine: &mut SynapticPropagationEngine,
    ) {
        if !fire_structures.replay_chains.engaged {
            return;
        }
        let chains = &mut fire_structures.replay_chains;
        chains.suppressed.clear();
        chains.stepping.clear();
        // A chain ends at its cap, or when its awaited arrival never came.
        chains.chains.retain(|_, run| {
            burst_count <= run.deadline
                && burst_count.saturating_sub(run.start_burst) <= run.cap_bursts
        });
        let synapse_storage = self.synapse_storage.read().unwrap();
        let mut steps: AHashMap<u32, u32> = AHashMap::new();

        for (area_idx, neurons) in fire_queue.neurons_by_area.iter_mut() {
            let area_idx = *area_idx;
            if neurons.is_empty() || !chains.area_engaged(area_idx) {
                continue;
            }
            // Fires of a chain that is gone (or not awaited) replay nothing.
            let awaited = chains.chains.get(&area_idx).and_then(|run| run.next);
            let arrived = awaited.filter(|next| neurons.iter().any(|n| n.neuron_id.0 == *next));
            // Episode neurons whose whole chain completed this burst (Q1).
            let mut completed: Vec<u32> = Vec::new();

            if let Some(id) = arrived {
                let mut ended = false;
                if let Some(run) = chains.chains.get_mut(&area_idx) {
                    run.visited.insert(id);
                    run.head = id;
                    if run.episode.is_none() {
                        crate::memory_chain::advance_candidates(
                            &chains.episodes,
                            id,
                            &mut run.candidates,
                            &mut completed,
                        );
                        crate::memory_chain::open_candidates(
                            &chains.first_index,
                            &chains.episodes,
                            id,
                            &mut run.candidates,
                            &mut completed,
                        );
                    }
                    // An episode chain follows its member list exactly (no visited set, no
                    // ranking); a state chain takes its strongest unplayed successor.
                    let listed_next = run
                        .episode
                        .as_ref()
                        .map(|list| list.get(run.pos + 1).copied());
                    let next = match listed_next {
                        Some(listed) => {
                            run.pos += 1;
                            listed.and_then(|target| {
                                Self::chain_link_delay(
                                    &*synapse_storage,
                                    propagation_engine,
                                    id,
                                    target,
                                )
                                .map(|delay| (target, delay))
                            })
                        }
                        None => Self::best_chain_successor(
                            &chains.order,
                            &*synapse_storage,
                            propagation_engine,
                            id,
                            &run.visited,
                        ),
                    };
                    match next {
                        Some((target, delay)) => {
                            run.next = Some(target);
                            run.deadline = burst_count + u64::from(delay);
                            steps.insert(id, target);
                            chains.stepping.push((area_idx, id));
                        }
                        None => ended = true,
                    }
                }
                if ended {
                    chains.chains.remove(&area_idx);
                }
                for n in neurons.iter() {
                    if n.neuron_id.0 != id {
                        chains.suppressed.insert(n.neuron_id.0);
                        chains.note_lockout(area_idx, 1);
                    }
                }
                Self::fire_completed_episodes(chains, neurons, area_idx, &completed);
                continue;
            }

            if chains.chains.contains_key(&area_idx) {
                for n in neurons.iter() {
                    chains.suppressed.insert(n.neuron_id.0);
                    chains.note_lockout(area_idx, 1);
                }
                continue;
            }

            // No chain runs. A chain-recall fire that is not awaited replays nothing.
            for n in neurons.iter() {
                if n.fire_kind == FIRE_KIND_CHAIN_RECALL {
                    chains.suppressed.insert(n.neuron_id.0);
                }
            }

            if chains.recording.contains(&area_idx) {
                for n in neurons.iter() {
                    if n.fire_kind != FIRE_KIND_CHAIN_RECALL {
                        chains.suppressed.insert(n.neuron_id.0);
                        // An episode neuron fires at a piece end and replays nothing: it is not
                        // a blocked replay.
                        if !chains.episodes.contains_key(&n.neuron_id.0) {
                            chains.note_recording_block(area_idx, 1);
                        }
                    }
                }
                continue;
            }

            if !chains.loop_areas.contains(&area_idx) {
                continue;
            }
            let mut cues: Vec<u32> = neurons
                .iter()
                .filter(|n| {
                    // Associative recall stays stdp_eligible until some area subscribes to
                    // memory.forget. Both kinds are cues, so a tagged recall still starts a chain.
                    (n.fire_kind == FIRE_KIND_STDP_ELIGIBLE
                        || n.fire_kind == FIRE_KIND_ASSOCIATIVE_RECALL)
                        && n.neuron_id.0 >= MEMORY_NEURON_ID_START
                })
                .map(|n| n.neuron_id.0)
                .collect();
            cues.sort_unstable();
            let loop_params = self
                .memory_capture
                .lock()
                .ok()
                .and_then(|capture| capture.loop_params(area_idx));
            // Q1 fires only through an open loop gate (one-state episodes included).
            let gate_open = loop_params.is_some_and(|params| {
                compute_synaptic_contribution(params.weight, params.psp, params.synapse_type)
                    * propagation_engine.transmission_scale_of_group(params.modulation_group)
                    > 0.0
            });
            let mut started = None;
            for &cue in &cues {
                if let Some(members) = chains.episodes.get(&cue) {
                    // Recall of an episode neuron: the chain begins at its first member and
                    // follows the list. There is no link from the episode neuron, so the first
                    // arrival is scheduled directly, through the loop's gate and gain.
                    let Some(params) = loop_params else {
                        continue;
                    };
                    let psp = compute_synaptic_contribution(
                        params.weight,
                        params.psp,
                        params.synapse_type,
                    ) * propagation_engine
                        .transmission_scale_of_group(params.modulation_group);
                    if members.is_empty() || psp <= 0.0 {
                        continue;
                    }
                    started = Some((
                        cue,
                        members[0],
                        u32::from(params.delay_bursts.max(1)),
                        AHashSet::new(),
                        Some((members.clone(), psp)),
                    ));
                    break;
                }
                let mut visited = AHashSet::new();
                visited.insert(cue);
                if let Some((target, delay)) = Self::best_chain_successor(
                    &chains.order,
                    &*synapse_storage,
                    propagation_engine,
                    cue,
                    &visited,
                ) {
                    started = Some((cue, target, delay, visited, None));
                    break;
                }
            }
            let Some((cue, target, delay, visited, episode)) = started else {
                // No chain starts. A cued state that is a one-state episode still completes it.
                if gate_open {
                    for &cue in &cues {
                        if chains.first_index.contains_key(&cue) {
                            let mut none = Vec::new();
                            crate::memory_chain::open_candidates(
                                &chains.first_index,
                                &chains.episodes,
                                cue,
                                &mut none,
                                &mut completed,
                            );
                            break;
                        }
                    }
                    Self::fire_completed_episodes(chains, neurons, area_idx, &completed);
                }
                continue;
            };
            let mut candidates: Vec<(u32, usize)> = Vec::new();
            if episode.is_none() && gate_open {
                crate::memory_chain::open_candidates(
                    &chains.first_index,
                    &chains.episodes,
                    cue,
                    &mut candidates,
                    &mut completed,
                );
            }
            let cap_bursts = self
                .memory_capture
                .lock()
                .map(|capture| capture.replay_cap_bursts(area_idx))
                .unwrap_or(u64::MAX / 4);
            chains.chains.insert(
                area_idx,
                crate::memory_chain::ChainRun {
                    start_burst: burst_count,
                    cap_bursts,
                    head: cue,
                    next: Some(target),
                    deadline: burst_count + u64::from(delay),
                    visited,
                    episode: episode.as_ref().map(|(list, _)| list.clone()),
                    pos: 0,
                    candidates,
                },
            );
            if let Some((_, psp)) = episode {
                // The episode neuron's own replay fire is a chain-recall fire: it strengthens
                // what it is linked to and creates nothing. Its first member arrives after the
                // loop's delay.
                for n in neurons.iter_mut() {
                    if n.neuron_id.0 == cue {
                        n.fire_kind = FIRE_KIND_CHAIN_RECALL;
                    }
                }
                *fire_structures
                    .synaptic_arrival_schedule
                    .memory_chain_by_arrival_burst
                    .entry(burst_count + u64::from(delay))
                    .or_default()
                    .entry(target)
                    .or_insert(0.0) += psp;
            } else {
                steps.insert(cue, target);
                chains.stepping.push((area_idx, cue));
            }
            for n in neurons.iter() {
                if n.neuron_id.0 != cue {
                    chains.suppressed.insert(n.neuron_id.0);
                    chains.note_lockout(area_idx, 1);
                }
            }
            Self::fire_completed_episodes(chains, neurons, area_idx, &completed);
        }
        if !steps.is_empty() {
            propagation_engine.set_chain_steps(steps);
        }
    }

    /// Q1: fire the episode neurons whose whole chain completed this burst, with the chain-recall
    /// kind. The fire is inert: it never starts a chain (the pass has already handled this
    /// area) and replays nothing.
    fn fire_completed_episodes(
        chains: &mut crate::memory_chain::ReplayChains,
        neurons: &mut Vec<FiringNeuron>,
        area_idx: u32,
        completed: &[u32],
    ) {
        for &e in completed {
            if neurons.iter().any(|n| n.neuron_id.0 == e) {
                continue;
            }
            neurons.push(FiringNeuron {
                neuron_id: NeuronId(e),
                membrane_potential: 1.0,
                cortical_idx: area_idx,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: FIRE_KIND_CHAIN_RECALL,
            });
            chains.suppressed.insert(e);
        }
    }

    fn schedule_memory_replay_from_fire_queue(
        &self,
        fire_queue: &FireQueue,
        burst_count: u64,
        fire_structures: &mut FireStructures,
        propagation_engine: &SynapticPropagationEngine,
    ) {
        if fire_queue.is_empty() {
            return;
        }
        let replay_frames = self.memory_replay_frames.read().unwrap();
        if replay_frames.is_empty() {
            return;
        }
        let twin_map = self.memory_replay_twin_map.read().unwrap();
        if twin_map.is_empty() {
            return;
        }
        // Fires the chain pass blocked this burst (running chain, recording area, same-burst
        // loser). Empty, and never allocated, for a brain with no loop and no recording.
        let suppressed = if fire_structures.replay_chains.engaged {
            std::mem::take(&mut fire_structures.replay_chains.suppressed)
        } else {
            AHashSet::new()
        };

        let mut scheduled = 0usize;
        for (cortical_idx, neurons) in &fire_queue.neurons_by_area {
            // `replay_trigger = "recall_only"`: episodic pattern-match / encoding injections
            // (FIRE_KIND_EPISODIC_MEMORY) do not replay. Associative recall (stdp_eligible, or
            // associative_recall when memory.forget is subscribed) and the legacy force-fire
            // both replay.
            let recall_only = fire_structures
                .memory_associative_lif_params
                .get(cortical_idx)
                .is_some_and(|p| p.replay_recall_only);
            for neuron in neurons {
                if recall_only && neuron.fire_kind == FIRE_KIND_EPISODIC_MEMORY {
                    continue;
                }
                let neuron_id = neuron.neuron_id.0;
                if !suppressed.is_empty() && suppressed.contains(&neuron_id) {
                    continue;
                }
                let frames = match replay_frames.get(&neuron_id) {
                    Some(frames) => frames,
                    None => continue,
                };
                for frame in frames.iter() {
                    let key = (*cortical_idx, frame.upstream_area_idx);
                    let Some(target) = twin_map.get(&key) else {
                        tracing::debug!(
                            "[NPU] Missing twin mapping for memory_area={} upstream_area={} (neuron_id={})",
                            cortical_idx,
                            frame.upstream_area_idx,
                            neuron_id
                        );
                        continue;
                    };
                    let mp_driven = self
                        .area_emits_firing_membrane_potential(*cortical_idx, propagation_engine);
                    fire_structures
                        .pending_replay_injections
                        .push(ReplayInjection {
                            target_burst: burst_count + frame.offset as u64 + 1,
                            twin_area_idx: target.twin_area_idx,
                            coords: frame.coords.clone(),
                            potentials: replay_potentials_for_frame(
                                frame,
                                neuron.membrane_potential,
                                mp_driven,
                            ),
                        });
                    scheduled += 1;
                }
            }
        }
        if scheduled > 0 {
            tracing::debug!(
                "[NPU] Scheduled {} replay injections from memory firing at burst {}",
                scheduled,
                burst_count
            );
        }
    }

    // ===== POWER INJECTION =====
    // Power neurons are identified by cortical_idx = 1 in the neuron array
    // No separate list needed - single source of truth!

    /// Process a single burst (MAIN METHOD - FINE-GRAINED LOCKING)
    ///
    /// This is the complete neural processing pipeline:
    /// Phase 1: Injection → Phase 2: Dynamics → Phase 3: Archival →
    /// Phase 4: Queue Swap → Phase 5: FQ Sampling → Phase 6: Cleanup
    ///
    /// 🔋 Power neurons are auto-discovered from neuron_storage (cortical_idx = 1)
    ///
    /// ## Fine-Grained Locking Strategy:
    /// - Neuron/synapse arrays: RwLock (concurrent reads during propagation)
    /// - Fire structures: Mutex (exclusive for FCL/FQ operations)
    /// - Burst count: Atomic (lock-free)
    pub fn process_burst(&self) -> Result<BurstResult> {
        let burst_count = self.increment_burst_count();
        let power_amount = self.get_power_amount();
        let burst_start = std::time::Instant::now();

        // Lock neuron/synapse arrays for reading (allows concurrent sensory injection to fire_structures)
        let lock_start = std::time::Instant::now();
        let mut neuron_storage = self.neuron_storage.write().unwrap();
        let mut propagation_engine = self.propagation_engine.write().unwrap();

        // Lock fire structures (FCL, FQ, Fire Ledger)
        let mut fire_structures = self.fire_structures.lock().unwrap();
        let lock_duration = lock_start.elapsed();

        // Phase 1: Injection (power + synaptic propagation + staged sensory)
        // Use CURRENT_fire_queue (which contains fired neurons from the PREVIOUS burst after swap)
        // Note: At burst N start, current_fire_queue contains burst N-1's results (set at end of burst N-1)
        let previous_fq = fire_structures.current_fire_queue.clone();
        // PERFORMANCE + REAL-TIME:
        // Avoid cloning `pending_sensory_injections` (O(n) copy) on every burst.
        // Under dense sensory injection (e.g., diffThreshold=0), this clone can dominate burst time
        // and create visible drift that looks like buffering.
        //
        // Instead, move the staged injections out (preserving capacity) and let Phase 1 drain it.
        // Any injections arriving while the burst loop holds `fire_structures` will already block
        // on the lock; after Phase 1 completes we restore the vector back.
        let mut pending_sensory = Vec::new();
        std::mem::swap(
            &mut pending_sensory,
            &mut fire_structures.pending_sensory_injections,
        );
        let pending_mutex = std::sync::Mutex::new(pending_sensory);

        // Drain scheduled replay injections for this burst (t+offset semantics)
        let mut replay_due = Vec::new();
        if !fire_structures.pending_replay_injections.is_empty() {
            let mut remaining = Vec::with_capacity(fire_structures.pending_replay_injections.len());
            for replay in fire_structures.pending_replay_injections.drain(..) {
                if replay.target_burst == burst_count {
                    replay_due.push(replay);
                } else if replay.target_burst < burst_count {
                    tracing::warn!(
                        "[NPU] Dropping overdue replay injection scheduled for burst {} (current={})",
                        replay.target_burst,
                        burst_count
                    );
                } else {
                    remaining.push(replay);
                }
            }
            fire_structures.pending_replay_injections = remaining;
        }
        if !replay_due.is_empty() {
            let mut staged = pending_mutex.lock().unwrap();
            let mut total_replay_candidates = 0usize;
            for replay in replay_due.into_iter() {
                let neuron_ids =
                    neuron_storage.batch_coordinate_lookup(replay.twin_area_idx, &replay.coords);
                match &replay.potentials {
                    ReplayPotentialMode::ForceFire => {
                        for idx in neuron_ids.into_iter().flatten() {
                            fire_structures
                                .pending_authoritative_fq
                                .push((NeuronId(idx as u32), 1.0));
                            total_replay_candidates += 1;
                        }
                    }
                    ReplayPotentialMode::PerCoordinate(mps) => {
                        for (i, opt_idx) in neuron_ids.into_iter().enumerate() {
                            if let Some(idx) = opt_idx {
                                let mp = mps.get(i).copied().unwrap_or(1.0);
                                staged.push((NeuronId(idx as u32), mp));
                                total_replay_candidates += 1;
                            }
                        }
                    }
                    ReplayPotentialMode::ForceFireWithPotentials(mps) => {
                        for (opt_idx, mp) in neuron_ids.into_iter().zip(mps.iter()) {
                            if let Some(idx) = opt_idx {
                                fire_structures
                                    .pending_authoritative_fq
                                    .push((NeuronId(idx as u32), *mp));
                                total_replay_candidates += 1;
                            }
                        }
                    }
                }
            }
            tracing::debug!(
                "[NPU] Staged {} replay candidates for burst {}",
                total_replay_candidates,
                burst_count
            );
        }

        // Drain staged memory neuron injections (t+1 semantics)
        let mut pending_memory = Vec::new();
        std::mem::swap(
            &mut pending_memory,
            &mut fire_structures.pending_memory_injections,
        );
        // A chain replay runs in an area: a recall cue for that area is held back and dropped,
        // not queued. Live encoding (episodic fires) is never held back.
        if !fire_structures.replay_chains.chains.is_empty() && !pending_memory.is_empty() {
            let mut held_back: Vec<u32> = Vec::new();
            {
                let chains = &fire_structures.replay_chains.chains;
                pending_memory.retain(|(_, area_idx, _, kind)| {
                    let keep = *kind == FIRE_KIND_EPISODIC_MEMORY || !chains.contains_key(area_idx);
                    if !keep {
                        held_back.push(*area_idx);
                    }
                    keep
                });
            }
            for area_idx in held_back {
                fire_structures.replay_chains.note_lockout(area_idx, 1);
            }
        }
        if !pending_memory.is_empty() {
            tracing::debug!(
                "[NPU] Drained {} pending memory injections for burst {}",
                pending_memory.len(),
                burst_count
            );
        }

        let phase1_start = std::time::Instant::now();
        let previous_fcl_snapshot = fire_structures.last_fcl_snapshot.clone();
        let injection_result = {
            let fatigue_active = self
                .fatigue_active
                .load(std::sync::atomic::Ordering::Acquire);
            let power_neuron_id = self
                .power_neuron_id
                .load(std::sync::atomic::Ordering::Acquire);
            let FireStructures {
                fire_candidate_list,
                synaptic_arrival_schedule,
                memory_associative_fcl_input,
                ..
            } = &mut *fire_structures;
            phase1_injection_with_synapses(
                burst_count,
                fire_candidate_list,
                &mut *neuron_storage,
                synaptic_arrival_schedule,
                &previous_fq,
                &previous_fcl_snapshot,
                power_amount,
                &pending_mutex,
                fatigue_active,
                power_neuron_id,
                memory_associative_fcl_input,
            )?
        };
        let phase1_duration = phase1_start.elapsed();
        fire_structures.pending_sensory_injections = pending_mutex.into_inner().unwrap();

        // Apply memory neuron injections after Phase 1 (so they’re not affected by Phase 1 staging logic).
        // These become candidates for Phase 2 and will be force-fired by the dynamics layer.
        fire_structures.memory_candidate_cortical_idx.clear();
        fire_structures.memory_candidate_fire_kind.clear();
        let mut memory_candidate_count = 0usize;
        for (neuron_id, cortical_idx, potential, fire_kind) in pending_memory.drain(..) {
            fire_structures
                .memory_candidate_cortical_idx
                .insert(neuron_id.0, cortical_idx);
            fire_structures
                .memory_candidate_fire_kind
                .insert(neuron_id.0, fire_kind);
            fire_structures
                .fire_candidate_list
                .add_candidate(neuron_id, potential);
            memory_candidate_count += 1;
        }
        if memory_candidate_count > 0 {
            tracing::debug!(
                "[NPU] Applied {} memory candidates for burst {}",
                memory_candidate_count,
                burst_count
            );
        }
        // Chain-replay arrivals (flagged episode links, summed apart from associative PSP): the
        // target becomes a candidate that fires with the chain-recall kind, unless the same
        // burst already stages it with a kind of its own (live encoding keeps its kind).
        if let Some(arrivals) = fire_structures
            .synaptic_arrival_schedule
            .take_chain(burst_count)
        {
            for (id, psp) in arrivals {
                fire_structures
                    .memory_candidate_fire_kind
                    .entry(id)
                    .or_insert(FIRE_KIND_CHAIN_RECALL);
                fire_structures
                    .fire_candidate_list
                    .add_candidate(NeuronId(id), psp);
            }
        }
        // Resolve memory neuron candidates sourced via synaptic propagation.
        // Memory neurons can be targets of associative synapses; ensure they have cortical metadata.
        let mut unresolved_memory_candidates = 0usize;
        let mut resolved_memory_candidates = 0usize;
        let memory_candidates: Vec<NeuronId> = fire_structures
            .fire_candidate_list
            .iter()
            .filter_map(|(neuron_id, _)| {
                (neuron_id.0 >= MEMORY_NEURON_ID_START).then_some(neuron_id)
            })
            .collect();
        for neuron_id in memory_candidates {
            if fire_structures
                .memory_candidate_cortical_idx
                .contains_key(&neuron_id.0)
            {
                continue;
            }
            let cortical_id = propagation_engine.neuron_to_area.get(&neuron_id);
            let cortical_idx = cortical_id
                .and_then(|id| self.get_cortical_area_id(&id.to_string()))
                .or_else(|| cortical_id.and_then(|id| self.get_cortical_area_id(&id.as_base_64())));
            if let Some(cortical_idx) = cortical_idx {
                fire_structures
                    .memory_candidate_cortical_idx
                    .insert(neuron_id.0, cortical_idx);
                resolved_memory_candidates += 1;
            } else {
                unresolved_memory_candidates += 1;
            }
        }
        if resolved_memory_candidates > 0 || unresolved_memory_candidates > 0 {
            tracing::debug!(
                "[NPU] Memory candidates resolved={} unresolved={} burst={}",
                resolved_memory_candidates,
                unresolved_memory_candidates,
                burst_count
            );
        }
        // Restore vector back (empty, but preserves capacity for future injections).
        fire_structures.pending_memory_injections = pending_memory;

        if let Some(area_idx) = trace_fcl_cortical_idx_for_logging() {
            let mut n = 0usize;
            let mut sum = 0f32;
            let mut min_p = f32::INFINITY;
            let mut max_p = f32::NEG_INFINITY;
            for (nid, pot) in fire_structures.fire_candidate_list.iter() {
                let i = nid.0 as usize;
                if i < neuron_storage.count()
                    && neuron_storage.valid_mask()[i]
                    && neuron_storage.cortical_areas()[i] == area_idx
                {
                    n += 1;
                    sum += pot;
                    min_p = min_p.min(pot);
                    max_p = max_p.max(pot);
                }
            }
            if n > 0 {
                tracing::debug!(
                    target: "feagi-npu-trace",
                    burst = burst_count,
                    cortical_idx = area_idx,
                    fcl_candidates_in_area = n,
                    fcl_potential_sum = sum,
                    fcl_potential_min = min_p,
                    fcl_potential_max = max_p,
                    "FCL phase1 (pre-dynamics) aggregate for traced cortical area"
                );
            } else {
                tracing::debug!(
                    target: "feagi-npu-trace",
                    burst = burst_count,
                    cortical_idx = area_idx,
                    fcl_candidates_in_area = 0,
                    "FCL phase1 (pre-dynamics): no candidates in traced cortical area"
                );
            }
        }

        // Phase 2: Neural Dynamics (membrane potential updates, threshold checks, firing)
        let phase2_start = std::time::Instant::now();
        let mut dynamics_result = {
            let FireStructures {
                fire_candidate_list,
                memory_candidate_cortical_idx,
                memory_candidate_fire_kind,
                memory_associative_fcl_input,
                sparse_memory_associative_lif,
                memory_associative_lif_params,
                ..
            } = &mut *fire_structures;
            let tag_associative_recall = match self.modulator_engine.lock() {
                Ok(engine) => engine.any_memory_forget_subscription(),
                Err(err) => {
                    tracing::error!(
                        target: "feagi-npu",
                        "memory.forget subscription gate unreadable ({err}); associative recall stays stdp_eligible"
                    );
                    false
                }
            };
            process_neural_dynamics(
                fire_candidate_list,
                Some(memory_candidate_cortical_idx),
                Some(memory_candidate_fire_kind),
                Some(memory_associative_fcl_input),
                sparse_memory_associative_lif,
                Some(memory_associative_lif_params),
                &mut *neuron_storage,
                burst_count,
                tag_associative_recall,
            )?
        };
        let pending_auth = std::mem::take(&mut fire_structures.pending_authoritative_fq);
        if !pending_auth.is_empty() {
            merge_authoritative_fires_into_fire_queue(
                &mut dynamics_result.fire_queue,
                pending_auth,
                &*neuron_storage,
            );
        }
        // Option B refractory: one global countdown step per burst for all neurons (not FCL-scoped)
        {
            let fired_this_burst: AHashSet<u32> = dynamics_result
                .fire_queue
                .get_all_neuron_ids()
                .iter()
                .map(|n| n.0)
                .collect();
            finish_burst_refractory_period(&mut *neuron_storage, &fired_this_burst);
        }
        if let Ok(mut modulators) = self.modulator_engine.lock() {
            if !modulators.spike_train_idle() {
                let scheduled = modulators
                    .advance_spike_trains(&mut *neuron_storage, &dynamics_result.fire_queue);
                for (neuron_id, potential) in scheduled {
                    fire_structures
                        .pending_authoritative_fq
                        .push((NeuronId(neuron_id), potential));
                }
            }
        }
        let phase2_duration = phase2_start.elapsed();

        if let Some(area_idx) = trace_fcl_cortical_idx_for_logging() {
            let fired_n = dynamics_result
                .fire_queue
                .neurons_by_area
                .get(&area_idx)
                .map(|v| v.len())
                .unwrap_or(0);
            tracing::debug!(
                target: "feagi-npu-trace",
                burst = burst_count,
                cortical_idx = area_idx,
                fired_in_area = fired_n,
                "phase2 fire queue: neurons fired in traced cortical area"
            );
        }

        emit_chain_latency_trace(burst_count, &dynamics_result.fire_queue);
        emit_area_cortical_fire_detail(burst_count, &dynamics_result.fire_queue);

        // Chain replay: lockout, recording block, chain start and steps (returns at once when no
        // area has a loop or records).
        self.memory_chain_pass(
            &mut dynamics_result.fire_queue,
            burst_count,
            &mut fire_structures,
            &mut propagation_engine,
        );

        // Schedule replay injections based on memory neuron firing in this burst.
        self.schedule_memory_replay_from_fire_queue(
            &dynamics_result.fire_queue,
            burst_count,
            &mut fire_structures,
            &propagation_engine,
        );
        self.schedule_classifier_error_outputs(
            &dynamics_result.fire_queue,
            burst_count,
            &mut fire_structures,
        );

        // PSP from fires at `burst_count` arrives at `burst_count + delay_bursts` (see synaptic delay docs).
        {
            let fired_ids = dynamics_result.fire_queue.get_all_neuron_ids();
            let mut synapse_storage = self.synapse_storage.write().unwrap();
            let mut neuron_mps: ahash::AHashMap<NeuronId, f32> = ahash::AHashMap::new();
            for neurons in dynamics_result.fire_queue.neurons_by_area.values() {
                for neuron in neurons {
                    let mp_f32 = neuron.membrane_potential;
                    let mp = if mp_f32.is_finite() {
                        mp_f32.max(0.0)
                    } else {
                        0.0
                    };
                    neuron_mps.insert(neuron.neuron_id, mp);
                }
            }

            let delayed =
                propagation_engine.propagate_delayed(&fired_ids, &*synapse_storage, &neuron_mps)?;
            fire_structures
                .synaptic_arrival_schedule
                .schedule_from_delayed_propagation(
                    burst_count,
                    &delayed.fcl_by_delay,
                    &delayed.memory_associative_by_delay,
                );
            if !fire_structures.replay_chains.stepping.is_empty() {
                fire_structures
                    .synaptic_arrival_schedule
                    .schedule_chain(burst_count, &delayed.chain_by_delay);
                // A head whose step produced nothing (gate closed, gain 0) ends the chain.
                let driven: AHashSet<u32> = delayed.chain_driven.iter().copied().collect();
                let stepping = std::mem::take(&mut fire_structures.replay_chains.stepping);
                for (area_idx, head) in stepping {
                    if !driven.contains(&head) {
                        fire_structures.replay_chains.chains.remove(&area_idx);
                    }
                }
                propagation_engine.set_chain_steps(AHashMap::new());
            }
            let psp_degradation_updates = self.apply_psp_degeneration_from_fired_neurons(
                &fired_ids,
                &propagation_engine,
                &mut *synapse_storage,
            );
            if psp_degradation_updates > 0 {
                tracing::debug!(
                    target: "feagi-npu",
                    "Applied PSP degeneration updates to {} synapses after burst {}",
                    psp_degradation_updates,
                    burst_count
                );
            }
        }

        // Release neuron/synapse locks before plasticity updates to avoid lock contention.
        drop(propagation_engine);
        drop(neuron_storage);

        // Phase 3: Archival (ZERO-COPY archive to Fire Ledger)
        let phase3_start = std::time::Instant::now();
        let stdp_fire_queue = dynamics_result.fire_queue.clone_for_stdp_fire_ledger();
        // ensure_forget_recall_ledger: each forget-subscribed area has a window of at least
        // one frame before this burst is archived, so the plasticity pass can read it.
        let forget_areas = match self.modulator_engine.lock() {
            Ok(engine) => engine.memory_forget_subscribed_areas(),
            Err(err) => {
                tracing::error!(
                    target: "feagi-npu",
                    "ensure_forget_recall_ledger skipped: modulator engine lock failed ({err})"
                );
                Vec::new()
            }
        };
        for err in crate::fire_ledger::ensure_forget_recall_ledger(
            &mut fire_structures.fire_ledger,
            &forget_areas,
        ) {
            tracing::error!(
                target: "feagi-npu",
                "ensure_forget_recall_ledger: {err}"
            );
        }
        fire_structures
            .fire_ledger
            .archive_burst(burst_count, &stdp_fire_queue)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger archive failed: {e}")))?;

        let episodic_fire_queue = dynamics_result
            .fire_queue
            .clone_for_episodic_memory_fire_ledger(MEMORY_NEURON_ID_START);
        fire_structures
            .episodic_memory_fire_ledger
            .archive_burst(burst_count, &episodic_fire_queue)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Episodic memory FireLedger archive failed: {e}"))
            })?;

        // Phase 3.5: Synaptic Plasticity (STDP-like) updates
        // Uses FireLedger window ending at this burst and applies weight updates to affect burst t+1.
        self.apply_stdp_updates_for_burst(
            burst_count,
            &fire_structures.fire_ledger,
            &fire_structures.episodic_memory_fire_ledger,
        )?;

        {
            // Phase 3.6: opt-in homeostatic leak (cold path; no-op if registry is empty)
            if let Ok(modulators) = self.modulator_engine.lock() {
                if !modulators.is_idle() {
                    drop(modulators);
                    if let (Ok(modulators), Ok(mut ns)) =
                        (self.modulator_engine.lock(), self.neuron_storage.write())
                    {
                        modulators.restore_homeostatic_leak_baselines(&mut *ns, burst_count);
                    }
                }
            }
            if let (Ok(mut rml), Ok(mut ns)) =
                (self.rate_modulated_leak.lock(), self.neuron_storage.write())
            {
                if !rml.is_empty() {
                    rml.apply_burstal(
                        burst_count,
                        &fire_structures.fire_ledger,
                        ns.leak_coefficients_mut(),
                    );
                    // Per-neuron leak changes: decay each idle neuron with the leak it had
                    // (lazy leak stays exact), then the new leak applies from the next burst.
                    rml.drain_leak_changes(|idx, old_leak| {
                        let constant_leak = crate::neural_dynamics::total_constant_leak(&*ns, idx);
                        crate::neural_dynamics::catch_up_before_leak_change(
                            &mut *ns,
                            idx,
                            old_leak,
                            constant_leak,
                            burst_count,
                        );
                    });
                    // Leak-current areas: every h change catches the neuron up with the old
                    // (g, c + h) before the new h applies from the next burst.
                    rml.drain_leak_current_changes(|idx, new_h| {
                        if idx < ns.count() {
                            crate::neural_dynamics::set_homeostatic_leak_current_with_catch_up(
                                &mut *ns,
                                idx,
                                new_h,
                                burst_count,
                            );
                        }
                    });
                }
            }
            if let (Ok(mut modulators), Ok(mut ns)) =
                (self.modulator_engine.lock(), self.neuron_storage.write())
            {
                if !modulators.is_idle() {
                    modulators.commit_burst(&mut *ns, &dynamics_result.fire_queue);
                    let factors = modulators.transmission_factors();
                    let active = modulators.transmission_active();
                    drop(modulators);
                    drop(ns);
                    if let Ok(mut propagation) = self.propagation_engine.write() {
                        if active {
                            propagation.set_transmission_factors(factors);
                        } else {
                            propagation.clear_transmission_factors();
                        }
                    }
                }
            }
        }

        // Phase 3.7: `memory.capture` recording state for this burst (cold: returns at once when no
        // area subscribes to a capture modulator and none is recording).
        self.tick_memory_capture(burst_count, &mut fire_structures.replay_chains);

        let phase3_duration = phase3_start.elapsed();

        // Phase 4: Swap fire queues (current becomes previous for next burst)
        let phase4_start = std::time::Instant::now();
        fire_structures.previous_fire_queue = fire_structures.current_fire_queue.clone();
        fire_structures.current_fire_queue = dynamics_result.fire_queue.clone();

        // Phase 5: Sample fire queue for visualization (FQ Sampler)
        let current_fq_clone = fire_structures.current_fire_queue.clone();
        fire_structures.fq_sampler.sample(&current_fq_clone);

        // CRITICAL PERFORMANCE FIX: Build fire queue sample while NPU lock is still held
        // This avoids needing to acquire the lock again in the burst loop (saves 2-5 seconds!)
        let fire_queue_sample = if !fire_structures.current_fire_queue.is_empty() {
            let mut sample = ahash::AHashMap::new();
            for (cortical_idx, neurons) in &fire_structures.current_fire_queue.neurons_by_area {
                let mut neuron_ids = Vec::with_capacity(neurons.len());
                let mut coords_x = Vec::with_capacity(neurons.len());
                let mut coords_y = Vec::with_capacity(neurons.len());
                let mut coords_z = Vec::with_capacity(neurons.len());
                let mut potentials = Vec::with_capacity(neurons.len());

                for neuron in neurons {
                    neuron_ids.push(neuron.neuron_id.0);
                    coords_x.push(neuron.x);
                    coords_y.push(neuron.y);
                    coords_z.push(neuron.z);
                    potentials.push(neuron.membrane_potential);
                }

                sample.insert(
                    *cortical_idx,
                    (neuron_ids, coords_x, coords_y, coords_z, potentials),
                );
            }
            Some(sample)
        } else {
            None
        };

        // Phase 6: Cleanup (snapshot FCL before clearing for API access)
        fire_structures.last_fcl_snapshot = fire_structures.fire_candidate_list.iter().collect();
        fire_structures.fire_candidate_list.clear();
        let phase4_duration = phase4_start.elapsed();

        let total_duration = burst_start.elapsed();

        // Burst timing telemetry - warn only for truly slow bursts (>200ms) that indicate real problems
        let is_slow = total_duration.as_millis() > 200;

        if is_slow {
            let neuron_count = self.neuron_storage.read().unwrap().count();
            warn!(
                "[BURST-TIMING] Burst {}: total={:.2}ms | locks={:.2}ms | phase1={:.2}ms | phase2={:.2}ms | phase3={:.2}ms | phase4={:.2}ms | neurons={} | fired={} | candidates={}",
                burst_count,
                total_duration.as_secs_f64() * 1000.0,
                lock_duration.as_secs_f64() * 1000.0,
                phase1_duration.as_secs_f64() * 1000.0,
                phase2_duration.as_secs_f64() * 1000.0,
                phase3_duration.as_secs_f64() * 1000.0,
                phase4_duration.as_secs_f64() * 1000.0,
                neuron_count,
                dynamics_result.neurons_fired,
                fire_structures.fire_candidate_list.len()
            );
        }

        // Build result
        let fired_neurons = fire_structures.current_fire_queue.get_all_neuron_ids();

        Ok(BurstResult {
            neuron_count: fired_neurons.len(),
            fired_neurons,
            burst: burst_count,
            fire_queue_sample,
            power_injections: injection_result.power_injections,
            synaptic_injections: injection_result.synaptic_injections,
            neurons_processed: dynamics_result.neurons_processed,
            neurons_in_refractory: dynamics_result.neurons_in_refractory,
        })
    }

    // Removed duplicate - using atomic version at line 147

    /// Register a cortical area name for visualization encoding
    /// This mapping is populated during neuroembryogenesis
    ///
    /// ARCHITECTURE: For core areas (0=_death, 1=_power, 2=_fatigue, 3=_pain, 4=_pleasure, 5=_fear, 6=_hope), automatically creates
    /// a single neuron (1x1x1) with deterministic ID matching the area ID:
    /// - Area 0 → neuron ID 0
    /// - Area 1 → neuron ID 1
    /// - Area 2 → neuron ID 2
    /// - Area 3 → neuron ID 3
    /// - Area 4 → neuron ID 4
    /// - Area 5 → neuron ID 5
    /// - Area 6 → neuron ID 6
    ///
    /// This eliminates the need to scan for power neurons (O(1) lookup instead of O(n))
    pub fn register_cortical_area(&mut self, area_id: u32, cortical_name: String) {
        self.area_id_to_name
            .write()
            .unwrap()
            .insert(area_id, cortical_name);

        // CRITICAL ARCHITECTURE: Create core area neurons with deterministic IDs
        // Core areas (0..=6) get neurons at matching IDs.
        if area_id <= 6 {
            let neuron_storage = self.neuron_storage.read().unwrap();
            let neuron_id = NeuronId(area_id);
            let neuron_idx = neuron_id.0 as usize;

            // Check if neuron already exists at this ID
            // CRITICAL: Check count() (actual initialized size), not just capacity()
            let at_deterministic_id = neuron_idx < neuron_storage.count()
                && neuron_storage
                    .valid_mask()
                    .get(neuron_idx)
                    .copied()
                    .unwrap_or(false)
                && neuron_storage.cortical_areas().get(neuron_idx).copied() == Some(area_id);
            // Re-registration runs on every cortical ID sync. A core area whose neuron sits
            // elsewhere (e.g. restored from a connectome) already has it; creating another
            // would add a neuron on every sync.
            // Scan directly: `get_neurons_in_cortical_area` caches its answer, and caching the
            // empty result before the neuron is added would leave the area looking empty.
            let needs_creation = !at_deterministic_id
                && !neuron_storage
                    .valid_mask()
                    .iter()
                    .zip(neuron_storage.cortical_areas())
                    .take(neuron_storage.count())
                    .any(|(valid, area)| *valid && *area == area_id);
            drop(neuron_storage);

            if area_id == 1 && !needs_creation {
                use std::sync::atomic::Ordering;
                let neuron_storage = self.neuron_storage.read().unwrap();
                if neuron_idx < neuron_storage.count()
                    && neuron_storage
                        .valid_mask()
                        .get(neuron_idx)
                        .copied()
                        .unwrap_or(false)
                    && neuron_storage.cortical_areas().get(neuron_idx).copied() == Some(area_id)
                {
                    self.power_neuron_id.store(neuron_id.0, Ordering::Release);
                } else if let Some(&first_idx) =
                    neuron_storage.get_neurons_in_cortical_area(1).first()
                {
                    self.power_neuron_id
                        .store(first_idx as u32, Ordering::Release);
                }
            }

            if needs_creation {
                // Ensure previous core area neurons exist (must be created in order: 0..=6)
                if area_id > 0 {
                    let prev_neuron_storage = self.neuron_storage.read().unwrap();
                    let prev_neuron_idx = (area_id - 1) as usize;
                    let prev_exists = prev_neuron_idx < prev_neuron_storage.count()
                        && prev_neuron_storage
                            .valid_mask()
                            .get(prev_neuron_idx)
                            .copied()
                            .unwrap_or(false);
                    drop(prev_neuron_storage);

                    if !prev_exists {
                        warn!(
                            "[NPU] Core area {} registered before area {} - core areas should be registered in order (0..=6)",
                            area_id, area_id - 1
                        );
                    }
                }

                // Create core area neuron with deterministic ID (1x1x1, single neuron)
                // Use default neuron parameters suitable for core areas
                let _neuron_id = self
                    .add_neuron(
                        T::from_f32(1.0), // threshold
                        T::max_value(), // threshold_limit (MAX = no limit, SIMD-friendly encoding)
                        0.1,
                        0.0,
                        T::from_f32(0.0), // resting_potential
                        0,                // neuron_type
                        5,                // refractory_period
                        1.0,              // excitability
                        u16::MAX, // consecutive_fire_limit (MAX = unlimited, SIMD-friendly encoding)
                        0,        // snooze_period
                        true,     // mp_charge_accumulation
                        area_id,  // cortical_area
                        0,        // x
                        0,        // y
                        0,        // z
                    )
                    .unwrap_or_else(|e| {
                        warn!(
                            "[NPU] Failed to create core area neuron for area {}: {}",
                            area_id, e
                        );
                        NeuronId(0) // Fallback, but this should not happen
                    });

                // Verify neuron was created at correct ID
                let neuron_storage = self.neuron_storage.read().unwrap();
                let created_idx = _neuron_id.0 as usize;
                if created_idx != area_id as usize {
                    warn!(
                        "[NPU] Core area {} neuron created at ID {} instead of deterministic ID {}",
                        area_id, created_idx, area_id
                    );
                } else {
                    info!(
                        "[NPU] Created core area {} neuron with deterministic ID {} (1x1x1)",
                        area_id, area_id
                    );
                }
                drop(neuron_storage);
            }
        }
    }

    /// Rename cortical areas without touching neurons, synapses or any learned state.
    ///
    /// `renames` are simultaneous `(old id, new id)` pairs (a swap is allowed). Re-keys the
    /// index-to-name map that sensory injection resolves ids through, the neuron-to-area map
    /// and the per-area PSP flag maps. Fails before changing anything when a new id is already
    /// registered to an area that is not itself renamed. Areas not registered in the name map
    /// are skipped there (injection could not reach them either). The inverse rename (swap each
    /// pair) restores the previous state.
    pub fn rename_cortical_areas(
        &mut self,
        renames: &[(CorticalID, CorticalID)],
    ) -> std::result::Result<(), String> {
        let remap: AHashMap<CorticalID, CorticalID> = renames.iter().copied().collect();
        if remap.len() != renames.len() {
            return Err("rename lists the same source area twice".to_string());
        }
        let b64_remap: AHashMap<String, String> = renames
            .iter()
            .map(|(old, new)| (old.as_base_64(), new.as_base_64()))
            .collect();
        {
            let names = self.area_id_to_name.read().unwrap();
            for name in names.values() {
                if b64_remap.contains_key(name) {
                    continue;
                }
                if b64_remap.values().any(|new_name| new_name == name) {
                    return Err(format!(
                        "cortical id {} is already registered to another area",
                        name
                    ));
                }
            }
        }
        {
            let mut names = self.area_id_to_name.write().unwrap();
            for name in names.values_mut() {
                if let Some(new_name) = b64_remap.get(name.as_str()) {
                    *name = new_name.clone();
                }
            }
        }
        self.propagation_engine
            .write()
            .unwrap()
            .rename_cortical_areas(&remap);
        Ok(())
    }

    /// Get the cortical area name for a given area_id
    /// Returns None if the area_id is not registered
    pub fn get_cortical_area_name(&self, area_id: u32) -> Option<String> {
        self.area_id_to_name.read().unwrap().get(&area_id).cloned()
    }

    /// Get the cortical area ID for a given cortical name
    /// Returns None if the name is not registered
    pub fn get_cortical_area_id(&self, cortical_name: &str) -> Option<u32> {
        let area_map = self.area_id_to_name.read().unwrap();
        for (&area_id, name) in area_map.iter() {
            if name == cortical_name {
                return Some(area_id);
            }
        }
        None
    }

    // ===== PUBLIC ACCESSORS FOR PYTHON BINDINGS =====

    /// Get neuron at specific coordinate (for Python bindings)
    pub fn get_neuron_id_at_coordinate(
        &self,
        cortical_area: u32,
        x: u32,
        y: u32,
        z: u32,
    ) -> Option<u32> {
        self.neuron_storage
            .read()
            .unwrap()
            .get_neuron_at_coordinate(cortical_area, x, y, z)
            .map(|idx| idx as u32)
    }

    /// Get neuron property by index (for Python bindings)
    pub fn get_neuron_property_by_index(&self, idx: usize, property: &str) -> Option<f32> {
        let neuron_storage = self.neuron_storage.read().unwrap();
        if idx >= neuron_storage.count() {
            return None;
        }
        match property {
            "threshold" => neuron_storage
                .thresholds()
                .get(idx)
                .map(|&v| v.to_f32() + neuron_storage.threshold_fractions()[idx]),
            "threshold_limit" => neuron_storage
                .threshold_limits()
                .get(idx)
                .map(|&v| v.to_f32()),
            "leak_coefficient" => neuron_storage.leak_coefficients().get(idx).copied(),
            "membrane_potential" => (idx < neuron_storage.count()).then(|| {
                crate::neural_dynamics::caught_up_membrane_charge(
                    &*neuron_storage,
                    idx,
                    self.get_burst_count(),
                )
            }),
            "resting_potential" => neuron_storage
                .resting_potentials()
                .get(idx)
                .map(|&v| v.to_f32()),
            "excitability" => neuron_storage.excitabilities().get(idx).copied(),
            _ => None,
        }
    }

    /// Get neuron property u16 by index (for Python bindings)
    pub fn get_neuron_property_u16_by_index(&self, idx: usize, property: &str) -> Option<u16> {
        let neuron_storage = self.neuron_storage.read().unwrap();
        if idx >= neuron_storage.count() {
            return None;
        }
        match property {
            "refractory_period" => neuron_storage.refractory_periods().get(idx).copied(),
            "consecutive_fire_limit" => neuron_storage.consecutive_fire_limits().get(idx).copied(),
            _ => None,
        }
    }

    /// Per-neuron membrane-potential accumulation flag (dense `idx`).
    pub fn get_mp_charge_accumulation_at(&self, idx: usize) -> Option<bool> {
        let neuron_storage = self.neuron_storage.read().unwrap();
        if idx >= neuron_storage.count() || !neuron_storage.valid_mask()[idx] {
            return None;
        }
        Some(neuron_storage.mp_charge_accumulation()[idx])
    }

    /// Per-neuron type encoding (e.g. excitatory vs inhibitory).
    pub fn get_neuron_type_at(&self, idx: usize) -> Option<i32> {
        let neuron_storage = self.neuron_storage.read().unwrap();
        if idx >= neuron_storage.count() || !neuron_storage.valid_mask()[idx] {
            return None;
        }
        Some(neuron_storage.neuron_types()[idx])
    }

    /// True when this cortical index emits its firing membrane potential as PSP.
    fn area_emits_firing_membrane_potential(
        &self,
        cortical_idx: u32,
        propagation_engine: &SynapticPropagationEngine,
    ) -> bool {
        let Some(name) = self.get_cortical_area_name(cortical_idx) else {
            return false;
        };
        let Ok(cortical_id) = CorticalID::try_from_base_64(&name) else {
            return false;
        };
        propagation_engine
            .area_mp_driven_psp
            .get(&cortical_id)
            .copied()
            .unwrap_or(false)
    }

    /// Synaptic propagation: PSP scales with source neuron MP when enabled for this cortical area.
    pub fn get_mp_driven_psp_for_cortical(&self, cortical_id: &CorticalID) -> bool {
        self.propagation_engine
            .read()
            .unwrap()
            .area_mp_driven_psp
            .get(cortical_id)
            .copied()
            .unwrap_or(false)
    }

    /// Synaptic propagation: full PSP per outgoing synapse vs divided across outgoings.
    pub fn get_psp_uniform_distribution_for_cortical(&self, cortical_id: &CorticalID) -> bool {
        self.propagation_engine
            .read()
            .unwrap()
            .area_psp_uniform_distribution
            .get(cortical_id)
            .copied()
            .unwrap_or(false)
    }

    /// Get neuron array snapshot for FCL inspection (for Python bindings)
    pub fn get_neuron_storage_snapshot(&self) -> (usize, Vec<u32>, Vec<bool>) {
        let neuron_storage = self.neuron_storage.read().unwrap();
        (
            neuron_storage.count(),
            neuron_storage.cortical_areas().to_vec(),
            neuron_storage.valid_mask().to_vec(),
        )
    }

    /// Get the number of registered cortical areas
    pub fn get_registered_cortical_area_count(&self) -> usize {
        self.area_id_to_name.read().unwrap().len()
    }

    /// Get all registered cortical areas as (idx, name) pairs
    pub fn get_all_cortical_areas(&self) -> Vec<(u32, String)> {
        self.area_id_to_name
            .read()
            .unwrap()
            .iter()
            .map(|(&idx, name)| (idx, name.clone()))
            .collect()
    }

    /// Check if a genome is loaded (has neurons)
    /// Returns true if NPU has any valid neurons, false otherwise
    pub fn is_genome_loaded(&self) -> bool {
        let neuron_storage = self.neuron_storage.read().unwrap();
        neuron_storage.count() > 0 && neuron_storage.valid_mask().iter().any(|&valid| valid)
    }

    /// Find neuron ID at specific X,Y,Z coordinates within a cortical area
    /// Returns None if no neuron exists at that position
    pub fn get_neuron_at_coordinates(
        &self,
        cortical_area: u32,
        x: u32,
        y: u32,
        z: u32,
    ) -> Option<NeuronId> {
        for neuron_idx in 0..self.neuron_storage.read().unwrap().count() {
            if self.neuron_storage.read().unwrap().valid_mask()[neuron_idx]
                && self.neuron_storage.read().unwrap().cortical_areas()[neuron_idx] == cortical_area
            {
                let coord_idx = neuron_idx * 3;
                if self.neuron_storage.read().unwrap().coordinates()[coord_idx] == x
                    && self.neuron_storage.read().unwrap().coordinates()[coord_idx + 1] == y
                    && self.neuron_storage.read().unwrap().coordinates()[coord_idx + 2] == z
                {
                    return Some(NeuronId(neuron_idx as u32));
                }
            }
        }
        None
    }

    /// Inject sensory neurons using cortical area CorticalID and XYZ coordinates
    /// This is the high-level API for sensory injection from agents
    /// OPTIMIZATION: Takes CorticalID directly to avoid string conversion in hot path
    pub fn inject_sensory_xyzp_by_id(
        &mut self,
        cortical_id: &CorticalID,
        xyzp_data: &[(u32, u32, u32, f32)],
    ) -> usize {
        use tracing::error;

        let cortical_id_str = cortical_id.to_string();
        let cortical_id_base64 = cortical_id.as_base_64();

        // Convert CorticalID to cortical_area index (OPTIMIZED: removed expensive area map iteration)
        let cortical_area = match self.get_cortical_area_id(&cortical_id_str) {
            Some(id) => id,
            None => {
                // Also try base64 lookup
                match self.get_cortical_area_id(&cortical_id_base64) {
                    Some(id) => id,
                    None => {
                        error!(
                            "[NPU] Unknown cortical area: '{}' (base64: {})",
                            cortical_id_str, cortical_id_base64
                        );
                        // Only log available areas on error (not every call!)
                        let available_areas: Vec<String> = self
                            .area_id_to_name
                            .read()
                            .unwrap()
                            .values()
                            .cloned()
                            .collect();
                        error!(
                            "[NPU] Available cortical areas ({} total): {:?}",
                            available_areas.len(),
                            available_areas
                        );
                        return 0;
                    }
                }
            }
        };

        // 🚀 BATCH coordinate-to-ID conversion (1000x faster than individual lookups!)
        // Extract coordinates
        let coords: Vec<(u32, u32, u32)> =
            xyzp_data.iter().map(|(x, y, z, _p)| (*x, *y, *z)).collect();

        // Batch lookup
        let neuron_ids = self
            .neuron_storage
            .read()
            .unwrap()
            .batch_coordinate_lookup(cortical_area, &coords);

        // Build (NeuronId, potential) pairs (filter out missing coordinates and zero-potential inputs).
        // Zero-potential sensory entries should not become fire candidates; this keeps sparse input sparse.
        let mut neuron_potential_pairs = Vec::with_capacity(neuron_ids.len());
        for (opt_idx, (_x, _y, _z, potential)) in neuron_ids.iter().zip(xyzp_data.iter()) {
            if let Some(idx) = opt_idx {
                if potential.is_finite() && *potential != 0.0 {
                    neuron_potential_pairs.push((NeuronId(*idx as u32), *potential));
                }
            }
        }
        let found_count = neuron_potential_pairs.len();

        // Inject found neurons
        if !neuron_potential_pairs.is_empty() {
            self.inject_sensory_with_potentials(&neuron_potential_pairs);
        }

        // Only log if there's an issue.
        //
        // IMPORTANT: NPU is performance-sensitive. Any extra diagnostics must be gated behind
        // tracing level checks so we don't do O(n) work (min/max scans, neuron counts, allocations)
        // on every missed injection when TRACE isn't enabled.
        if found_count == 0 && tracing::enabled!(tracing::Level::TRACE) {
            // Root-cause diagnostics: report coordinate ranges so callers can compare against genome bbx/bby/bbz.
            let (min_x, max_x, min_y, max_y, min_z, max_z) = coords.iter().fold(
                (u32::MAX, 0u32, u32::MAX, 0u32, u32::MAX, 0u32),
                |(min_x, max_x, min_y, max_y, min_z, max_z), &(x, y, z)| {
                    (
                        min_x.min(x),
                        max_x.max(x),
                        min_y.min(y),
                        max_y.max(y),
                        min_z.min(z),
                        max_z.max(z),
                    )
                },
            );
            let area_neuron_count = self
                .neuron_storage
                .read()
                .unwrap()
                .get_neuron_count(cortical_area);
            let coord_sample: Vec<(u32, u32, u32)> = coords.iter().copied().take(5).collect();

            trace!(
                "[NPU] No neurons found for injection! Area: '{}', cortical_area_idx={}, coords={}, x=[{}..{}], y=[{}..{}], z=[{}..{}], area_neurons={}, sample={:?}",
                cortical_id_str,
                cortical_area,
                coords.len(),
                min_x,
                max_x,
                min_y,
                max_y,
                min_z,
                max_z,
                area_neuron_count,
                coord_sample
            );
        }

        found_count
    }

    /// Inject sensory neurons using separate XYZP arrays (optimized; avoids building a tuple Vec upstream).
    ///
    /// This is a performance-focused variant of `inject_sensory_xyzp_by_id` intended for hot paths
    /// (e.g., high-rate vision) where upstream code already has SoA buffers (x/y/z/p).
    ///
    /// Semantics are identical to `inject_sensory_xyzp_by_id`:
    /// - Batch coordinate lookup
    /// - Filter missing neurons
    /// - Inject found neurons with provided potentials
    pub fn inject_sensory_xyzp_arrays_by_id(
        &mut self,
        cortical_id: &CorticalID,
        x_coords: &[u32],
        y_coords: &[u32],
        z_coords: &[u32],
        potentials: &[f32],
    ) -> usize {
        use tracing::error;

        if x_coords.len() != y_coords.len()
            || x_coords.len() != z_coords.len()
            || x_coords.len() != potentials.len()
        {
            error!(
                "[NPU] Invalid XYZP arrays: x={}, y={}, z={}, p={}",
                x_coords.len(),
                y_coords.len(),
                z_coords.len(),
                potentials.len()
            );
            return 0;
        }

        let cortical_id_str = cortical_id.to_string();
        let cortical_id_base64 = cortical_id.as_base_64();

        let cortical_area = match self.get_cortical_area_id(&cortical_id_str) {
            Some(id) => id,
            None => match self.get_cortical_area_id(&cortical_id_base64) {
                Some(id) => id,
                None => {
                    error!(
                        "[NPU] Unknown cortical area: '{}' (base64: {})",
                        cortical_id_str, cortical_id_base64
                    );
                    return 0;
                }
            },
        };

        // OPTIMIZATION: Use batch_coordinate_lookup_from_slices to avoid allocating Vec<(u32, u32, u32)>
        // This eliminates one Vec allocation per frame, significantly improving performance for high-frequency streams
        let coord_lookup_start = std::time::Instant::now();
        let neuron_ids = {
            let _span = tracing::span!(
                tracing::Level::DEBUG,
                "batch_coordinate_lookup",
                num_coords = x_coords.len()
            )
            .entered();
            self.neuron_storage
                .read()
                .unwrap()
                .batch_coordinate_lookup_from_slices(cortical_area, x_coords, y_coords, z_coords)
        };
        let coord_lookup_duration = coord_lookup_start.elapsed();
        let sim_timestep = crate::sim_timestep();
        if !x_coords.is_empty()
            && sim_timestep > std::time::Duration::from_nanos(0)
            && coord_lookup_duration > sim_timestep
        {
            tracing::warn!(
                "[NPU-INJECT] Coordinate lookup exceeded timestep: {:.2}ms > {:.2}ms ({} coordinates)",
                coord_lookup_duration.as_secs_f64() * 1000.0,
                sim_timestep.as_secs_f64() * 1000.0,
                x_coords.len()
            );
        }

        // OPTIMIZATION: Use iterator chain to build pairs more efficiently
        // This is more idiomatic and allows better compiler optimizations
        let pair_build_start = std::time::Instant::now();
        let neuron_potential_pairs: Vec<(NeuronId, f32)> = {
            let _span = tracing::span!(
                tracing::Level::DEBUG,
                "build_neuron_potential_pairs",
                num_neuron_ids = neuron_ids.len()
            )
            .entered();
            neuron_ids
                .iter()
                .enumerate()
                .filter_map(|(i, opt_idx)| opt_idx.map(|idx| (NeuronId(idx as u32), potentials[i])))
                .collect()
        };
        let pair_build_duration = pair_build_start.elapsed();
        let found_count = neuron_potential_pairs.len();
        let sim_timestep = crate::sim_timestep();
        if found_count > 0
            && sim_timestep > std::time::Duration::from_nanos(0)
            && pair_build_duration > sim_timestep
        {
            tracing::warn!(
                "[NPU-INJECT] Pair building exceeded timestep: {:.2}ms > {:.2}ms ({} pairs)",
                pair_build_duration.as_secs_f64() * 1000.0,
                sim_timestep.as_secs_f64() * 1000.0,
                found_count
            );
        }

        let inject_start = std::time::Instant::now();
        if !neuron_potential_pairs.is_empty() {
            let _span = tracing::span!(
                tracing::Level::DEBUG,
                "inject_sensory_with_potentials",
                num_pairs = neuron_potential_pairs.len()
            )
            .entered();
            self.inject_sensory_with_potentials(&neuron_potential_pairs);
        }
        let inject_duration = inject_start.elapsed();
        if inject_duration.as_millis() > 10 {
            tracing::warn!(
                "[NPU-INJECT] ⚠️ Slow injection: {:.2}ms for {} pairs",
                inject_duration.as_secs_f64() * 1000.0,
                found_count
            );
        }

        // Log total timing breakdown for large injections
        let total_duration = coord_lookup_start.elapsed();
        if total_duration.as_millis() > 100 {
            tracing::debug!(
                "[NPU-INJECT] Timing breakdown: total={:.2}ms | coord_lookup={:.2}ms ({:.1}%) | pair_build={:.2}ms ({:.1}%) | inject={:.2}ms ({:.1}%) | neurons={}",
                total_duration.as_secs_f64() * 1000.0,
                coord_lookup_duration.as_secs_f64() * 1000.0,
                (coord_lookup_duration.as_secs_f64() / total_duration.as_secs_f64()) * 100.0,
                pair_build_duration.as_secs_f64() * 1000.0,
                (pair_build_duration.as_secs_f64() / total_duration.as_secs_f64()) * 100.0,
                inject_duration.as_secs_f64() * 1000.0,
                (inject_duration.as_secs_f64() / total_duration.as_secs_f64()) * 100.0,
                found_count
            );
        }

        found_count
    }

    /// Clear any staged (pending) sensory injections.
    ///
    /// @architecture:acceptable - real-time semantics
    /// Under high-rate sensory streams (e.g., vision), multiple incoming messages can arrive
    /// between burst boundaries. Keeping all of them causes drift that looks like buffering.
    /// This clears the staged queue so only the newest sensory message is applied on the next burst.
    pub fn clear_pending_sensory_injections(&mut self) {
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures.pending_sensory_injections.clear();
    }

    /// Inject sensory neurons using cortical area name (backward compatibility)
    /// For hot paths, use inject_sensory_xyzp_by_id() to avoid string allocations
    pub fn inject_sensory_xyzp(
        &mut self,
        cortical_name: &str,
        xyzp_data: &[(u32, u32, u32, f32)],
    ) -> usize {
        // Find cortical area ID
        let cortical_area = match self.get_cortical_area_id(cortical_name) {
            Some(id) => id,
            None => {
                error!("[NPU] ❌ Unknown cortical area: '{}'", cortical_name);
                error!(
                    "[NPU] ❌ Available cortical areas: {:?}",
                    self.area_id_to_name
                        .read()
                        .unwrap()
                        .values()
                        .collect::<Vec<_>>()
                );
                error!(
                    "[NPU] ❌ Total registered: {}",
                    self.area_id_to_name.read().unwrap().len()
                );
                return 0;
            }
        };

        // Same logic as inject_sensory_xyzp_by_id but converted from string
        let coords: Vec<(u32, u32, u32)> =
            xyzp_data.iter().map(|(x, y, z, _p)| (*x, *y, *z)).collect();
        let neuron_ids = self
            .neuron_storage
            .read()
            .unwrap()
            .batch_coordinate_lookup(cortical_area, &coords);
        let mut neuron_potential_pairs = Vec::with_capacity(neuron_ids.len());
        for (opt_idx, (_x, _y, _z, potential)) in neuron_ids.iter().zip(xyzp_data.iter()) {
            if let Some(idx) = opt_idx {
                neuron_potential_pairs.push((NeuronId(*idx as u32), *potential));
            }
        }
        let found_count = neuron_potential_pairs.len();
        if !neuron_potential_pairs.is_empty() {
            self.inject_sensory_with_potentials(&neuron_potential_pairs);
        }
        found_count
    }

    /// Export connectome snapshot (for saving to file)
    ///
    /// This captures the complete NPU state including all neurons, synapses,
    /// and runtime state for serialization.
    #[cfg(feature = "connectome-io")]
    pub fn export_connectome(&self) -> feagi_npu_neural::types::connectome::ConnectomeSnapshot {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };

        // Convert neuron array (lock once and clone all fields)
        let neuron_storage = self.neuron_storage.read().unwrap();
        let neurons = SerializableNeuronArray {
            count: neuron_storage.count(),
            capacity: neuron_storage.count(),
            // Convert T to f32 for serialization
            // Caught up to the current burst: the snapshot stores V as of `burst_count`, and
            // `apply_connectome_snapshot` sets every neuron's last-update burst to that value.
            membrane_potentials: (0..neuron_storage.count())
                .map(|i| {
                    crate::neural_dynamics::caught_up_membrane_charge(
                        &*neuron_storage,
                        i,
                        self.get_burst_count(),
                    )
                })
                .collect(),
            thresholds: neuron_storage
                .thresholds()
                .iter()
                .enumerate()
                .map(|(i, &v)| v.to_f32() + neuron_storage.threshold_fractions()[i])
                .collect(),
            leak_coefficients: neuron_storage.leak_coefficients().to_vec(),
            resting_potentials: neuron_storage
                .resting_potentials()
                .iter()
                .map(|&v| v.to_f32())
                .collect(),
            neuron_types: neuron_storage.neuron_types().to_vec(),
            refractory_periods: neuron_storage.refractory_periods().to_vec(),
            refractory_countdowns: neuron_storage.refractory_countdowns().to_vec(),
            excitabilities: neuron_storage.excitabilities().to_vec(),
            cortical_areas: neuron_storage.cortical_areas().to_vec(),
            coordinates: neuron_storage.coordinates().to_vec(),
            valid_mask: neuron_storage.valid_mask().to_vec(),
            threshold_limits: neuron_storage
                .threshold_limits()
                .iter()
                .map(|&v| v.to_f32())
                .collect(),
            consecutive_fire_counts: neuron_storage.consecutive_fire_counts().to_vec(),
            consecutive_fire_limits: neuron_storage.consecutive_fire_limits().to_vec(),
            snooze_periods: neuron_storage.snooze_periods().to_vec(),
            mp_charge_accumulation: neuron_storage.mp_charge_accumulation().to_vec(),
            constant_leaks: neuron_storage.constant_leaks().to_vec(),
        };
        drop(neuron_storage); // Release lock

        // Convert synapse array (lock once and clone all fields)
        let synapse_storage = self.synapse_storage.read().unwrap();
        let source_neurons = synapse_storage.source_neurons().to_vec();

        // Build source_index from source_neurons (for fast lookup)
        let mut source_index = ahash::AHashMap::new();
        for (idx, &source) in source_neurons.iter().enumerate() {
            source_index
                .entry(source)
                .or_insert_with(Vec::new)
                .push(idx);
        }

        let synapses = SerializableSynapseArray {
            count: synapse_storage.count(),
            capacity: synapse_storage.count(),
            source_neurons,
            target_neurons: synapse_storage.target_neurons().to_vec(),
            weights: synapse_storage.weights().to_vec(),
            postsynaptic_potentials: synapse_storage.postsynaptic_potentials().to_vec(),
            types: synapse_storage.types().to_vec(),
            delay_bursts: synapse_storage.delay_bursts().to_vec(),
            valid_mask: synapse_storage.valid_mask().to_vec(),
            source_index,
            edge_flags: synapse_storage.edge_flags().to_vec(),
            eligibility_traces: synapse_storage.eligibility_traces().to_vec(),
            modulation_groups: synapse_storage.modulation_groups().to_vec(),
        };
        drop(synapse_storage); // Release lock

        ConnectomeSnapshot {
            version: 1,
            neurons,
            synapses,
            cortical_area_names: self.area_id_to_name.read().unwrap().clone(),
            burst_count: self.get_burst_count(),
            power_amount: self.get_power_amount(),
            fire_ledger_window: 20, // Default value (fire_ledger doesn't expose window)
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
        }
    }

    /// Replace NPU neuron/synapse arrays with a previously exported snapshot.
    ///
    /// Architecture (regions, memory flags, plastic mappings) is not applied here;
    /// the service layer restores genome JSON first, then calls this method.
    #[cfg(feature = "connectome-io")]
    pub fn apply_connectome_snapshot(
        &mut self,
        snapshot: &feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ) -> Result<()> {
        snapshot
            .validate()
            .map_err(|e| FeagiError::RuntimeError(format!("Invalid connectome snapshot: {}", e)))?;

        self.reset_for_new_genome()?;

        // Area names must be restored before add_neurons_batch. That method looks up
        // each neuron's cortical index in `area_id_to_name`; reset clears that map.
        *self.area_id_to_name.write().unwrap() = snapshot.cortical_area_names.clone();

        let n = snapshot.neurons.count;
        if n > 0 {
            let pad_f32 = |src: &[f32], fill: f32| -> Vec<f32> {
                if src.len() == n {
                    src.to_vec()
                } else {
                    std::vec::from_elem(fill, n)
                }
            };
            let pad_u16 = |src: &[u16]| -> Vec<u16> {
                if src.len() == n {
                    src.to_vec()
                } else {
                    std::vec::from_elem(0, n)
                }
            };
            let pad_bool = |src: &[bool]| -> Vec<bool> {
                if src.len() == n {
                    src.to_vec()
                } else {
                    std::vec::from_elem(false, n)
                }
            };

            let mut x_coords = Vec::with_capacity(n);
            let mut y_coords = Vec::with_capacity(n);
            let mut z_coords = Vec::with_capacity(n);
            for i in 0..n {
                x_coords.push(snapshot.neurons.coordinates[i * 3]);
                y_coords.push(snapshot.neurons.coordinates[i * 3 + 1]);
                z_coords.push(snapshot.neurons.coordinates[i * 3 + 2]);
            }

            let thresholds: Vec<T> = snapshot
                .neurons
                .thresholds
                .iter()
                .map(|&v| T::from_f32(v))
                .collect();
            let threshold_limits: Vec<T> = pad_f32(&snapshot.neurons.threshold_limits, 0.0)
                .iter()
                .map(|&v| T::from_f32(v))
                .collect();
            let resting: Vec<T> = snapshot
                .neurons
                .resting_potentials
                .iter()
                .map(|&v| T::from_f32(v))
                .collect();

            self.add_neurons_batch(
                thresholds,
                threshold_limits,
                pad_f32(&snapshot.neurons.leak_coefficients, 0.0),
                pad_f32(&snapshot.neurons.constant_leaks, 0.0),
                resting,
                snapshot.neurons.neuron_types.clone(),
                snapshot.neurons.refractory_periods.clone(),
                pad_f32(&snapshot.neurons.excitabilities, 1.0),
                pad_u16(&snapshot.neurons.consecutive_fire_limits),
                pad_u16(&snapshot.neurons.snooze_periods),
                pad_bool(&snapshot.neurons.mp_charge_accumulation),
                snapshot.neurons.cortical_areas.clone(),
                x_coords,
                y_coords,
                z_coords,
            );

            {
                let mut storage = self.neuron_storage.write().unwrap();
                for i in 0..n {
                    let (membrane_level, membrane_fraction) =
                        T::split_charge(snapshot.neurons.membrane_potentials[i]);
                    storage.membrane_potentials_mut()[i] = membrane_level;
                    storage.membrane_fractions_mut()[i] = membrane_fraction;
                    // Exported V is already caught up to `snapshot.burst_count`.
                    storage.last_update_bursts_mut()[i] = snapshot.burst_count;
                    let (threshold_level, threshold_fraction) =
                        T::split_charge(snapshot.neurons.thresholds[i]);
                    storage.thresholds_mut()[i] = threshold_level;
                    storage.threshold_fractions_mut()[i] = threshold_fraction;
                    if i < snapshot.neurons.refractory_countdowns.len() {
                        storage.refractory_countdowns_mut()[i] =
                            snapshot.neurons.refractory_countdowns[i];
                    }
                    if i < snapshot.neurons.consecutive_fire_counts.len() {
                        storage.consecutive_fire_counts_mut()[i] =
                            snapshot.neurons.consecutive_fire_counts[i];
                    }
                    if i < snapshot.neurons.valid_mask.len() {
                        storage.valid_mask_mut()[i] = snapshot.neurons.valid_mask[i];
                    }
                }
            }
        }

        let s = snapshot.synapses.count;
        if s > 0 {
            let sources: Vec<NeuronId> = snapshot
                .synapses
                .source_neurons
                .iter()
                .take(s)
                .map(|&id| NeuronId(id))
                .collect();
            let targets: Vec<NeuronId> = snapshot
                .synapses
                .target_neurons
                .iter()
                .take(s)
                .map(|&id| NeuronId(id))
                .collect();
            let weights: Vec<SynapticWeight> = snapshot
                .synapses
                .weights
                .iter()
                .take(s)
                .map(|&w| SynapticWeight(w))
                .collect();
            let psps: Vec<SynapticPsp> = snapshot
                .synapses
                .postsynaptic_potentials
                .iter()
                .take(s)
                .map(|&p| SynapticPsp(p))
                .collect();
            let types: Vec<SynapseType> = snapshot
                .synapses
                .types
                .iter()
                .take(s)
                .map(|&t| {
                    if t == 1 {
                        SynapseType::Inhibitory
                    } else {
                        SynapseType::Excitatory
                    }
                })
                .collect();
            let delays: Vec<u8> = if snapshot.synapses.delay_bursts.len() == s {
                snapshot.synapses.delay_bursts.clone()
            } else {
                std::vec::from_elem(1, s)
            };
            let edge_flags = if snapshot.synapses.edge_flags.len() == s {
                Some(snapshot.synapses.edge_flags.clone())
            } else {
                None
            };

            self.add_synapses_batch(sources, targets, weights, psps, types, edge_flags, delays)?;
            if !snapshot.synapses.modulation_groups.is_empty() {
                let mut synapse_storage = self.synapse_storage.write().unwrap();
                synapse_storage.ensure_modulation_groups();
                for (index, group) in snapshot
                    .synapses
                    .modulation_groups
                    .iter()
                    .take(s)
                    .enumerate()
                {
                    synapse_storage.set_modulation_group(index, *group);
                }
            }

            if snapshot.synapses.eligibility_traces.len() == s {
                let mut storage = self.synapse_storage.write().unwrap();
                storage
                    .eligibility_traces_mut()
                    .copy_from_slice(&snapshot.synapses.eligibility_traces);
            }
            if snapshot.synapses.valid_mask.len() == s {
                let mut storage = self.synapse_storage.write().unwrap();
                storage
                    .valid_mask_mut()
                    .copy_from_slice(&snapshot.synapses.valid_mask);
            }
        }

        // add_synapses_batch updates storage only. Voxel/outgoing queries and
        // burst propagation read the propagation-engine index, which reset cleared.
        self.rebuild_synapse_index();

        self.burst_count
            .store(snapshot.burst_count, std::sync::atomic::Ordering::SeqCst);
        self.set_power_amount(snapshot.power_amount);
        Ok(())
    }

    // TODO: import_connectome needs refactoring for trait-based storage
    // Currently commented out - requires bulk load API in Storage traits
    // See issue: Direct field assignment doesn't work with trait-based storage

    /*
    /// Import connectome snapshot (for loading from file)
    ///
    /// This replaces the entire NPU state with data from a saved connectome.
    /// Import a connectome from a snapshot
    ///
    /// # Arguments
    /// * `snapshot` - The connectome snapshot to import
    ///
    /// # Note
    /// This method uses CPU backend by default for backward compatibility.
    /// Use `import_connectome_with_config()` to specify GPU configuration.
    #[cfg(feature = "connectome-io")]
    pub fn import_connectome(
        runtime: R,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot
    ) -> Result<Self, FeagiError> {
        Self::import_connectome_with_config(runtime, snapshot, None)
    }
    */

    // TODO: import_connectome_with_config needs refactoring for trait-based storage
    // Currently commented out pending bulk load API in Storage traits
    /*
    /// Import a connectome from a snapshot with optional GPU configuration
    ///
    /// # Arguments
    /// * `runtime` - Runtime implementation providing storage
    /// * `snapshot` - The connectome snapshot to import
    /// * `gpu_config` - Optional GPU configuration (None = default to CPU)
    #[cfg(feature = "connectome-io")]
    pub fn import_connectome_with_config(
        runtime: R,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
        gpu_config: Option<&crate::backend::GpuConfig>,
    ) -> Result<Self, FeagiError> {
        use tracing::info;

        // Convert neuron array using runtime
        let mut neuron_storage = runtime.create_neuron_storage(snapshot.neurons.capacity())
            .map_err(|e| FeagiError::RuntimeError(format!("Failed to create neuron storage: {:?}", e)))?;
        // Convert f32 from serialized data to T
        neuron_storage.membrane_potentials() = snapshot.neurons.membrane_potentials.iter().map(|&v| T::from_f32(v)).collect();
        neuron_storage.thresholds() = snapshot.neurons.thresholds.iter().map(|&v| T::from_f32(v)).collect();
        neuron_storage.leak_coefficients() = snapshot.neurons.leak_coefficients;
        neuron_storage.resting_potentials() = snapshot.neurons.resting_potentials.iter().map(|&v| T::from_f32(v)).collect();
        neuron_storage.neuron_types() = snapshot.neurons.neuron_types;
        neuron_storage.refractory_periods() = snapshot.neurons.refractory_periods;
        neuron_storage.refractory_countdowns() = snapshot.neurons.refractory_countdowns;
        neuron_storage.excitabilities() = snapshot.neurons.excitabilities;
        neuron_storage.cortical_areas() = snapshot.neurons.cortical_areas;
        neuron_storage.coordinates() = snapshot.neurons.coordinates;
        neuron_storage.valid_mask() = snapshot.neurons.valid_mask;

        // Convert synapse array using runtime
        let mut synapse_storage = runtime.create_synapse_storage(snapshot.synapses.capacity())
            .map_err(|e| FeagiError::RuntimeError(format!("Failed to create synapse storage: {:?}", e)))?;
        synapse_storage.source_neurons() = snapshot.synapses.source_neurons;
        synapse_storage.target_neurons() = snapshot.synapses.target_neurons;
        synapse_storage.weights() = snapshot.synapses.weights;
        synapse_storage.postsynaptic_potentials() = snapshot.synapses.postsynaptic_potentials;
        synapse_storage.types() = snapshot.synapses.types;
        synapse_storage.valid_mask() = snapshot.synapses.valid_mask;
        synapse_storage.source_index = snapshot.synapses.source_index;

        // Create backend based on GPU config and actual genome size
        let (backend_type, backend_config) = if let Some(config) = gpu_config {
            info!("🎮 Imported Connectome GPU Configuration:");
            info!("   Neurons: {}, Synapses: {}", neuron_storage.count(), synapse_storage.count());
            info!("   GPU enabled: {}", config.use_gpu);
            info!("   Hybrid mode: {}", config.hybrid_enabled);
            if config.hybrid_enabled {
                info!("   GPU threshold: {} synapses", config.gpu_threshold);
                if synapse_storage.count() >= config.gpu_threshold {
                    info!("   → Genome ABOVE threshold, GPU will be considered");
                } else {
                    info!("   → Genome BELOW threshold, CPU will be used");
                }
            }
            config.to_backend_selection()
        } else {
            (crate::backend::BackendType::CPU, crate::backend::BackendConfig::default())
        };

        // Create backend
        let backend = crate::backend::create_backend(
            backend_type,
            snapshot.neurons.capacity(),
            snapshot.synapses.capacity(),
            &backend_config,
        ).expect("Failed to create compute backend");

        info!("   ✓ Backend created: {}", backend.backend_name());

        Ok(Self {
            runtime: std::sync::Arc::new(runtime),
            neuron_storage: std::sync::RwLock::new(neuron_storage),
            synapse_storage: std::sync::RwLock::new(synapse_storage),
            fire_structures: std::sync::Mutex::new(FireStructures {
                fire_candidate_list: FireCandidateList::new(),
                current_fire_queue: FireQueue::new(),
                previous_fire_queue: FireQueue::new(),
                fire_ledger: FireLedger::new(snapshot.fire_ledger_window),
                fq_sampler: FQSampler::new(1000.0, SamplingMode::Unified),
                pending_sensory_injections: Vec::with_capacity(10000),
                pending_memory_injections: Vec::with_capacity(1024),
                memory_candidate_cortical_idx: AHashMap::new(),
                last_fcl_snapshot: Vec::new(),
                synaptic_arrival_schedule:
                    crate::synaptic_arrival_schedule::SynapticArrivalSchedule::default(),
                pending_replay_injections: Vec::new(),
            }),
            area_id_to_name: std::sync::RwLock::new(snapshot.cortical_area_names),
            propagation_engine: std::sync::RwLock::new(SynapticPropagationEngine::new()),
            stdp_mappings: std::sync::RwLock::new(AHashMap::new()),
            stdp_mapping_index: std::sync::RwLock::new(AHashMap::new()),
            learning_frozen_mappings: std::sync::RwLock::new(std::collections::HashSet::new()),
            learning_frozen_areas: std::sync::RwLock::new(std::collections::HashSet::new()),
            backend: std::sync::Mutex::new(backend),
            memory_replay_frames: std::sync::RwLock::new(AHashMap::new()),
            memory_replay_twin_map: std::sync::RwLock::new(AHashMap::new()),
            burst_count: std::sync::atomic::AtomicU64::new(snapshot.burst_count),
            power_amount: std::sync::atomic::AtomicU32::new(snapshot.power_amount.to_bits()),
            fatigue_active: std::sync::atomic::AtomicBool::new(false),
            power_neuron_id: std::sync::atomic::AtomicU32::new(POWER_NEURON_UNSET),
        }
    }
    END COMMENTED OUT */

    /// Get all neuron positions for a cortical area (for fast batch lookups)
    /// Returns Vec<(neuron_id, x, y, z)>
    pub fn get_neuron_positions_in_cortical_area(
        &self,
        cortical_area: u32,
    ) -> Vec<(u32, u32, u32, u32)> {
        let mut positions = Vec::new();

        for neuron_id in 0..self.neuron_storage.read().unwrap().count() {
            if self.neuron_storage.read().unwrap().valid_mask()[neuron_id]
                && self.neuron_storage.read().unwrap().cortical_areas()[neuron_id] == cortical_area
            {
                // Coordinates stored as flat array: [x0, y0, z0, x1, y1, z1, ...]
                let coord_idx = neuron_id * 3;
                positions.push((
                    neuron_id as u32,
                    self.neuron_storage.read().unwrap().coordinates()[coord_idx],
                    self.neuron_storage.read().unwrap().coordinates()[coord_idx + 1],
                    self.neuron_storage.read().unwrap().coordinates()[coord_idx + 2],
                ));
            }
        }

        positions
    }

    /// Update excitability for a single neuron (for live parameter changes)
    /// Returns true if successful, false if neuron doesn't exist
    pub fn update_neuron_excitability(&mut self, neuron_id: u32, excitability: f32) -> bool {
        let idx = neuron_id as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return false;
        }

        self.neuron_storage.write().unwrap().excitabilities_mut()[idx] =
            excitability.clamp(0.0, 1.0);
        true
    }

    /// Update firing threshold for a specific neuron
    /// Returns true if successful, false if neuron doesn't exist
    pub fn update_neuron_threshold(&mut self, neuron_id: u32, threshold: T) -> bool {
        let idx = neuron_id as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return false;
        }

        self.neuron_storage.write().unwrap().thresholds_mut()[idx] = threshold;
        self.neuron_storage
            .write()
            .unwrap()
            .threshold_fractions_mut()[idx] = 0.0;
        true
    }

    /// Store a linear firing threshold as a byte plus its leftover fraction.
    pub fn update_neuron_threshold_charge(&mut self, neuron_id: u32, threshold: f32) -> bool {
        let idx = neuron_id as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return false;
        }
        let (level, fraction) = T::split_charge(threshold);
        let mut storage = self.neuron_storage.write().unwrap();
        storage.thresholds_mut()[idx] = level;
        storage.threshold_fractions_mut()[idx] = fraction;
        true
    }

    /// Write linear thresholds onto neurons that were just appended at `start`.
    pub fn write_threshold_charges(&mut self, start: usize, values: &[f32]) {
        let mut storage = self.neuron_storage.write().unwrap();
        for (offset, &value) in values.iter().enumerate() {
            let idx = start + offset;
            if idx >= storage.count() {
                break;
            }
            let (level, fraction) = T::split_charge(value);
            storage.thresholds_mut()[idx] = level;
            storage.threshold_fractions_mut()[idx] = fraction;
        }
    }

    /// Update leak coefficient for a specific neuron
    /// Returns true if successful, false if neuron doesn't exist
    pub fn update_neuron_leak(&mut self, neuron_id: u32, leak_coefficient: f32) -> bool {
        let idx = neuron_id as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return false;
        }

        let burst = self.get_burst_count();
        crate::neural_dynamics::set_leak_with_catch_up(
            &mut *self.neuron_storage.write().unwrap(),
            idx,
            leak_coefficient.clamp(0.0, 1.0),
            burst,
        );
        true
    }

    /// Update resting potential for a specific neuron
    /// Returns true if successful, false if neuron doesn't exist
    pub fn update_neuron_resting_potential(
        &mut self,
        neuron_id: u32,
        resting_potential: T,
    ) -> bool {
        let idx = neuron_id as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return false;
        }

        self.neuron_storage
            .write()
            .unwrap()
            .resting_potentials_mut()[idx] = resting_potential;
        true
    }

    /// Update excitability for all neurons in a cortical area (for bulk parameter changes)
    /// Returns number of neurons updated
    pub fn update_cortical_area_excitability(
        &mut self,
        cortical_area: u32,
        excitability: f32,
    ) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| {
            p.excitability = excitability.clamp(0.0, 1.0)
        });
        let clamped_excitability = excitability.clamp(0.0, 1.0);
        let mut updated_count = 0;

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.excitabilities_mut()[idx] = clamped_excitability;
                updated_count += 1;
            }
        }
        // Modulator path locks the engine before storage: release storage first.
        drop(neuron_storage_write);
        // The edit is the new baseline for any subscribed modulator.
        self.rebase_modulated_area_param(
            cortical_area,
            feagi_structures::genomic::ModulatorKind::FiringProbability,
        );

        updated_count
    }

    /// Update refractory period for all neurons in a cortical area (bulk parameter change)
    pub fn update_cortical_area_refractory_period(
        &mut self,
        cortical_area: u32,
        refractory_period: u16,
    ) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| p.refractory_period = refractory_period);
        info!("[RUST-UPDATE] update_cortical_area_refractory_period: cortical_area={}, refractory_period={}",
                 cortical_area, refractory_period);

        let mut updated_count = 0;

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                // Get the actual neuron_id for this array index
                let neuron_id = idx as u32;

                // Update base refractory period (used when neuron fires)
                neuron_storage_write.refractory_periods_mut()[idx] = refractory_period;

                // CRITICAL FIX: Do NOT set countdown here!
                // The countdown should only be set AFTER a neuron fires.
                // Setting it now would block the neuron immediately, which is backward.

                // Only clear countdown if setting refractory to 0 (allow immediate firing)
                if refractory_period == 0 {
                    neuron_storage_write.refractory_countdowns_mut()[idx] = 0;
                }

                // Reset consecutive fire count when applying a new period to avoid
                // stale state causing unexpected immediate extended refractory.
                neuron_storage_write.consecutive_fire_counts_mut()[idx] = 0;

                updated_count += 1;

                // Log first few neurons (show actual neuron_id, not array index!)
                if updated_count <= 3 {
                    info!(
                        "[RUST-BATCH-UPDATE]   Neuron {}: refractory_period={}, countdown={}",
                        neuron_id,
                        refractory_period,
                        neuron_storage_write.refractory_countdowns()[idx]
                    );
                }
            }
        }

        updated_count
    }

    /// Update threshold for all neurons in a cortical area (bulk parameter change)
    pub fn update_cortical_area_threshold(&mut self, cortical_area: u32, threshold: f32) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| p.threshold = threshold);
        let mut updated_count = 0;

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                let (level, fraction) = T::split_charge(threshold);
                neuron_storage_write.thresholds_mut()[idx] = level;
                neuron_storage_write.threshold_fractions_mut()[idx] = fraction;
                updated_count += 1;
            }
        }
        // Modulator path locks the engine before storage: release storage first.
        drop(neuron_storage_write);
        // The edit is the new baseline for any subscribed modulator.
        self.rebase_modulated_area_param(
            cortical_area,
            feagi_structures::genomic::ModulatorKind::FiringThreshold,
        );

        updated_count
    }

    /// Update firing threshold limit (upper bound) for all neurons in a cortical area.
    ///
    /// Semantics:
    /// - limit == 0.0: no upper bound (neuron fires if MP >= threshold)
    /// - limit  > 0.0: neuron fires only if threshold <= MP <= limit
    ///
    /// This defines the firing window for neurons in the area.
    pub fn update_cortical_area_threshold_limit(
        &mut self,
        cortical_area: u32,
        limit: f32,
    ) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| {
            p.threshold_limit = if limit == 0.0 { f32::MAX } else { limit };
        });
        let mut updated_count = 0;
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // SIMD-friendly encoding: 0.0 means "no upper bound".
        // Internally, "no upper bound" is represented as T::max_value().
        let encoded_limit = if limit == 0.0 {
            T::max_value()
        } else {
            T::from_f32(limit)
        };

        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.threshold_limits_mut()[idx] = encoded_limit;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Update thresholds with spatial gradient for all neurons in a cortical area.
    ///
    /// Applies position-based threshold calculation WITHOUT rebuilding neurons:
    /// `threshold = base + (x * inc_x) + (y * inc_y) + (z * inc_z)`
    ///
    /// This allows dynamic adjustment of spatial gradients without neuron recreation.
    /// Uses each neuron's stored (x, y, z) position for calculation.
    ///
    /// # Arguments
    /// * `cortical_area` - Cortical area index
    /// * `base_threshold` - Base firing threshold
    /// * `increment_x/y/z` - Spatial gradient increments
    ///
    /// # Returns
    /// Number of neurons updated
    pub fn update_cortical_area_threshold_with_gradient(
        &mut self,
        cortical_area: u32,
        base_threshold: f32,
        increment_x: f32,
        increment_y: f32,
        increment_z: f32,
    ) -> usize {
        let mut updated_count = 0;

        // Fast path: if all increments are 0, just set uniform threshold
        if increment_x == 0.0 && increment_y == 0.0 && increment_z == 0.0 {
            return self.update_cortical_area_threshold(cortical_area, base_threshold);
        }

        // Acquire write lock once for all updates
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                // Read neuron's actual stored position (interleaved: x,y,z,x,y,z,...)
                let coord_idx = idx * 3;
                let coords = neuron_storage_write.coordinates();
                let x = coords[coord_idx];
                let y = coords[coord_idx + 1];
                let z = coords[coord_idx + 2];

                // Calculate position-based threshold
                let threshold = base_threshold
                    + (x as f32 * increment_x)
                    + (y as f32 * increment_y)
                    + (z as f32 * increment_z);

                // Update threshold (coordinates borrow is dropped here)
                let (level, fraction) = T::split_charge(threshold);
                neuron_storage_write.thresholds_mut()[idx] = level;
                neuron_storage_write.threshold_fractions_mut()[idx] = fraction;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Update leak coefficient for all neurons in a cortical area (bulk parameter change)
    pub fn update_cortical_area_leak(&mut self, cortical_area: u32, leak: f32) -> usize {
        let mut updated_count = 0;
        let leak = leak.clamp(0.0, 1.0);
        let burst = self.get_burst_count();

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                crate::neural_dynamics::set_leak_with_catch_up(
                    &mut *neuron_storage_write,
                    idx,
                    leak,
                    burst,
                );
                updated_count += 1;
            }
        }
        // Burst path locks the registry before storage: release storage first.
        drop(neuron_storage_write);

        // An explicit leak edit is the homeostat's new starting point, not something to overwrite.
        if updated_count > 0 {
            if let Ok(mut g) = self.rate_modulated_leak.lock() {
                g.reseed_leak(cortical_area, leak);
            }
        }
        // The edit is the new baseline for any subscribed modulator.
        self.rebase_modulated_area_param(
            cortical_area,
            feagi_structures::genomic::ModulatorKind::Leak,
        );

        updated_count
    }

    /// Update the constant leak for all neurons in a cortical area (bulk parameter change).
    ///
    /// A negative or non-finite value changes nothing and returns 0.
    pub fn update_cortical_area_constant_leak(
        &mut self,
        cortical_area: u32,
        constant_leak: f32,
    ) -> usize {
        if !constant_leak.is_finite() || constant_leak < 0.0 {
            return 0;
        }
        let mut updated_count = 0;
        let burst = self.get_burst_count();
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                crate::neural_dynamics::set_constant_leak_with_catch_up(
                    &mut *neuron_storage_write,
                    idx,
                    constant_leak,
                    burst,
                );
                updated_count += 1;
            }
        }
        drop(neuron_storage_write);
        // The edit is the new baseline for any subscribed modulator.
        self.rebase_modulated_area_param(
            cortical_area,
            feagi_structures::genomic::ModulatorKind::ConstantLeak,
        );
        updated_count
    }

    /// Replace the modulator instances the burst engine evaluates.
    pub fn set_modulator_bindings(&self, bindings: Vec<crate::modulator_engine::ModulatorBinding>) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .set_bindings(bindings);
        self.refresh_transmission_factors();
    }

    /// Push the engine's current transmission factors into propagation, so a newly
    /// bound or allocated gate group is closed before the first burst commits a signal.
    fn refresh_transmission_factors(&self) {
        let (factors, active) = {
            let modulators = self.modulator_engine.lock().expect("modulator engine lock");
            (
                modulators.transmission_factors(),
                modulators.transmission_active(),
            )
        };
        if let Ok(mut propagation) = self.propagation_engine.write() {
            if active {
                propagation.set_transmission_factors(factors);
            } else {
                propagation.clear_transmission_factors();
            }
        }
    }

    /// Area cortical index to neuromodulator instance ids.
    pub fn set_modulator_area_subscriptions(&self, subscriptions: AHashMap<u32, Vec<String>>) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .set_area_subscriptions(subscriptions);
    }

    /// Modulator instance ids a cortical area subscribes to, as pushed into the engine.
    pub fn modulator_area_subscriptions(&self, cortical_idx: u32) -> Vec<String> {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .area_subscriptions(cortical_idx)
    }

    /// Whether a subscribed `memory.formation` modulator blocks new memory neurons in this
    /// area right now. Read once per area per burst by the plasticity service.
    pub fn memory_formation_suppressed(&self, cortical_idx: u32) -> bool {
        self.modulator_engine
            .lock()
            .map(|m| m.memory_formation_suppressed(cortical_idx))
            .unwrap_or(false)
    }

    /// Whether a subscribed `memory.freeze` modulator is active for this area right now.
    /// Read once per area per burst by the plasticity service.
    pub fn memory_freeze_active(&self, cortical_idx: u32) -> bool {
        self.modulator_engine
            .lock()
            .map(|m| m.memory_freeze_active(cortical_idx))
            .unwrap_or(false)
    }

    /// Committed `memory.forget` signal for this area, if it subscribes.
    pub fn memory_forget_commit(
        &self,
        cortical_idx: u32,
    ) -> Option<crate::modulator_engine::MemoryForgetCommit> {
        self.modulator_engine
            .lock()
            .ok()
            .and_then(|m| m.memory_forget_commit(cortical_idx))
    }

    /// Neuron ids in `cortical_idx` whose fire on `timestep` is a chain recall or an
    /// associative recall. `AreaNotTracked` means [`crate::fire_ledger::ensure_forget_recall_ledger`]
    /// did not run before the archive the plasticity pass is reading.
    pub fn forget_recall_ids(
        &self,
        cortical_idx: u32,
        timestep: u64,
    ) -> std::result::Result<Vec<u32>, crate::fire_ledger::ForgetRecallRead> {
        use crate::fire_ledger::{FireLedgerError, ForgetRecallRead};
        let structures = self
            .fire_structures
            .lock()
            .map_err(|err| ForgetRecallRead::Unavailable(format!("fire structures lock: {err}")))?;
        let frames = structures
            .fire_ledger
            .get_recent_frames_with_kinds(cortical_idx, 1)
            .map_err(|err| match err {
                FireLedgerError::AreaNotTracked { cortical_idx } => {
                    ForgetRecallRead::AreaNotTracked { cortical_idx }
                }
                other => ForgetRecallRead::Unavailable(other.to_string()),
            })?;
        let Some(frame) = frames.iter().find(|frame| frame.timestep == timestep) else {
            return Err(ForgetRecallRead::Unavailable(format!(
                "fire ledger has no frame for burst {timestep} in area {cortical_idx}"
            )));
        };
        let mut ids = Vec::new();
        for (kind, bitmap) in &frame.kinds {
            if *kind == FIRE_KIND_CHAIN_RECALL || *kind == FIRE_KIND_ASSOCIATIVE_RECALL {
                ids.extend(bitmap.iter());
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    /// Advance the recording state of every capture-subscribed memory area to `burst`.
    fn tick_memory_capture(&self, burst: u64, chains: &mut crate::memory_chain::ReplayChains) {
        let states: Vec<(u32, bool)> = match self.modulator_engine.lock() {
            Ok(modulators) => modulators.memory_capture_states().collect(),
            Err(_) => return,
        };
        let Ok(mut capture) = self.memory_capture.lock() else {
            return;
        };
        if states.is_empty() && !capture.recording_areas().next().is_some() {
            return;
        }
        capture.tick(burst, &states);
        chains.sync_recording(capture.recording_areas());
    }

    /// Set (or clear) an area's `capture_max_bursts`: the burst count of one recording piece.
    pub fn set_memory_capture_max_bursts(&self, area_idx: u32, max_bursts: Option<u32>) {
        if let Ok(mut capture) = self.memory_capture.lock() {
            capture.set_max_bursts(area_idx, max_bursts);
        }
    }

    /// Register the `sequential_memory` loop of a memory area: the parameters every episode
    /// link of the area is inserted with.
    pub fn register_sequential_loop(
        &self,
        area_idx: u32,
        params: crate::memory_capture::SequentialLoopParams,
    ) {
        if let Ok(mut capture) = self.memory_capture.lock() {
            capture.set_loop(area_idx, params);
        }
        // Memory-neuron sources of this brain may now carry flagged links: the propagation
        // filter switches on (it stays off, and free, for a brain with no loop).
        self.propagation_engine
            .write()
            .unwrap()
            .sequential_links_possible = true;
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures.replay_chains.loop_areas.insert(area_idx);
        fire_structures.replay_chains.refresh_engaged();
    }

    /// Forget an area's loop registration. Returns whether one existed. Links are not touched;
    /// see [`Self::remove_sequential_links`].
    pub fn unregister_sequential_loop(&self, area_idx: u32) -> bool {
        let had = self
            .memory_capture
            .lock()
            .map(|mut capture| capture.clear_loop(area_idx))
            .unwrap_or(false);
        let mut fire_structures = self.fire_structures.lock().unwrap();
        fire_structures.replay_chains.forget_area(area_idx);
        had
    }

    /// Stamp the ranked successors of the listed source states (best first). The plasticity
    /// service ranks them (it owns the neuron columns); the NPU only reads the order. A source
    /// with an empty list loses its entry.
    pub fn set_successor_order(&self, ranked: Vec<(u32, Vec<u32>)>) {
        self.fire_structures
            .lock()
            .unwrap()
            .replay_chains
            .stamp_order(ranked);
    }

    /// Add, replace or forget episode neurons: each upsert is an episode neuron id with its
    /// ordered member ids. A recall of an episode neuron starts a chain at its first member (see
    /// [`Self::memory_chain_pass`]). Derived data, stamped by the plasticity service.
    pub fn set_episode_members(&self, upserts: Vec<(u32, Vec<u32>)>, removed: &[u32]) {
        self.fire_structures
            .lock()
            .unwrap()
            .replay_chains
            .stamp_episodes(upserts, removed);
    }

    /// Episode neurons the NPU knows, `(episode id, members)`, sorted by id (tests and tooling).
    pub fn episode_members_known(&self) -> Vec<(u32, Vec<u32>)> {
        let fire_structures = self.fire_structures.lock().unwrap();
        let mut out: Vec<(u32, Vec<u32>)> = fire_structures
            .replay_chains
            .episodes
            .iter()
            .map(|(id, members)| (*id, members.clone()))
            .collect();
        out.sort_unstable_by_key(|(id, _)| *id);
        out
    }

    /// Every live episode link `(source, target)` whose source belongs to `area_idx` (cold
    /// path: scans the synapse array). The service uses it to rebuild its ranking after a load.
    pub fn sequential_edges(&self, area_idx: u32) -> Vec<(u32, u32)> {
        let Some(cortical) = self.cortical_id_for_index(area_idx) else {
            return Vec::new();
        };
        let engine = self.propagation_engine.read().unwrap();
        let storage = self.synapse_storage.read().unwrap();
        (0..storage.count())
            .filter(|&i| {
                storage.valid_mask()[i]
                    && storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0
                    && engine
                        .neuron_to_area
                        .get(&NeuronId(storage.source_neurons()[i]))
                        == Some(&cortical)
            })
            .map(|i| (storage.source_neurons()[i], storage.target_neurons()[i]))
            .collect()
    }

    /// Whether a chain replay is running in the area right now.
    pub fn chain_replay_active(&self, area_idx: u32) -> bool {
        self.fire_structures
            .lock()
            .unwrap()
            .replay_chains
            .chains
            .contains_key(&area_idx)
    }

    /// Replays blocked so far, `(by a running chain, by recording)`. A tonic capture driver
    /// keeps the second one rising: the twin stays silent while the area records.
    pub fn memory_replay_blocked_counts(&self) -> (u64, u64) {
        let fire_structures = self.fire_structures.lock().unwrap();
        (
            fire_structures.replay_chains.blocked_by_lockout,
            fire_structures.replay_chains.blocked_by_recording,
        )
    }

    /// Replays of one memory area blocked so far, `(by a running chain, by recording)`.
    pub fn memory_replay_blocked_counts_for_area(&self, area_idx: u32) -> (u64, u64) {
        let fire_structures = self.fire_structures.lock().unwrap();
        fire_structures
            .replay_chains
            .blocked_by_area
            .get(&area_idx)
            .copied()
            .unwrap_or((0, 0))
    }

    /// The registered `sequential_memory` loop of a memory area, if it has one.
    pub fn sequential_loop_params(
        &self,
        area_idx: u32,
    ) -> Option<crate::memory_capture::SequentialLoopParams> {
        self.memory_capture
            .lock()
            .ok()
            .and_then(|capture| capture.loop_params(area_idx))
    }

    /// Whether the area is inside a recording session right now (the NPU's own view, as of the
    /// last committed burst).
    pub fn memory_capture_recording(&self, area_idx: u32) -> bool {
        self.memory_capture
            .lock()
            .map(|capture| capture.is_recording(area_idx))
            .unwrap_or(false)
    }

    /// Everything the plasticity service needs for one pass: the recording boundary events since
    /// the last call, the loop parameters and the magnitude of each recording area. Returns at
    /// once, with nothing, for a brain with no capture subscription and no loop.
    pub fn take_capture_work(&self) -> crate::memory_capture::CaptureWork {
        let mut work = crate::memory_capture::CaptureWork::default();
        let recording: Vec<u32> = {
            let Ok(mut capture) = self.memory_capture.lock() else {
                return work;
            };
            if capture.is_idle() {
                return work;
            }
            work.events = capture.drain_events();
            work.stale_areas = capture.drain_stale();
            work.loops = capture.loops().clone();
            capture.recording_areas().collect()
        };
        if !recording.is_empty() {
            if let Ok(modulators) = self.modulator_engine.lock() {
                for area in recording {
                    work.magnitudes
                        .insert(area, modulators.memory_capture_magnitude(area));
                }
            }
        }
        work
    }

    /// Insert episode links `(source, target)` for a memory area, in order, with the loop's
    /// PSP, type and delay, the loop's modulation group and the sequential edge flag.
    ///
    /// Incremental: the synapse is appended to storage and its index entry is pushed onto the
    /// propagation index, with no rebuild. A link that already exists (same pair, flag set) is
    /// left as it is. Returns how many links were added; 0 when the area has no loop.
    pub fn add_sequential_links(&self, area_idx: u32, pairs: &[(u32, u32)]) -> usize {
        self.add_sequential_links_inserted(area_idx, pairs).len()
    }

    /// Like [`Self::add_sequential_links`], returning the pairs that were actually inserted
    /// (a duplicate or a failed insert is not in the result).
    pub fn add_sequential_links_inserted(
        &self,
        area_idx: u32,
        pairs: &[(u32, u32)],
    ) -> Vec<(u32, u32)> {
        if pairs.is_empty() {
            return Vec::new();
        }
        let Some(params) = self.sequential_loop_params(area_idx) else {
            return Vec::new();
        };
        let mut inserted: Vec<(u32, u32)> = Vec::new();
        {
            let mut storage = self.synapse_storage.write().unwrap();
            let mut engine = self.propagation_engine.write().unwrap();
            for &(source, target) in pairs {
                let exists = engine
                    .synapse_index
                    .get(&NeuronId(source))
                    .map(|indices| {
                        indices.iter().any(|&i| {
                            i < storage.count()
                                && storage.valid_mask()[i]
                                && storage.target_neurons()[i] == target
                                && storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0
                        })
                    })
                    .unwrap_or(false);
                if exists {
                    continue;
                }
                let Ok(idx) = storage.add_synapse(
                    source,
                    target,
                    params.weight,
                    params.psp,
                    params.synapse_type as u8,
                    SYNAPSE_EDGE_SEQUENTIAL_MEMORY,
                    params.delay_bursts.max(1),
                ) else {
                    continue;
                };
                if params.modulation_group != 0 {
                    storage.set_modulation_group(idx, params.modulation_group);
                }
                engine
                    .synapse_index
                    .entry(NeuronId(source))
                    .or_default()
                    .push(idx);
                inserted.push((source, target));
            }
        }
        if !inserted.is_empty() {
            self.note_synapses_created_for_area(area_idx, inserted.len());
        }
        inserted
    }

    /// Move the health-facing synapse counters for `count` synapses created inside one area.
    fn note_synapses_created_for_area(&self, area_idx: u32, count: usize) {
        let state = feagi_state_manager::StateManager::instance();
        if let Some(manager) = state.try_read() {
            manager.note_synaptic_plasticity_change();
            if let Some(id) = self.cortical_id_for_index(area_idx) {
                manager.add_cortical_area_outgoing_synapses(&id.as_base_64(), count);
                manager.add_cortical_area_incoming_synapses(&id.as_base_64(), count);
            }
            manager
                .get_core_state()
                .add_synapse_count(u32::try_from(count).unwrap_or(u32::MAX));
        };
    }

    /// Cortical id to loop parameters for every area with a loop (cold path helper).
    fn sequential_loops_by_cortical_id(
        &self,
    ) -> AHashMap<CorticalID, (u32, crate::memory_capture::SequentialLoopParams)> {
        let loops: Vec<(u32, crate::memory_capture::SequentialLoopParams)> = self
            .memory_capture
            .lock()
            .map(|capture| capture.loops().iter().map(|(k, v)| (*k, *v)).collect())
            .unwrap_or_default();
        loops
            .into_iter()
            .filter_map(|(idx, params)| Some((self.cortical_id_for_index(idx)?, (idx, params))))
            .collect()
    }

    /// Re-stamp the loop's modulation group and PSP onto every episode link of every area that
    /// has a loop. Used after a mapping edit and after a connectome load (lite rows carry the
    /// edge flag but no modulation group). Returns how many links were stamped.
    pub fn restamp_sequential_links(&self) -> usize {
        let by_cortical = self.sequential_loops_by_cortical_id();
        if by_cortical.is_empty() {
            return 0;
        }
        let engine = self.propagation_engine.read().unwrap();
        let mut storage = self.synapse_storage.write().unwrap();
        let mut stamped = 0usize;
        for i in 0..storage.count() {
            if !storage.valid_mask()[i]
                || storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY == 0
            {
                continue;
            }
            let source = NeuronId(storage.source_neurons()[i]);
            let Some((_, params)) = engine
                .neuron_to_area
                .get(&source)
                .and_then(|cortical| by_cortical.get(cortical))
            else {
                continue;
            };
            storage.postsynaptic_potentials_mut()[i] = params.psp;
            if params.modulation_group != 0 {
                storage.set_modulation_group(i, params.modulation_group);
            }
            stamped += 1;
        }
        drop(storage);
        drop(engine);
        // The links may have come from a load or an edit: the service rebuilds its ranking.
        if let Ok(mut capture) = self.memory_capture.lock() {
            for (idx, _) in by_cortical.values() {
                capture.mark_stale(*idx);
            }
        }
        stamped
    }

    /// Remove every episode link whose source neuron belongs to `area_idx` (its loop mapping was
    /// deleted). Returns how many were removed.
    pub fn remove_sequential_links(&self, area_idx: u32) -> usize {
        let Some(cortical) = self.cortical_id_for_index(area_idx) else {
            return 0;
        };
        let engine = self.propagation_engine.read().unwrap();
        let mut storage = self.synapse_storage.write().unwrap();
        let doomed: Vec<usize> = (0..storage.count())
            .filter(|&i| {
                storage.valid_mask()[i]
                    && storage.edge_flags()[i] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0
                    && engine
                        .neuron_to_area
                        .get(&NeuronId(storage.source_neurons()[i]))
                        == Some(&cortical)
            })
            .collect();
        let mut removed = 0usize;
        for i in doomed {
            if storage.remove_synapse(i).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// Like [`Self::remove_synapses_between`], but a synapse whose edge flags intersect
    /// `spare_flags` is kept. A mapping edit uses it to spare the episode links.
    ///
    /// NOTE: like the unflagged call, this does NOT rebuild the synapse index.
    pub fn remove_synapses_between_sparing(
        &mut self,
        sources: Vec<NeuronId>,
        targets: Vec<NeuronId>,
        spare_flags: u8,
    ) -> usize {
        if sources.is_empty() || targets.is_empty() {
            return 0;
        }
        let source_set: AHashSet<u32> = sources.into_iter().map(|n| n.0).collect();
        let target_set: AHashSet<u32> = targets.into_iter().map(|n| n.0).collect();
        let mut synapse_storage = self.synapse_storage.write().unwrap();
        let mut to_remove = Vec::new();
        for idx in 0..synapse_storage.count() {
            if !synapse_storage.valid_mask()[idx]
                || synapse_storage.edge_flags()[idx] & spare_flags != 0
            {
                continue;
            }
            if source_set.contains(&synapse_storage.source_neurons()[idx])
                && target_set.contains(&synapse_storage.target_neurons()[idx])
            {
                to_remove.push(idx);
            }
        }
        let mut total_removed = 0usize;
        for idx in to_remove {
            if synapse_storage.remove_synapse(idx).is_ok() {
                total_removed += 1;
            }
        }
        total_removed
    }

    /// Whether a subscribed `memory.capture` modulator is active for this area right now.
    /// Query only: nothing consumes it yet.
    pub fn memory_capture_active(&self, cortical_idx: u32) -> bool {
        self.modulator_engine
            .lock()
            .map(|m| m.memory_capture_active(cortical_idx))
            .unwrap_or(false)
    }

    /// Whether a memory area is held as a full snapshot right now: the brain's learning-freeze
    /// switch for the area, or an active `memory.freeze` modulator. One answer for both.
    pub fn memory_area_learning_frozen(&self, cortical_idx: u32) -> bool {
        self.learning_frozen_areas
            .read()
            .unwrap()
            .contains(&cortical_idx)
            || self.memory_freeze_active(cortical_idx)
    }

    /// Set or clear the learning-freeze switch of one area (modulator state is separate).
    pub fn set_area_learning_frozen(&self, cortical_idx: u32, frozen: bool) {
        let mut set = self.learning_frozen_areas.write().unwrap();
        if frozen {
            set.insert(cortical_idx);
        } else {
            set.remove(&cortical_idx);
        }
    }

    /// Areas whose learning-freeze switch is on (sorted), without the modulator state.
    pub fn learning_frozen_area_switches(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .learning_frozen_areas
            .read()
            .unwrap()
            .iter()
            .copied()
            .collect();
        v.sort_unstable();
        v
    }

    /// Mappings whose learning-freeze switch is on (sorted).
    pub fn learning_frozen_mapping_switches(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = self
            .learning_frozen_mappings
            .read()
            .unwrap()
            .iter()
            .copied()
            .collect();
        v.sort_unstable();
        v
    }

    /// Replace both switch sets (snapshot restore). Does not require registered mappings.
    pub fn restore_learning_frozen(&self, areas: Vec<u32>, mappings: Vec<(u32, u32)>) {
        *self.learning_frozen_areas.write().unwrap() = areas.into_iter().collect();
        *self.learning_frozen_mappings.write().unwrap() = mappings.into_iter().collect();
    }

    /// Drop every switch that names this area (area delete).
    pub fn clear_learning_frozen_for_area(&self, cortical_idx: u32) {
        self.learning_frozen_areas
            .write()
            .unwrap()
            .remove(&cortical_idx);
        self.learning_frozen_mappings
            .write()
            .unwrap()
            .retain(|(src, dst)| *src != cortical_idx && *dst != cortical_idx);
    }

    /// Drop the freeze switch of one mapping A->B (mapping delete), so a mapping created later
    /// for the same pair starts unfrozen.
    pub fn clear_learning_frozen_for_mapping(&self, src_cortical_idx: u32, dst_cortical_idx: u32) {
        self.learning_frozen_mappings
            .write()
            .unwrap()
            .remove(&(src_cortical_idx, dst_cortical_idx));
    }

    /// Cortical indices whose neurons run the spike-train state machine.
    pub fn set_spike_train_areas(&self, areas: AHashSet<u32>) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .set_spike_train_areas(areas);
    }

    /// Cortical indices where homeostatic leak writes the modulator baseline.
    pub fn set_homeostatic_leak_areas(&self, areas: AHashSet<u32>) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .set_homeostatic_leak_areas(areas);
    }

    /// Allocate or reuse a synaptic modulation group for these instance ids.
    pub fn allocate_modulation_group(&self, instance_ids: &[String]) -> u16 {
        let group = self
            .modulator_engine
            .lock()
            .expect("modulator engine lock")
            .allocate_group(instance_ids);
        self.refresh_transmission_factors();
        group
    }

    /// Follow a genome modulator rename in the modulation group table and area subscriptions.
    pub fn rename_modulator_instance(&self, old_id: &str, new_id: &str) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .rename_instance(old_id, new_id);
    }

    /// Follow a genome modulator delete in the modulation group table and area subscriptions.
    pub fn remove_modulator_instance(&self, id: &str) {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .remove_instance(id);
    }

    /// Instance ids a modulation group currently resolves to.
    pub fn modulation_group_instance_ids(&self, group: u16) -> Vec<String> {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .group_instance_ids(group)
    }

    /// Whether any of these instance ids is a `synaptic.reward` modulator (allocates nothing).
    pub fn modulator_ids_include_reward(&self, instance_ids: &[String]) -> bool {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .ids_include_reward(instance_ids)
    }

    /// Authored full-strength reward of a driver area, if that driver is a Reward instance.
    pub fn authored_reward_signal(&self, driver_cortical_idx: u32) -> Option<f32> {
        self.modulator_engine
            .lock()
            .expect("modulator engine lock")
            .authored_reward_signal(driver_cortical_idx)
    }

    /// Re-read one area parameter as the baseline and reapply the active factor.
    pub fn rebase_modulated_area_param(
        &self,
        cortical_idx: u32,
        kind: feagi_structures::genomic::ModulatorKind,
    ) {
        if let (Ok(mut engine), Ok(mut storage)) =
            (self.modulator_engine.lock(), self.neuron_storage.write())
        {
            engine.rebase_area_param(&mut *storage, cortical_idx, kind, self.get_burst_count());
        }
    }

    /// Restore and free baselines that no longer have a subscription.
    pub fn release_unused_modulator_baselines(&self) {
        if let (Ok(mut engine), Ok(mut storage)) =
            (self.modulator_engine.lock(), self.neuron_storage.write())
        {
            engine.release_unused_baselines(&mut *storage, self.get_burst_count());
        }
    }

    /// (Re)register or clear rate-modulated leak for a cortical area. See `neural/docs/rate_modulated_leak.md`.
    ///
    /// When the new config disables the homeostat (or is invalid) the area is de-registered.
    /// If it was previously registered this resets every neuron's leak to `base_leak` so that
    /// per-neuron adjustments from the homeostat do not persist after it is disabled.
    pub fn sync_rate_modulated_leak_from_cortical_property(
        &mut self,
        cortical_idx: u32,
        value: &serde_json::Value,
        base_leak: f32,
        neuron_global_indices: Vec<usize>,
    ) {
        let prev_target = self
            .rate_modulated_leak
            .lock()
            .ok()
            .and_then(|g| g.leak_target(cortical_idx));

        let registered = match self.rate_modulated_leak.lock() {
            Ok(mut g) => {
                g.sync_cortical(cortical_idx, value, base_leak, neuron_global_indices);
                g.contains(cortical_idx)
            }
            Err(_) => false,
        };

        // If the area was registered before and is now de-registered, reset per-neuron leaks
        // to the area's base leak so the homeostat's last adjustments do not persist.
        let now_target = self
            .rate_modulated_leak
            .lock()
            .ok()
            .and_then(|g| g.leak_target(cortical_idx));
        use crate::rate_modulated_leak::LeakTarget;
        // Leaving coefficient mode (disabled, or switched to leak current): put g back to base.
        if prev_target == Some(LeakTarget::Coefficient)
            && now_target != Some(LeakTarget::Coefficient)
        {
            self.update_cortical_area_leak(cortical_idx, base_leak);
        }
        // Leaving current mode: the leak current goes back to 0.
        if prev_target == Some(LeakTarget::Current) && now_target != Some(LeakTarget::Current) {
            self.zero_area_homeostatic_leak_currents(cortical_idx);
        }
        // The homeostat reads firing from the main fire ledger, so the area must be tracked.
        // Registry lock is released first: the burst path locks fire_structures, then the registry.
        if registered {
            if let Ok(mut fs) = self.fire_structures.lock() {
                // Never shrink an existing window; only track when absent.
                if fs.fire_ledger.get_tracked_window(cortical_idx).is_err() {
                    if let Err(e) = fs.fire_ledger.track_area(cortical_idx, 1) {
                        tracing::warn!(
                            "rate_modulated_leak: failed to track cortical_idx {} in fire ledger: {}",
                            cortical_idx,
                            e
                        );
                    }
                }
            }
        }
        // Keep the modulator engine's homeostatic set in step with the registry so leak
        // modulators see a refreshed baseline. Locked alone, after the locks above ended.
        if let Ok(mut m) = self.modulator_engine.lock() {
            // Current mode never writes g, so it is not a homeostatic leak area.
            if registered && now_target == Some(LeakTarget::Coefficient) {
                m.add_homeostatic_leak_area(cortical_idx);
            } else {
                m.remove_homeostatic_leak_area(cortical_idx);
            }
        }
    }

    /// Whether a cortical area is registered with the rate-modulated leak homeostat.
    pub fn has_rate_modulated_leak(&self, cortical_idx: u32) -> bool {
        self.rate_modulated_leak
            .lock()
            .map(|g| g.contains(cortical_idx))
            .unwrap_or(false)
    }

    /// Bulk read of per-neuron runtime state for one cortical area (dense neurons only).
    ///
    /// `leak_coefficient` is the value the LIF step uses: the homeostat writes its leak into
    /// neuron storage, so storage is the single source. `rate_ema`, `rate_target` and
    /// `homeostat_regulated` are `None` per neuron when the area is not registered with the homeostat.
    pub fn read_neuron_state_columns(
        &self,
        cortical_idx: u32,
        fields: &[crate::neuron_state::NeuronStateField],
    ) -> crate::neuron_state::NeuronStateColumns {
        use crate::neuron_state::{NeuronStateColumns, NeuronStateField as F};
        // Lock order matches the burst loop: homeostat registry first, then storage.
        let homeostat: Option<
            ahash::AHashMap<usize, crate::rate_modulated_leak::NeuronHomeostatState>,
        > = if fields
            .iter()
            .any(|f| matches!(f, F::RateEma | F::RateTarget | F::HomeostatRegulated))
        {
            self.rate_modulated_leak
                .lock()
                .ok()
                .and_then(|g| g.neuron_state_by_neuron(cortical_idx))
        } else {
            None
        };
        let ns = self.neuron_storage.read().unwrap();
        let burst = self.get_burst_count();
        let ids = ns.get_neurons_in_cortical_area(cortical_idx);
        let mut out = NeuronStateColumns::default();
        let mut keep: Vec<usize> = Vec::with_capacity(ids.len());
        for &idx in &ids {
            if let Some((x, y, z)) = ns.get_coordinates(idx) {
                out.x.push(x);
                out.y.push(y);
                out.z.push(z);
                keep.push(idx);
            }
        }
        for &field in fields {
            let col: Vec<Option<f32>> = keep
                .iter()
                .map(|&i| match field {
                    F::MembranePotential => Some(
                        crate::neural_dynamics::caught_up_membrane_charge(&*ns, i, burst),
                    ),
                    F::Threshold => Some(ns.thresholds()[i].to_f32() + ns.threshold_fractions()[i]),
                    F::ThresholdLimit => Some(ns.threshold_limits()[i].to_f32()),
                    F::LeakCoefficient => Some(ns.leak_coefficients()[i]),
                    F::RestingPotential => Some(ns.resting_potentials()[i].to_f32()),
                    F::NeuronType => Some(ns.neuron_types()[i] as f32),
                    F::RefractoryPeriod => Some(ns.refractory_periods()[i] as f32),
                    F::RefractoryCountdown => Some(ns.refractory_countdowns()[i] as f32),
                    F::Excitability => Some(ns.excitabilities()[i]),
                    F::ConsecutiveFireCount => Some(ns.consecutive_fire_counts()[i] as f32),
                    F::ConsecutiveFireLimit => Some(ns.consecutive_fire_limits()[i] as f32),
                    F::SnoozePeriod => Some(ns.snooze_periods()[i] as f32),
                    F::MpChargeAccumulation => Some(if ns.mp_charge_accumulation()[i] {
                        1.0
                    } else {
                        0.0
                    }),
                    F::HomeostaticLeakCurrent => Some(ns.homeostatic_leak_currents()[i]),
                    F::RateEma => homeostat
                        .as_ref()
                        .and_then(|m| m.get(&i).map(|h| h.rate_ema)),
                    F::RateTarget => homeostat
                        .as_ref()
                        .and_then(|m| m.get(&i).map(|h| h.rate_target)),
                    F::HomeostatRegulated => homeostat.as_ref().and_then(|m| {
                        m.get(&i).map(|h| {
                            if !h.regulated {
                                0.0
                            } else if h.one_sided {
                                0.5
                            } else {
                                1.0
                            }
                        })
                    }),
                })
                .collect();
            out.fields.push((field, col));
        }
        out
    }

    /// Whether the modulator engine treats a cortical area as a homeostatic leak area.
    pub fn is_homeostatic_leak_area(&self, cortical_idx: u32) -> bool {
        self.modulator_engine
            .lock()
            .map(|m| m.is_homeostatic_leak_area(cortical_idx))
            .unwrap_or(false)
    }

    /// Set the homeostatic leak current `h` of every neuron of an area back to 0 (catching up
    /// each neuron with the old `c + h` first).
    pub(crate) fn zero_area_homeostatic_leak_currents(&self, cortical_idx: u32) {
        let burst = self.get_burst_count();
        if let Ok(mut ns) = self.neuron_storage.write() {
            for idx in 0..ns.count() {
                if ns.cortical_areas()[idx] == cortical_idx
                    && ns.homeostatic_leak_currents()[idx] != 0.0
                {
                    crate::neural_dynamics::set_homeostatic_leak_current_with_catch_up(
                        &mut *ns, idx, 0.0, burst,
                    );
                }
            }
        }
    }

    /// Clear the whole rate-modulated leak registry (e.g. before re-registering after an import).
    /// Leak currents `h` already in storage go back to 0.
    pub fn clear_rate_modulated_leak(&mut self) {
        if let Ok(mut g) = self.rate_modulated_leak.lock() {
            g.clear();
        }
        let burst = self.get_burst_count();
        if let Ok(mut ns) = self.neuron_storage.write() {
            for idx in 0..ns.count() {
                if ns.homeostatic_leak_currents()[idx] != 0.0 {
                    crate::neural_dynamics::set_homeostatic_leak_current_with_catch_up(
                        &mut *ns, idx, 0.0, burst,
                    );
                }
            }
        }
    }

    /// Remove a cortical area from the rate-modulated leak homeostat.
    ///
    /// Before de-registering the area this resets every neuron's leak in storage to the area's
    /// `base_leak` (its `leak_coefficient` at last sync/reseed), so per-neuron adjustments
    /// written by the homeostat do not persist after the homeostat is disabled.
    /// Note: `gain: 0` keeps the area registered and must be used when the caller wants to hold
    /// the current per-neuron leaks in place rather than resetting them.
    pub fn remove_rate_modulated_leak(&mut self, cortical_idx: u32) {
        // Read the stored base_leak before dropping the registry entry.
        let (target, base) = match self.rate_modulated_leak.lock() {
            Ok(g) => (g.leak_target(cortical_idx), g.base_leak(cortical_idx)),
            Err(_) => (None, None),
        };
        if target == Some(crate::rate_modulated_leak::LeakTarget::Current) {
            // Current mode never wrote g: only h goes back to 0.
            self.zero_area_homeostatic_leak_currents(cortical_idx);
        }
        let base = if target == Some(crate::rate_modulated_leak::LeakTarget::Current) {
            None
        } else {
            base
        };
        if let Some(leak) = base {
            // Reset all per-neuron leaks to the area's base leak.
            // update_cortical_area_leak also calls reseed_leak (no-op for the entry we are
            // about to remove), and must be called before the remove so reseed_leak finds
            // the entry and can update base_leak (harmless, since we remove immediately after).
            self.update_cortical_area_leak(cortical_idx, leak);
        }
        if let Ok(mut g) = self.rate_modulated_leak.lock() {
            g.remove(cortical_idx);
        }
        if let Ok(mut m) = self.modulator_engine.lock() {
            m.remove_homeostatic_leak_area(cortical_idx);
        }
    }

    /// Update consecutive fire limit for all neurons in a cortical area (bulk parameter change)
    pub fn update_cortical_area_consecutive_fire_limit(
        &mut self,
        cortical_area: u32,
        limit: u16,
    ) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| {
            p.consecutive_fire_limit = if limit == 0 { u16::MAX } else { limit };
        });
        let mut updated_count = 0;
        // Semantics: 0 disables the limiter (unlimited). Internally we use MAX encoding.
        let encoded_limit = if limit == 0 { u16::MAX } else { limit };

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.consecutive_fire_limits_mut()[idx] = encoded_limit;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Update snooze period (extended refractory) for all neurons in a cortical area (bulk parameter change)
    pub fn update_cortical_area_snooze_period(
        &mut self,
        cortical_area: u32,
        snooze_period: u16,
    ) -> usize {
        self.patch_memory_lif_params(cortical_area, |p| p.snooze_period = snooze_period);
        let mut updated_count = 0;

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.snooze_periods_mut()[idx] = snooze_period;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update refractory period for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_refractory_period(&mut self, neuron_ids: &[u32], values: &[u16]) -> usize {
        info!(
            "[RUST-BATCH-UPDATE] batch_update_refractory_period: {} neurons",
            neuron_ids.len()
        );

        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                // Update base period
                self.neuron_storage
                    .write()
                    .unwrap()
                    .refractory_periods_mut()[idx] = *value;
                // Enforce immediately: set countdown to new period (or 0)
                if *value > 0 {
                    self.neuron_storage
                        .write()
                        .unwrap()
                        .refractory_countdowns_mut()[idx] = *value;
                } else {
                    self.neuron_storage
                        .write()
                        .unwrap()
                        .refractory_countdowns_mut()[idx] = 0;
                }
                // Reset consecutive fire count to avoid stale extended refractory state
                self.neuron_storage
                    .write()
                    .unwrap()
                    .consecutive_fire_counts_mut()[idx] = 0;
                updated_count += 1;

                // Log first few neurons and any that match our monitored neuron 16438
                if updated_count <= 3 || *neuron_id == 16438 {
                    info!(
                        "[RUST-BATCH-UPDATE]   Neuron {}: refractory_period={}, countdown={}",
                        neuron_id,
                        value,
                        self.neuron_storage.read().unwrap().refractory_countdowns()[idx]
                    );
                }
            }
        }

        updated_count
    }

    /// Batch update threshold for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_threshold(&mut self, neuron_ids: &[u32], values: &[f32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                let (level, fraction) = T::split_charge(*value);
                let mut storage = self.neuron_storage.write().unwrap();
                storage.thresholds_mut()[idx] = level;
                storage.threshold_fractions_mut()[idx] = fraction;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update leak coefficient for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_leak_coefficient(&mut self, neuron_ids: &[u32], values: &[f32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                crate::neural_dynamics::set_leak_with_catch_up(
                    &mut *self.neuron_storage.write().unwrap(),
                    idx,
                    value.clamp(0.0, 1.0),
                    self.get_burst_count(),
                );
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update consecutive fire limit for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_consecutive_fire_limit(
        &mut self,
        neuron_ids: &[u32],
        values: &[u16],
    ) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            // Semantics: 0 disables the limiter (unlimited). Internally we use MAX encoding.
            let encoded_limit = if *value == 0 { u16::MAX } else { *value };
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage
                    .write()
                    .unwrap()
                    .consecutive_fire_limits_mut()[idx] = encoded_limit;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update snooze period (extended refractory) for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_snooze_period(&mut self, neuron_ids: &[u32], values: &[u16]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage.write().unwrap().snooze_periods_mut()[idx] = *value;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update membrane potential for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_membrane_potential(&mut self, neuron_ids: &[u32], values: &[f32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                let (level, fraction) = T::split_charge(*value);
                let mut storage = self.neuron_storage.write().unwrap();
                storage.membrane_potentials_mut()[idx] = level;
                storage.membrane_fractions_mut()[idx] = fraction;
                // The written value is V as of now; restart its leak clock.
                storage.last_update_bursts_mut()[idx] = self.get_burst_count();
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update resting potential for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_resting_potential(&mut self, neuron_ids: &[u32], values: &[f32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage
                    .write()
                    .unwrap()
                    .resting_potentials_mut()[idx] = T::from_f32(*value);
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update excitability for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_excitability(&mut self, neuron_ids: &[u32], values: &[f32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage.write().unwrap().excitabilities_mut()[idx] =
                    value.clamp(0.0, 1.0);
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update neuron type for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_neuron_type(&mut self, neuron_ids: &[u32], values: &[i32]) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage.write().unwrap().neuron_types_mut()[idx] = *value;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Batch update MP charge accumulation for multiple neurons
    /// Returns number of neurons updated
    pub fn batch_update_mp_charge_accumulation(
        &mut self,
        neuron_ids: &[u32],
        values: &[bool],
    ) -> usize {
        if neuron_ids.len() != values.len() {
            return 0;
        }

        let mut updated_count = 0;
        for (neuron_id, value) in neuron_ids.iter().zip(values.iter()) {
            let idx = *neuron_id as usize;
            if idx < self.neuron_storage.read().unwrap().count()
                && self.neuron_storage.read().unwrap().valid_mask()[idx]
            {
                self.neuron_storage
                    .write()
                    .unwrap()
                    .mp_charge_accumulation_mut()[idx] = *value;
                updated_count += 1;
            }
        }

        updated_count
    }

    /// Reset membrane potential to zero for all valid neurons in a cortical area.
    ///
    /// Does not change `mp_charge_accumulation` flags. Intended when turning off accumulation
    /// for an area (or clearing stale sub-threshold charge) without scanning the whole brain.
    ///
    /// Returns the number of neurons whose membrane potential was written.
    pub fn reset_membrane_potentials_for_cortical_area(&mut self, cortical_area: u32) -> usize {
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();
        let mut reset_count = 0;
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.membrane_potentials_mut()[idx] = T::zero();
                neuron_storage_write.membrane_fractions_mut()[idx] = 0.0;
                reset_count += 1;
            }
        }
        reset_count
    }

    /// Reset learned synapse weights for one cortical mapping `src -> dst`.
    ///
    /// Every valid synapse whose source neuron belongs to `src_cortical_idx` and whose target
    /// neuron belongs to `dst_cortical_idx` gets `weight` written back and its R-STDP
    /// eligibility trace cleared. Membrane state, genome and synapse topology are untouched
    /// (no synapse is added or removed, so the synapse index stays valid).
    ///
    /// Locking: takes the neuron storage read lock, then the synapse storage write lock, so it
    /// is safe to call while the burst thread is between bursts (the caller holds the NPU mutex).
    ///
    /// Returns the number of synapses reset.
    pub fn reset_mapping_synapse_weights(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        weight: f32,
    ) -> usize {
        let ns = self.neuron_storage.read().unwrap();
        let mut ss = self.synapse_storage.write().unwrap();
        let propagation_engine = self.propagation_engine.read().unwrap();
        let neuron_count = ns.count();
        // Dense neurons carry their area in neuron storage; dynamic memory neurons (ids
        // outside dense storage) are resolved through the propagation engine's
        // neuron-to-area map so learned associative synapses are reset too.
        let area_of = |neuron: usize| -> Option<u32> {
            if neuron < neuron_count {
                return ns.valid_mask()[neuron].then(|| ns.cortical_areas()[neuron]);
            }
            if neuron >= MEMORY_NEURON_ID_START as usize {
                return propagation_engine
                    .neuron_to_area
                    .get(&NeuronId(neuron as u32))
                    .and_then(|id| self.get_cortical_area_id(id.as_base_64().as_str()));
            }
            None
        };
        let mut reset = 0usize;
        for i in 0..ss.count() {
            if !ss.valid_mask()[i] {
                continue;
            }
            let s = ss.source_neurons()[i] as usize;
            let t = ss.target_neurons()[i] as usize;
            if area_of(s) == Some(src_cortical_idx) && area_of(t) == Some(dst_cortical_idx) {
                ss.weights_mut()[i] = weight;
                ss.eligibility_traces_mut()[i] = 0.0;
                reset += 1;
            }
        }
        reset
    }

    /// Clear live neural state for one cortical area: strip FCL candidates, zero membrane
    /// potentials, and reset refractory / consecutive-fire counters for neurons in that area.
    ///
    /// Also clears [`FireStructures::last_fcl_snapshot`] entries and staged injections for those
    /// neurons so monitoring / FCL APIs do not keep showing stale potentials until the next burst.
    ///
    /// Clears [`FireStructures::synaptic_arrival_schedule`] entries targeting neurons in this area
    /// (delayed PSP buckets) and drops pending memory-replay injections whose twin target is this
    /// cortical index, so recursive self-connections cannot leave residual drive across bursts.
    ///
    /// Returns the number of neurons updated in storage (same as membrane reset count).
    pub fn reset_cortical_area_runtime_state(&mut self, cortical_area: u32) -> usize {
        let neuron_ids_in_area: AHashSet<u32> = {
            let ns = self.neuron_storage.read().unwrap();
            (0..ns.count())
                .filter(|&idx| ns.valid_mask()[idx] && ns.cortical_areas()[idx] == cortical_area)
                .map(|idx| idx as u32)
                .collect()
        };

        {
            let mut fs = self.fire_structures.lock().unwrap();
            let fcl = &mut fs.fire_candidate_list;
            for &nid in &neuron_ids_in_area {
                fcl.remove_candidate(NeuronId(nid));
            }
            // Stale snapshot rows otherwise keep old potentials visible to FCL / burst_engine APIs.
            fs.last_fcl_snapshot
                .retain(|(nid, _)| !neuron_ids_in_area.contains(&nid.0));
            fs.pending_sensory_injections
                .retain(|(nid, _)| !neuron_ids_in_area.contains(&nid.0));
            fs.pending_memory_injections
                .retain(|(_, area_idx, _, _)| *area_idx != cortical_area);
            fs.pending_authoritative_fq
                .retain(|(nid, _)| !neuron_ids_in_area.contains(&nid.0));
            let memory_nids_in_area: Vec<u32> = fs
                .memory_candidate_cortical_idx
                .iter()
                .filter_map(|(&nid, &c)| (c == cortical_area).then_some(nid))
                .collect();
            fs.memory_candidate_cortical_idx
                .retain(|_, idx| *idx != cortical_area);
            for nid in memory_nids_in_area {
                fs.sparse_memory_associative_lif.remove(&nid);
            }
            let memory_candidate_ids: AHashSet<u32> =
                fs.memory_candidate_cortical_idx.keys().copied().collect();
            fs.memory_candidate_fire_kind
                .retain(|k, _| memory_candidate_ids.contains(k));
            fs.memory_associative_lif_params.remove(&cortical_area);

            // CRITICAL: Remove from fire queues to prevent stale firings from propagating
            let current_removed = fs.current_fire_queue.remove_cortical_area(cortical_area);
            let previous_removed = fs.previous_fire_queue.remove_cortical_area(cortical_area);
            if current_removed > 0 || previous_removed > 0 {
                tracing::debug!(
                    target: "feagi-npu",
                    "Reset cortical area {}: removed {} from current_fire_queue, {} from previous_fire_queue",
                    cortical_area,
                    current_removed,
                    previous_removed
                );
            }

            fs.synaptic_arrival_schedule
                .remove_pending_for_neuron_targets(&neuron_ids_in_area);
            fs.pending_replay_injections
                .retain(|r| r.twin_area_idx != cortical_area);
        }

        let reset_count = {
            let mut neuron_storage_write = self.neuron_storage.write().unwrap();
            let mut reset_count = 0usize;
            for idx in 0..neuron_storage_write.count() {
                if neuron_storage_write.valid_mask()[idx]
                    && neuron_storage_write.cortical_areas()[idx] == cortical_area
                {
                    neuron_storage_write.membrane_potentials_mut()[idx] = T::zero();
                    neuron_storage_write.membrane_fractions_mut()[idx] = 0.0;
                    neuron_storage_write.refractory_countdowns_mut()[idx] = 0;
                    neuron_storage_write.consecutive_fire_counts_mut()[idx] = 0;
                    reset_count += 1;
                }
            }
            reset_count
        };
        let restored_synapses =
            self.restore_cortical_area_postsynaptic_current_from_config(cortical_area);
        if restored_synapses > 0 {
            tracing::debug!(
                target: "feagi-npu",
                "Reset cortical area {} restored outgoing PSP on {} synapses",
                cortical_area,
                restored_synapses
            );
        }
        reset_count
    }

    /// Restore all outgoing synapse PSP values for a cortical area from the configured baseline.
    ///
    /// Returns number of synapses updated, or 0 when no baseline is available.
    fn restore_cortical_area_postsynaptic_current_from_config(
        &mut self,
        cortical_area: u32,
    ) -> usize {
        let Some(cortical_name) = self.get_cortical_area_name(cortical_area) else {
            return 0;
        };
        let Ok(cortical_id) = CorticalID::try_from_base_64(&cortical_name) else {
            return 0;
        };
        let postsynaptic = {
            let prop = self.propagation_engine.read().unwrap();
            let Some(psp) = prop.area_postsynaptic_current.get(&cortical_id) else {
                return 0;
            };
            *psp
        };
        self.update_cortical_area_postsynaptic_current(cortical_area, postsynaptic)
    }

    /// Remove delayed PSP schedule entries and associative-memory buckets for the given neuron ids.
    ///
    /// Used when clearing memory neurons (ids outside [`NeuronStorage`]) so pending arrivals do not
    /// inject into the next burst. Regular cortical reset uses [`Self::reset_cortical_area_runtime_state`].
    pub fn scrub_synaptic_arrival_schedule_for_neuron_targets(
        &mut self,
        neuron_ids: &AHashSet<u32>,
    ) {
        if neuron_ids.is_empty() {
            return;
        }
        let mut fs = self.fire_structures.lock().unwrap();
        fs.synaptic_arrival_schedule
            .remove_pending_for_neuron_targets(neuron_ids);
    }

    /// Update MP charge accumulation for all neurons in a cortical area.
    ///
    /// When `mp_charge_accumulation` is set to `false`, membrane potentials for that area are
    /// cleared in the same pass so prior accumulated sub-threshold charge does not linger.
    /// Returns number of neurons whose accumulation flag was updated.
    pub fn update_cortical_area_mp_charge_accumulation(
        &mut self,
        cortical_area: u32,
        mp_charge_accumulation: bool,
    ) -> usize {
        let mut updated_count = 0;

        // CRITICAL: Acquire write lock ONCE, not per-neuron (huge performance gain)
        let mut neuron_storage_write = self.neuron_storage.write().unwrap();

        // CRITICAL: Iterate by ARRAY INDEX (not neuron_id!)
        for idx in 0..neuron_storage_write.count() {
            if neuron_storage_write.valid_mask()[idx]
                && neuron_storage_write.cortical_areas()[idx] == cortical_area
            {
                neuron_storage_write.mp_charge_accumulation_mut()[idx] = mp_charge_accumulation;
                updated_count += 1;
                if !mp_charge_accumulation {
                    neuron_storage_write.membrane_potentials_mut()[idx] = T::zero();
                    neuron_storage_write.membrane_fractions_mut()[idx] = 0.0;
                }
            }
        }

        updated_count
    }

    /// Update postsynaptic potential (PSP) for all **existing outgoing synapses**
    /// from neurons in the specified cortical area.
    ///
    /// @cursor:critical-path
    ///
    /// ## Why this exists
    /// Synaptic propagation uses the PSP stored per-synapse in `SynapseStorage::postsynaptic_potentials`.
    /// When a cortical area's `postsynaptic_current` is changed at runtime, the NPU must update the
    /// existing synapses' PSP values to ensure firing influences downstream neurons deterministically.
    ///
    /// ## Returns
    /// Number of synapses updated.
    pub fn update_cortical_area_postsynaptic_current(
        &mut self,
        cortical_area: u32,
        postsynaptic_potential: f32,
    ) -> usize {
        if let Some(cortical_name) = self.get_cortical_area_name(cortical_area) {
            if let Ok(cortical_id) = CorticalID::try_from_base_64(&cortical_name) {
                self.propagation_engine
                    .write()
                    .unwrap()
                    .set_postsynaptic_current_flag(cortical_id, postsynaptic_potential);
            }
        }

        // Phase 1: Gather source neuron IDs for this cortical area.
        // NeuronId == array index by design in this NPU (see process_single_neuron).
        let source_neuron_ids: Vec<u32> = {
            let neuron_storage = self.neuron_storage.read().unwrap();
            let mut sources = Vec::new();
            for idx in 0..neuron_storage.count() {
                if neuron_storage.valid_mask()[idx]
                    && neuron_storage.cortical_areas()[idx] == cortical_area
                {
                    sources.push(idx as u32);
                }
            }
            sources
        };

        if source_neuron_ids.is_empty() {
            return 0;
        }

        // Phase 2: Update all synapses reachable from these sources using the propagation engine's index.
        //
        // Lock order: synapse_storage -> propagation_engine (matches other NPU paths to avoid deadlocks).
        let mut synapse_storage = self.synapse_storage.write().unwrap();
        let prop_engine = self.propagation_engine.read().unwrap();

        let mut updated = 0usize;
        for source_id in source_neuron_ids {
            let src = NeuronId(source_id);
            if let Some(indices) = prop_engine.synapse_index.get(&src) {
                for &syn_idx in indices {
                    // IMPORTANT: Avoid simultaneous mutable + immutable borrows from synapse_storage.
                    // Take a short-lived immutable borrow to check validity, then (if valid) mutate PSP.
                    let is_valid = {
                        let valid = synapse_storage.valid_mask();
                        syn_idx < valid.len() && valid[syn_idx]
                    };

                    if is_valid {
                        let psps = synapse_storage.postsynaptic_potentials_mut();
                        // syn_idx bounds already checked against valid.len(); lengths match by contract.
                        psps[syn_idx] = postsynaptic_potential;
                        updated += 1;
                    }
                }
            }
        }

        updated
    }

    /// Update PSP stored in STDP mapping params for mappings sourced by a cortical area.
    ///
    /// Returns number of mappings updated.
    pub fn update_stdp_mapping_psp_for_source(
        &mut self,
        src_cortical_idx: u32,
        new_psp: f32,
    ) -> usize {
        let mut updated = 0usize;
        let mut mappings = self.stdp_mappings.write().unwrap();
        for (key, params) in mappings.iter_mut() {
            if key.0 == src_cortical_idx {
                params.synapse_psp = new_psp;
                updated += 1;
            }
        }
        updated
    }

    /// Apply per-fire PSP degeneration to outgoing synapses of fired source neurons.
    ///
    /// Legacy parity: degradation happens after a source neuron fires, so that fire uses current PSP
    /// and subsequent fires use the decremented PSP.
    fn apply_psp_degeneration_from_fired_neurons(
        &self,
        fired_ids: &[NeuronId],
        propagation_engine: &SynapticPropagationEngine,
        synapse_storage: &mut R::SynapseStorage,
    ) -> usize {
        if fired_ids.is_empty() || propagation_engine.area_degeneration.is_empty() {
            return 0;
        }

        let mut updated = 0usize;
        for source in fired_ids {
            let Some(source_area) = propagation_engine.neuron_to_area.get(source) else {
                continue;
            };
            let Some(degeneration) = propagation_engine.area_degeneration.get(source_area) else {
                continue;
            };
            if *degeneration <= 0.0 {
                continue;
            }

            let Some(indices) = propagation_engine.synapse_index.get(source) else {
                continue;
            };

            for &syn_idx in indices {
                let is_valid = {
                    let valid = synapse_storage.valid_mask();
                    syn_idx < valid.len() && valid[syn_idx]
                };
                if !is_valid {
                    continue;
                }

                let psps = synapse_storage.postsynaptic_potentials_mut();
                psps[syn_idx] = (psps[syn_idx] - *degeneration).max(0.0);
                updated += 1;
            }
        }

        updated
    }

    /// Delete a neuron (mark as invalid)
    /// Returns true if successful, false if neuron out of bounds
    pub fn delete_neuron(&mut self, neuron_id: u32) -> bool {
        let idx = neuron_id as usize;
        let neuron_storage = self.neuron_storage.read().unwrap();
        if idx >= neuron_storage.count() {
            return false;
        }

        // Check if this is a power neuron before deleting
        let is_power =
            neuron_storage.valid_mask()[idx] && neuron_storage.cortical_areas()[idx] == 1;
        drop(neuron_storage);

        // Neuron and synapse validity form one invariant: no valid synapse may
        // reference an invalid neuron. Remove both incoming and outgoing edges
        // in one deterministic storage pass before invalidating the neuron.
        self.synapse_storage
            .write()
            .unwrap()
            .remove_synapses_touching_neuron(neuron_id)
            .unwrap_or_else(|error| {
                panic!(
                    "Invariant violation: failed to remove synapses touching neuron {}: {error:?}",
                    neuron_id
                )
            });
        self.neuron_storage.write().unwrap().valid_mask_mut()[idx] = false;

        // CRITICAL PERFORMANCE: Remove from power neuron cache if it was a power neuron
        if is_power {
            use std::sync::atomic::Ordering;
            if self.power_neuron_id.load(Ordering::Relaxed) == neuron_id {
                self.power_neuron_id
                    .store(POWER_NEURON_UNSET, Ordering::Release);
            }
        }

        true
    }

    /// Delete many neurons and the synapses that touch them.
    ///
    /// Synapse invalidation is one pass over synapse storage. Per-neuron
    /// deletion repeats that scan and holds the NPU lock long enough to stall
    /// the burst loop.
    ///
    /// Returns how many ids were inside the neuron array. The same id listed
    /// twice counts twice, matching `delete_neuron`.
    pub fn delete_neurons(&mut self, neuron_ids: &[u32]) -> usize {
        let neuron_count = {
            let neuron_storage = self.neuron_storage.read().unwrap();
            neuron_storage.count()
        };
        if neuron_count == 0 || neuron_ids.is_empty() {
            return 0;
        }

        let mut neuron_marked = vec![false; neuron_count];
        let mut deleted_count = 0usize;
        for &neuron_id in neuron_ids {
            let idx = neuron_id as usize;
            if idx < neuron_count {
                neuron_marked[idx] = true;
                deleted_count += 1;
            }
        }
        if deleted_count == 0 {
            return 0;
        }

        let (clear_power, affected_areas) = {
            let neuron_storage = self.neuron_storage.read().unwrap();
            let power_id = self
                .power_neuron_id
                .load(std::sync::atomic::Ordering::Relaxed);
            let power_idx = power_id as usize;
            let clear_power = power_id != POWER_NEURON_UNSET
                && power_idx < neuron_count
                && neuron_marked[power_idx]
                && neuron_storage.valid_mask()[power_idx]
                && neuron_storage.cortical_areas()[power_idx] == 1;
            let mut affected_areas = Vec::new();
            for (idx, marked) in neuron_marked.iter().enumerate() {
                if *marked
                    && neuron_storage
                        .valid_mask()
                        .get(idx)
                        .copied()
                        .unwrap_or(false)
                {
                    affected_areas.push(neuron_storage.cortical_areas()[idx]);
                }
            }
            (clear_power, affected_areas)
        };

        self.synapse_storage
            .write()
            .unwrap()
            .remove_synapses_touching_marked_neurons(&neuron_marked)
            .unwrap_or_else(|error| {
                panic!(
                    "Invariant violation: failed to remove synapses touching deleted neurons: {error:?}"
                )
            });

        {
            let mut neuron_storage = self.neuron_storage.write().unwrap();
            neuron_storage.invalidate_lookup_caches_for_areas(&affected_areas);
            let valid_mask = neuron_storage.valid_mask_mut();
            for (idx, marked) in neuron_marked.iter().enumerate() {
                if *marked {
                    valid_mask[idx] = false;
                }
            }
        }

        if clear_power {
            self.power_neuron_id
                .store(POWER_NEURON_UNSET, std::sync::atomic::Ordering::Release);
        }

        deleted_count
    }

    /// Cortical area index for each neuron id, using one neuron-storage lock.
    ///
    /// `None` means the id is out of range or the neuron is already invalid.
    pub fn cortical_area_indices_for(&self, neuron_ids: &[u32]) -> Vec<Option<u32>> {
        let neuron_storage = self.neuron_storage.read().unwrap();
        neuron_ids
            .iter()
            .map(|&neuron_id| neuron_storage.get_cortical_area(neuron_id as usize))
            .collect()
    }

    /// Check if a neuron exists and is valid (not deleted)
    pub fn is_neuron_valid(&self, neuron_id: u32) -> bool {
        let idx = neuron_id as usize;
        let neuron_storage = self.neuron_storage.read().unwrap();
        idx < neuron_storage.count() && neuron_storage.valid_mask()[idx]
    }

    /// Check if power neuron exists (cached power neuron ID)
    ///
    /// This is O(1) - no scanning needed.
    pub fn check_power_neuron_exists(&self) -> bool {
        use std::sync::atomic::Ordering;
        let power_id = self.power_neuron_id.load(Ordering::Acquire);
        if power_id == POWER_NEURON_UNSET {
            return false;
        }
        let neuron_storage = self.neuron_storage.read().unwrap();
        let count = neuron_storage.count();

        let idx = power_id as usize;
        if idx < count {
            let is_valid = neuron_storage.valid_mask()[idx];
            let cortical_area = neuron_storage.cortical_areas()[idx];
            is_valid && cortical_area == 1
        } else {
            false
        }
    }

    /// Rebuild power neuron cache by scanning cortical area 1 once.
    pub fn rebuild_power_neuron_cache(&mut self) {
        use std::sync::atomic::Ordering;
        let neuron_storage = self.neuron_storage.read().unwrap();
        let power_neurons = neuron_storage.get_neurons_in_cortical_area(1);
        if let Some(&first_idx) = power_neurons.first() {
            self.power_neuron_id
                .store(first_idx as u32, Ordering::Release);
        } else {
            self.power_neuron_id
                .store(POWER_NEURON_UNSET, Ordering::Release);
        }
    }

    /// Get neuron coordinates (x, y, z)
    pub fn get_neuron_coordinates(&self, neuron_id: u32) -> Option<(u32, u32, u32)> {
        self.neuron_storage
            .read()
            .unwrap()
            .get_coordinates(neuron_id as usize)
    }

    /// Get cortical area index for a neuron.
    ///
    /// Returns `None` if the neuron index is out of range or the slot is not valid (e.g. deleted);
    /// callers must not assume index `0` means "missing" because `0` can be a real cortical index.
    pub fn get_neuron_cortical_area(&self, neuron_id: u32) -> Option<u32> {
        self.neuron_storage
            .read()
            .unwrap()
            .get_cortical_area(neuron_id as usize)
    }

    /// Get all neuron IDs in a specific cortical area
    pub fn get_neurons_in_cortical_area(&self, cortical_idx: u32) -> Vec<u32> {
        self.neuron_storage
            .read()
            .unwrap()
            .get_neurons_in_cortical_area(cortical_idx)
            .into_iter()
            .map(|idx| idx as u32)
            .collect()
    }

    /// Pre-populate the cortical area neuron index cache for all areas
    ///
    /// This eliminates expensive O(n) scans on first access to get_neurons_in_cortical_area.
    /// NOTE: Currently cache is built lazily on first access. To optimize, add prepopulate
    /// method to NeuronStorage trait and call it here after neurons are loaded.
    ///
    /// Get number of neurons in a specific cortical area
    pub fn get_cortical_area_neuron_count(&self, cortical_area: u32) -> usize {
        self.neuron_storage
            .read()
            .unwrap()
            .get_neuron_count(cortical_area)
    }

    /// Get total number of active neurons
    pub fn get_neuron_count(&self) -> usize {
        self.neuron_storage.read().unwrap().count()
    }

    /// Get synapse count (valid only)
    pub fn get_synapse_count(&self) -> usize {
        self.synapse_storage.read().unwrap().valid_count()
    }

    /// Count valid synapses whose packed [`SynapseStorage::edge_flags`] intersect `mask` (any shared bit).
    pub fn count_synapses_with_edge_flag_bits(&self, mask: u8) -> usize {
        let s = self.synapse_storage.read().unwrap();
        let mut n = 0usize;
        for i in 0..s.count() {
            if s.valid_mask()[i] && (s.edge_flags()[i] & mask) != 0 {
                n += 1;
            }
        }
        n
    }

    /// Count valid synapses entering and leaving one cortical area.
    ///
    /// Returns `(incoming, outgoing)`. This reads the synapse storage directly, so it
    /// is correct for synapses created by any path (connectome snapshot import,
    /// synaptogenesis, plasticity), unlike counters that only track explicit
    /// create/remove calls. One pass over the synapse arrays, no per-neuron allocation;
    /// a synapse internal to the area counts once in each total.
    ///
    /// Dynamic memory neurons (ids at or above `MEMORY_NEURON_ID_START`) live outside
    /// dense neuron storage, so their area is resolved through the propagation engine's
    /// `neuron_to_area` map. Without this, the per-area sums fall short of the global
    /// synapse count whenever a memory area has learned synapses.
    pub fn get_cortical_area_synapse_counts(&self, cortical_idx: u32) -> (usize, usize) {
        let memory_ids: ahash::AHashSet<u32> = self
            .dynamic_memory_neuron_ids_in_area(cortical_idx)
            .into_iter()
            .collect();
        let neurons = self.neuron_storage.read().unwrap();
        let synapses = self.synapse_storage.read().unwrap();
        let neuron_areas = neurons.cortical_areas();
        let valid = synapses.valid_mask();
        let sources = synapses.source_neurons();
        let targets = synapses.target_neurons();
        let in_area = |neuron: u32| {
            neuron_areas.get(neuron as usize) == Some(&cortical_idx)
                || (neuron >= MEMORY_NEURON_ID_START && memory_ids.contains(&neuron))
        };
        let mut incoming = 0usize;
        let mut outgoing = 0usize;
        for i in 0..synapses.count() {
            if !valid[i] {
                continue;
            }
            if in_area(targets[i]) {
                incoming += 1;
            }
            if in_area(sources[i]) {
                outgoing += 1;
            }
        }
        (incoming, outgoing)
    }

    /// `(incoming, outgoing)` valid synapse counts for every registered cortical area, in
    /// ONE pass over the synapse arrays.
    ///
    /// Same semantics as [`Self::get_cortical_area_synapse_counts`] (valid synapses only;
    /// dynamic memory neurons count for the area their `neuron_to_area` mapping names), but
    /// the cost is one scan for the whole brain instead of one scan per area. Every
    /// registered area has an entry, zero when it has no synapses.
    pub fn get_all_cortical_area_synapse_counts(&self) -> ahash::AHashMap<u32, (usize, usize)> {
        let area_names: Vec<(u32, String)> = self
            .area_id_to_name
            .read()
            .unwrap()
            .iter()
            .map(|(idx, name)| (*idx, name.clone()))
            .collect();
        let mut counts: ahash::AHashMap<u32, (usize, usize)> = area_names
            .iter()
            .map(|(idx, _)| (*idx, (0usize, 0usize)))
            .collect();
        if area_names.is_empty() {
            return counts;
        }
        // Dense lookup table indexed by cortical index (None = unregistered index).
        let max_idx = area_names.iter().map(|(idx, _)| *idx).max().unwrap_or(0) as usize;
        let mut slot_of_idx: Vec<Option<usize>> = vec![None; max_idx + 1];
        let mut slots: Vec<(u32, usize, usize)> = Vec::with_capacity(area_names.len());
        for (idx, _) in &area_names {
            slot_of_idx[*idx as usize] = Some(slots.len());
            slots.push((*idx, 0, 0));
        }
        // Memory neuron id -> slot, resolved the same way as dynamic_memory_neuron_ids_in_area.
        let mut idx_of_cortical_id: ahash::AHashMap<CorticalID, u32> = ahash::AHashMap::new();
        for (idx, name) in &area_names {
            if let Ok(id) = CorticalID::try_from_base_64(name) {
                idx_of_cortical_id.insert(id, *idx);
            }
        }
        let memory_slot: ahash::AHashMap<u32, usize> = {
            let engine = self.propagation_engine.read().unwrap();
            engine
                .neuron_to_area
                .iter()
                .filter(|(neuron_id, _)| neuron_id.0 >= MEMORY_NEURON_ID_START)
                .filter_map(|(neuron_id, mapped)| {
                    let idx = idx_of_cortical_id.get(mapped)?;
                    Some((neuron_id.0, slot_of_idx[*idx as usize]?))
                })
                .collect()
        };

        let neurons = self.neuron_storage.read().unwrap();
        let synapses = self.synapse_storage.read().unwrap();
        let neuron_areas = neurons.cortical_areas();
        let valid = synapses.valid_mask();
        let sources = synapses.source_neurons();
        let targets = synapses.target_neurons();
        let slot_of = |neuron: u32| -> Option<usize> {
            if neuron >= MEMORY_NEURON_ID_START {
                return memory_slot.get(&neuron).copied();
            }
            let idx = *neuron_areas.get(neuron as usize)? as usize;
            slot_of_idx.get(idx).copied().flatten()
        };
        for i in 0..synapses.count() {
            if !valid[i] {
                continue;
            }
            if let Some(slot) = slot_of(targets[i]) {
                slots[slot].1 += 1;
            }
            if let Some(slot) = slot_of(sources[i]) {
                slots[slot].2 += 1;
            }
        }
        for (idx, incoming, outgoing) in slots {
            counts.insert(idx, (incoming, outgoing));
        }
        counts
    }

    /// Count valid synapses that a genome expresses inside a set of cortical areas.
    ///
    /// A synapse counts when its source and its target are both regular neurons living in
    /// one of `cortical_indices` (the set may be a subset of the brain, as for a region
    /// export). Synapses with a source or target outside the set are not counted, and
    /// neither is any synapse touching a memory neuron (id at or above
    /// `MEMORY_NEURON_ID_START`): those are learned, not genome-expressed. One pass over
    /// the synapse arrays; each synapse is tested once, so none is counted twice.
    pub fn count_genome_synapses_within_areas(&self, cortical_indices: &[u32]) -> usize {
        let wanted: AHashSet<u32> = cortical_indices.iter().copied().collect();
        let neurons = self.neuron_storage.read().unwrap();
        let synapses = self.synapse_storage.read().unwrap();
        let neuron_areas = neurons.cortical_areas();
        let valid = synapses.valid_mask();
        let sources = synapses.source_neurons();
        let targets = synapses.target_neurons();
        let in_set = |neuron: u32| {
            neuron < MEMORY_NEURON_ID_START
                && neuron_areas
                    .get(neuron as usize)
                    .is_some_and(|area| wanted.contains(area))
        };
        let mut total = 0usize;
        for i in 0..synapses.count() {
            if valid[i] && in_set(sources[i]) && in_set(targets[i]) {
                total += 1;
            }
        }
        total
    }

    /// Get all outgoing synapses from a source neuron
    /// Returns Vec of (target_neuron_id, weight, psp, synapse_type)
    pub fn get_outgoing_synapses(&self, source_neuron_id: u32) -> Vec<(u32, f32, f32, u8)> {
        let source = NeuronId(source_neuron_id);

        // Look up synapse indices for this source neuron
        let prop_engine = self.propagation_engine.read().unwrap();
        let synapse_indices = match prop_engine.synapse_index.get(&source) {
            Some(indices) => indices,
            None => return Vec::new(), // No synapses from this neuron
        };

        // Collect all valid synapses with full properties
        let mut outgoing = Vec::new();
        for &syn_idx in synapse_indices {
            if syn_idx < self.synapse_storage.read().unwrap().count()
                && self.synapse_storage.read().unwrap().valid_mask()[syn_idx]
            {
                let target = self.synapse_storage.read().unwrap().target_neurons()[syn_idx];
                let weight = self.synapse_storage.read().unwrap().weights()[syn_idx];
                let psp = self
                    .synapse_storage
                    .read()
                    .unwrap()
                    .postsynaptic_potentials()[syn_idx];
                let synapse_type = self.synapse_storage.read().unwrap().types()[syn_idx];
                outgoing.push((target, weight, psp, synapse_type));
            }
        }

        outgoing
    }

    /// Get incoming synapses for a neuron (neuron is the target)
    /// Returns Vec<(source_neuron_id, weight, psp, synapse_type)>
    pub fn get_incoming_synapses(&self, target_neuron_id: u32) -> Vec<(u32, f32, f32, u8)> {
        let mut synapses = Vec::new();

        // Iterate through all synapses to find ones targeting this neuron
        // Note: This is O(n) - we could optimize with a target_index HashMap if needed
        for i in 0..self.synapse_storage.read().unwrap().count() {
            if self.synapse_storage.read().unwrap().valid_mask()[i]
                && self.synapse_storage.read().unwrap().target_neurons()[i] == target_neuron_id
            {
                synapses.push((
                    self.synapse_storage.read().unwrap().source_neurons()[i],
                    self.synapse_storage.read().unwrap().weights()[i],
                    self.synapse_storage
                        .read()
                        .unwrap()
                        .postsynaptic_potentials()[i],
                    self.synapse_storage.read().unwrap().types()[i],
                ));
            }
        }

        synapses
    }

    /// Like [`Self::get_outgoing_synapses`] (same order, same filter) plus the packed edge flags
    /// and modulation group. Returns `(target, weight, psp, synapse_type, edge_flags, modulation_group)`.
    /// Read-only; `modulation_group` is 0 when no groups are allocated.
    pub fn get_outgoing_synapses_detailed(
        &self,
        source_neuron_id: u32,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        let prop_engine = self.propagation_engine.read().unwrap();
        let Some(indices) = prop_engine.synapse_index.get(&NeuronId(source_neuron_id)) else {
            return Vec::new();
        };
        let st = self.synapse_storage.read().unwrap();
        let mut out = Vec::new();
        for &i in indices {
            if i < st.count() && st.valid_mask()[i] {
                out.push((
                    st.target_neurons()[i],
                    st.weights()[i],
                    st.postsynaptic_potentials()[i],
                    st.types()[i],
                    st.edge_flags().get(i).copied().unwrap_or(0),
                    st.modulation_groups().get(i).copied().unwrap_or(0),
                ));
            }
        }
        out
    }

    /// Like [`Self::get_incoming_synapses`] plus edge flags and modulation group.
    /// Returns `(source, weight, psp, synapse_type, edge_flags, modulation_group)`.
    pub fn get_incoming_synapses_detailed(
        &self,
        target_neuron_id: u32,
    ) -> Vec<(u32, f32, f32, u8, u8, u16)> {
        let st = self.synapse_storage.read().unwrap();
        let mut out = Vec::new();
        for i in 0..st.count() {
            if st.valid_mask()[i] && st.target_neurons()[i] == target_neuron_id {
                out.push((
                    st.source_neurons()[i],
                    st.weights()[i],
                    st.postsynaptic_potentials()[i],
                    st.types()[i],
                    st.edge_flags().get(i).copied().unwrap_or(0),
                    st.modulation_groups().get(i).copied().unwrap_or(0),
                ));
            }
        }
        out
    }

    /// Batch form of [`Self::get_incoming_synapses_detailed`]: walks the synapse store once
    /// and returns the incoming synapses of every id in `target_neuron_ids`, keyed by target.
    /// Per-target order matches the per-neuron call (store order). Targets with no incoming
    /// synapses are present with an empty Vec. Cost is O(total_synapses + results), not
    /// O(targets x total_synapses).
    pub fn get_incoming_synapses_detailed_batch(
        &self,
        target_neuron_ids: &[u32],
    ) -> IncomingSynapsesByTarget {
        let mut out: IncomingSynapsesByTarget = target_neuron_ids
            .iter()
            .map(|&id| (id, Vec::new()))
            .collect();
        if out.is_empty() {
            return out;
        }
        let st = self.synapse_storage.read().unwrap();
        let valid = st.valid_mask();
        let targets = st.target_neurons();
        for i in 0..st.count() {
            if !valid[i] {
                continue;
            }
            if let Some(bucket) = out.get_mut(&targets[i]) {
                bucket.push((
                    st.source_neurons()[i],
                    st.weights()[i],
                    st.postsynaptic_potentials()[i],
                    st.types()[i],
                    st.edge_flags().get(i).copied().unwrap_or(0),
                    st.modulation_groups().get(i).copied().unwrap_or(0),
                ));
            }
        }
        out
    }

    /// Rebuild the synapse index in the propagation engine
    ///
    /// CRITICAL: This MUST be called after adding/removing synapses to update the
    /// internal index used by get_outgoing_synapses() and synaptic propagation.
    ///
    /// Without calling this, newly created synapses will be invisible to queries!
    pub fn synapse_count(&self) -> usize {
        self.synapse_storage
            .read()
            .expect("synapse storage lock")
            .count()
    }

    /// Stamp `group` onto synapses in `[start, end)`. Group 0 leaves them unmarked.
    pub fn stamp_synapse_modulation_group(&self, start: usize, end: usize, group: u16) {
        if group == 0 || start >= end {
            return;
        }
        let mut storage = self.synapse_storage.write().expect("synapse storage lock");
        storage.ensure_modulation_groups();
        let end = end.min(storage.count());
        for index in start..end {
            storage.set_modulation_group(index, group);
        }
    }

    pub fn rebuild_synapse_index(&mut self) {
        let synapse_storage = self.synapse_storage.read().unwrap();
        let mut prop_engine = self.propagation_engine.write().unwrap();
        prop_engine.build_synapse_index(&*synapse_storage);
        drop(prop_engine);
        drop(synapse_storage);

        // Keep STDP mapping index in sync with synapse topology.
        self.rebuild_stdp_mapping_index();
    }

    /// Register or update STDP / R-STDP parameters for a plastic cortical mapping A→B.
    ///
    /// Rebuilds the per-mapping synapse index so any synapses already present between A and B
    /// are immediately picked up by the plasticity loop. Without this rebuild, registering a
    /// mapping after the synapses exist would silently no-op.
    pub fn register_stdp_mapping(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        params: StdpMappingParams,
    ) -> Result<()> {
        if params.plasticity_window == 0 {
            return Err(FeagiError::RuntimeError(
                "plasticity_window must be > 0".to_string(),
            ));
        }

        // Wireheading lint. Driver areas of reward modulators must never receive plastic input,
        // otherwise the brain can learn to inject its own reward by stimulating the driver.
        // Two checks are needed because mapping registration order is not guaranteed:
        //   1. The new mapping itself terminates on a reward driver of an existing plastic mapping.
        //   2. The new mapping's reward drivers already receive an existing plastic mapping.
        if params.is_plastic() {
            let mappings = self.stdp_mappings.read().unwrap();
            let modulators = self.modulator_engine.lock().unwrap();
            let new_protected = modulators.reward_driver_areas(params.modulation_group);
            for (existing_key, existing_params) in mappings.iter() {
                if !existing_params.is_plastic() {
                    continue;
                }
                let existing_protected =
                    modulators.reward_driver_areas(existing_params.modulation_group);
                if existing_protected.contains(&dst_cortical_idx) {
                    return Err(FeagiError::RuntimeError(format!(
                        "Wireheading violation: plastic mapping {} -> {} would write into the \
                         reward driver area {} of mapping {} -> {}. Reward drivers must be \
                         driven by non-plastic input only.",
                        src_cortical_idx,
                        dst_cortical_idx,
                        dst_cortical_idx,
                        existing_key.0,
                        existing_key.1
                    )));
                }
                if new_protected.contains(&existing_key.1) {
                    return Err(FeagiError::RuntimeError(format!(
                        "Wireheading violation: reward driver area {} of mapping {} -> {} \
                         already receives plastic input via mapping {} -> {}. Reward drivers \
                         must be driven by non-plastic input only.",
                        existing_key.1,
                        src_cortical_idx,
                        dst_cortical_idx,
                        existing_key.0,
                        existing_key.1
                    )));
                }
            }
        }

        let key: CorticalMappingKey = (src_cortical_idx, dst_cortical_idx);
        self.stdp_mappings.write().unwrap().insert(key, params);
        self.rebuild_stdp_mapping_index();
        Ok(())
    }

    /// Registered STDP / R-STDP parameters for a cortical mapping A→B, if any.
    pub fn stdp_mapping_params(
        &self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> Option<StdpMappingParams> {
        let key: CorticalMappingKey = (src_cortical_idx, dst_cortical_idx);
        self.stdp_mappings.read().unwrap().get(&key).cloned()
    }

    /// Unregister STDP parameters for a cortical mapping A→B.
    pub fn unregister_stdp_mapping(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> bool {
        let key: CorticalMappingKey = (src_cortical_idx, dst_cortical_idx);
        let removed = self.stdp_mappings.write().unwrap().remove(&key).is_some();
        if removed {
            self.rebuild_stdp_mapping_index();
        }
        removed
    }

    /// Freeze or unfreeze plasticity on a registered mapping A→B without touching its rule.
    ///
    /// The switch is stored for the pair even when it is not registered (a plastic rule with
    /// `plasticity_mode: off`), so it applies once the mode is switched on. Returns whether
    /// a plastic mapping is registered for the pair.
    pub fn set_stdp_mapping_frozen(
        &mut self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
        frozen: bool,
    ) -> bool {
        let key: CorticalMappingKey = (src_cortical_idx, dst_cortical_idx);
        let registered = self.stdp_mappings.read().unwrap().contains_key(&key);
        let mut set = self.learning_frozen_mappings.write().unwrap();
        if frozen {
            set.insert(key);
        } else {
            set.remove(&key);
        }
        registered
    }

    /// `Some(frozen)` for a registered plastic mapping A→B, `None` when none is registered.
    pub fn is_stdp_mapping_frozen(
        &self,
        src_cortical_idx: u32,
        dst_cortical_idx: u32,
    ) -> Option<bool> {
        let key: CorticalMappingKey = (src_cortical_idx, dst_cortical_idx);
        if !self.stdp_mappings.read().unwrap().contains_key(&key) {
            return None;
        }
        Some(self.learning_frozen_mappings.read().unwrap().contains(&key))
    }

    fn rebuild_stdp_mapping_index(&self) {
        let mappings = self.stdp_mappings.read().unwrap().clone();
        if mappings.is_empty() {
            *self.stdp_mapping_index.write().unwrap() = AHashMap::new();
            return;
        }

        let synapse_storage = self.synapse_storage.read().unwrap();
        let neuron_storage = self.neuron_storage.read().unwrap();
        let propagation_engine = self.propagation_engine.read().unwrap();

        let mut index: AHashMap<CorticalMappingKey, Vec<usize>> =
            AHashMap::with_capacity(mappings.len());

        for syn_idx in 0..synapse_storage.count() {
            if !synapse_storage.valid_mask()[syn_idx] {
                continue;
            }

            let src_neuron = synapse_storage.source_neurons()[syn_idx] as usize;
            let dst_neuron = synapse_storage.target_neurons()[syn_idx] as usize;
            let cortical_area_for_neuron = |neuron_id: usize| {
                if neuron_id < neuron_storage.count() && neuron_storage.valid_mask()[neuron_id] {
                    return Some(neuron_storage.cortical_areas()[neuron_id]);
                }
                if neuron_id >= MEMORY_NEURON_ID_START as usize {
                    return propagation_engine
                        .neuron_to_area
                        .get(&NeuronId(neuron_id as u32))
                        .and_then(|id| self.get_cortical_area_id(id.as_base_64().as_str()));
                }
                None
            };
            let Some(src_area) = cortical_area_for_neuron(src_neuron) else {
                continue;
            };
            let Some(dst_area) = cortical_area_for_neuron(dst_neuron) else {
                continue;
            };
            let key: CorticalMappingKey = (src_area, dst_area);

            if mappings.contains_key(&key) {
                index.entry(key).or_default().push(syn_idx);
            }
        }

        *self.stdp_mapping_index.write().unwrap() = index;
    }

    /// Whether `target` neuron id lies in cortical area `dst_area` (numeric index).
    ///
    /// Dense LIF neurons use [`NeuronStorage`]; memory neuron ids (`50_000_000+`) are not array
    /// indices and must be resolved via [`SynapticPropagationEngine::neuron_to_area`] so
    /// associative STDP can detect an existing synapse and avoid creating duplicates.
    fn stdp_target_in_dst_cortical_area(
        &self,
        prop_engine: &SynapticPropagationEngine,
        neuron_storage: &R::NeuronStorage<T>,
        neuron_count: usize,
        target: u32,
        dst_area: u32,
    ) -> bool {
        let ti = target as usize;
        if ti < neuron_count && neuron_storage.valid_mask()[ti] {
            return neuron_storage.cortical_areas()[ti] == dst_area;
        }
        if target >= MEMORY_NEURON_ID_START {
            return prop_engine
                .neuron_to_area
                .get(&NeuronId(target))
                .and_then(|cid| self.get_cortical_area_id(cid.as_base_64().as_str()))
                .is_some_and(|idx| idx == dst_area);
        }
        false
    }

    /// Record memory-neuron endpoints of a synapse that just committed reward-gated LTP.
    /// Ids below `MEMORY_NEURON_ID_START` (dense placeholder neurons) are ignored.
    /// Mark one memory neuron the way a positive reward-gated LTP commit does.
    pub fn mark_reward_consolidated_memory_neuron(&self, neuron_id: u32) {
        self.note_reward_consolidated(neuron_id, neuron_id);
    }

    fn note_reward_consolidated(&self, src_neuron: u32, dst_neuron: u32) {
        let mut set = self.reward_consolidated_memory_neurons.lock().unwrap();
        for id in [src_neuron, dst_neuron] {
            if id >= MEMORY_NEURON_ID_START {
                set.insert(id);
            }
        }
    }

    /// Take the memory-neuron ids marked for reward consolidation since the last call.
    ///
    /// Rule: when a positive reward commits LTP on an associative synapse of a reward-gated
    /// mapping (a new synapse is synthesized, or an existing weight rises), both memory-neuron
    /// endpoints are marked. The plasticity service promotes them to long-term memory so the
    /// learned association survives short-term expiry. Negative or zero reward and plain
    /// (non-reward-gated) STDP never mark anything.
    pub fn drain_reward_consolidated_memory_neurons(&self) -> Vec<u32> {
        let mut set = self.reward_consolidated_memory_neurons.lock().unwrap();
        set.drain().collect()
    }

    fn apply_stdp_updates_for_burst(
        &self,
        burst_timestep: u64,
        fire_ledger: &crate::fire_ledger::FireLedger,
        episodic_fire_ledger: &crate::fire_ledger::FireLedger,
    ) -> Result<()> {
        // Frozen mappings keep their registration (and ledger tracking) but are invisible
        // to this pass, so their weights, traces and synapse set stay exactly as they are.
        //
        // A `synaptic.learning_rate` factor at or below 0 is a full stop, the same as frozen:
        // traces, commits and synthesis all pause (traces are neither cleared nor decayed).
        // The decision is made once per mapping per burst, here, and both the trace/commit
        // loop and the synthesis loop below only see the mappings that remain.
        let learning_factors: AHashMap<u16, f32> = {
            let modulators = self.modulator_engine.lock().map_err(|_| {
                FeagiError::RuntimeError("modulator engine lock poisoned".to_string())
            })?;
            self.stdp_mappings
                .read()
                .unwrap()
                .values()
                .map(|params| {
                    (
                        params.modulation_group,
                        modulators.learning_factor(params.modulation_group),
                    )
                })
                .collect()
        };
        let frozen_mappings = self.learning_frozen_mappings.read().unwrap().clone();
        let frozen_areas = self.learning_frozen_areas.read().unwrap().clone();
        let area_frozen = |idx: u32| frozen_areas.contains(&idx) || self.memory_freeze_active(idx);
        let mappings: AHashMap<CorticalMappingKey, StdpMappingParams> = self
            .stdp_mappings
            .read()
            .unwrap()
            .iter()
            .filter(|(key, params)| {
                let learning_blocked = frozen_mappings.contains(*key)
                    || area_frozen(key.0)
                    || area_frozen(key.1)
                    || learning_factors
                        .get(&params.modulation_group)
                        .copied()
                        .unwrap_or(1.0)
                        <= 0.0;
                !learning_blocked
            })
            .map(|(key, params)| (*key, *params))
            .collect();
        if mappings.is_empty() {
            return Ok(());
        }

        let mapping_index = self.stdp_mapping_index.read().unwrap().clone();
        let has_bidirectional = mappings.values().any(|params| params.bidirectional_stdp);
        let has_associative_memory_mapping = mappings
            .values()
            .any(|params| params.associative_memory_mapping);
        if mapping_index.is_empty() && !has_bidirectional && !has_associative_memory_mapping {
            return Ok(());
        }
        // @cursor:critical-path — one bump per burst that commits a weight or a learned synapse.
        let mut synaptic_plasticity_committed = false;

        if has_bidirectional {
            let neuron_storage = self.neuron_storage.read().unwrap();
            let synapse_storage = self.synapse_storage.read().unwrap();
            for (key, params) in &mappings {
                if !params.bidirectional_stdp {
                    continue;
                }
                let Some(syn_indices) = mapping_index.get(key) else {
                    continue;
                };
                for &syn_idx in syn_indices {
                    if syn_idx >= synapse_storage.count() || !synapse_storage.valid_mask()[syn_idx]
                    {
                        continue;
                    }
                    let src_neuron = synapse_storage.source_neurons()[syn_idx];
                    let dst_neuron = synapse_storage.target_neurons()[syn_idx];
                    let src_idx = src_neuron as usize;
                    let dst_idx = dst_neuron as usize;
                    if src_idx >= neuron_storage.count()
                        || dst_idx >= neuron_storage.count()
                        || !neuron_storage.valid_mask()[src_idx]
                        || !neuron_storage.valid_mask()[dst_idx]
                    {
                        continue;
                    }
                }
            }
        }

        struct StdpActivityWindow {
            src_any: RoaringBitmap,
            dst_any: RoaringBitmap,
            /// Synthesis candidates: `*_any` / `*_all` with memory neurons kept only when they
            /// fired by episodic encode in the window (not by associative recall).
            src_any_encoded: RoaringBitmap,
            dst_any_encoded: RoaringBitmap,
            src_all_encoded: RoaringBitmap,
            dst_all_encoded: RoaringBitmap,
        }

        // Memory neurons that fired by episodic encode (pattern injection) anywhere in the
        // window, or `None` when the episodic ledger cannot answer for this area and depth
        // (callers then fall back to all fires).
        let episodic_memory_any = |area: u32, depth: usize| -> Option<RoaringBitmap> {
            let window = episodic_fire_ledger
                .get_dense_window_bitmaps(area, burst_timestep, depth)
                .ok()?;
            let mut any = RoaringBitmap::new();
            for (_t, bm) in window {
                any |= &bm;
            }
            Some(any)
        };
        // Keep non-memory ids; keep memory ids only when they fired by encode.
        let encoded_only =
            |ids: &RoaringBitmap, encoded: &Option<RoaringBitmap>| -> RoaringBitmap {
                match encoded {
                    Some(enc) => RoaringBitmap::from_iter(
                        ids.iter()
                            .filter(|&id| id < MEMORY_NEURON_ID_START || enc.contains(id)),
                    ),
                    None => ids.clone(),
                }
            };

        // Precompute which mappings carry associative-memory behavior.
        // This decouples "memory-neuron IDs are eligible for STDP windows" from
        // "mapping is bidirectional". Associative mappings are directional now,
        // but they still rely on memory-neuron IDs (50_000_000+) for learning.
        let associative_mapping_flags: AHashMap<CorticalMappingKey, bool> = {
            let synapse_storage = self.synapse_storage.read().unwrap();
            let mut flags = AHashMap::with_capacity(mappings.len());
            for (key, params) in &mappings {
                let syn_indices = mapping_index.get(key).cloned().unwrap_or_default();
                let has_associative_edges = syn_indices.iter().any(|&syn_idx| {
                    syn_idx < synapse_storage.count()
                        && synapse_storage.valid_mask()[syn_idx]
                        && (synapse_storage.edge_flags()[syn_idx] & SYNAPSE_EDGE_ASSOCIATIVE_MEMORY)
                            != 0
                });
                flags.insert(
                    *key,
                    params.associative_memory_mapping || has_associative_edges,
                );
            }
            flags
        };

        // Precompute window activity sets per mapping.
        let mut activity_sets: AHashMap<CorticalMappingKey, StdpActivityWindow> =
            AHashMap::with_capacity(mappings.len());

        for (key @ (src_area, dst_area), params) in &mappings {
            let depth = params.plasticity_window;
            let src_window =
                match fire_ledger.get_dense_window_bitmaps(*src_area, burst_timestep, depth) {
                    Ok(w) => w,
                    Err(_) => continue, // insufficient history / not tracked yet
                };
            let dst_window =
                match fire_ledger.get_dense_window_bitmaps(*dst_area, burst_timestep, depth) {
                    Ok(w) => w,
                    Err(_) => continue,
                };

            let mut src_any = RoaringBitmap::new();
            let mut src_iter = src_window.into_iter();
            let Some((_t, first)) = src_iter.next() else {
                continue;
            };
            let mut src_all = first.clone();
            src_any |= &first;
            for (_t, bm) in src_iter {
                src_any |= &bm;
                src_all &= &bm;
            }

            let mut dst_any = RoaringBitmap::new();
            let mut dst_iter = dst_window.into_iter();
            let Some((_t, first)) = dst_iter.next() else {
                continue;
            };
            let mut dst_all = first.clone();
            dst_any |= &first;
            for (_t, bm) in dst_iter {
                dst_any |= &bm;
                dst_all &= &bm;
            }

            let include_memory_neuron_ids = params.bidirectional_stdp
                || associative_mapping_flags.get(key).copied().unwrap_or(false);
            let (src_any, src_all, dst_any, dst_all) = if include_memory_neuron_ids {
                // Keep dynamic memory neuron IDs for:
                // - legacy bidirectional STDP, and
                // - directional associative mappings stamped with associative edge flags.
                (src_any, src_all, dst_any, dst_all)
            } else {
                (
                    RoaringBitmap::from_iter(
                        src_any.iter().filter(|&id| id < MEMORY_NEURON_ID_START),
                    ),
                    RoaringBitmap::from_iter(
                        src_all.iter().filter(|&id| id < MEMORY_NEURON_ID_START),
                    ),
                    RoaringBitmap::from_iter(
                        dst_any.iter().filter(|&id| id < MEMORY_NEURON_ID_START),
                    ),
                    RoaringBitmap::from_iter(
                        dst_all.iter().filter(|&id| id < MEMORY_NEURON_ID_START),
                    ),
                )
            };

            let src_encoded = episodic_memory_any(*src_area, depth);
            let dst_encoded = episodic_memory_any(*dst_area, depth);
            let src_any_encoded = encoded_only(&src_any, &src_encoded);
            let dst_any_encoded = encoded_only(&dst_any, &dst_encoded);
            let src_all_encoded = encoded_only(&src_all, &src_encoded);
            let dst_all_encoded = encoded_only(&dst_all, &dst_encoded);

            activity_sets.insert(
                *key,
                StdpActivityWindow {
                    src_any,
                    dst_any,
                    src_any_encoded,
                    dst_any_encoded,
                    src_all_encoded,
                    dst_all_encoded,
                },
            );
        }

        if activity_sets.is_empty() {
            return Ok(());
        }

        // Unified plasticity update: maintain per-synapse eligibility traces and commit weights
        // modulated by R(t). This single code path handles both `PlasticityMode::Stdp` and
        // `PlasticityMode::RStdp`:
        //   - Stdp:  trace_decay = 0  → trace fully reset each burst (legacy semantics);
        //            R(t) = 1         → weight commit equals the burst's STDP delta exactly.
        //   - RStdp: trace_decay = exp(-1 / eligibility_decay_bursts) → trace persists;
        //            R(t) = density(reward_source) - density(punishment_source).
        //
        // Step ordering per synapse (option (a) end-of-burst timing):
        //   1. e_ij <- e_ij * decay
        //   2. if co-fire across the plasticity window:                e_ij += 1
        //      else if uncorrelated firing across the window:          e_ij -= 1
        //        (skipped when the mapping's `one_sided_firing` is `Ignore`)
        //      (e_ij is a unitless event count; LTP/LTD magnitudes apply at commit)
        //   3. w_ij += eta * R(t) * e_ij * step, step chosen by sign (clamp at 0 on negative
        //      deltas): R>0,e>0 -> delta_plus; R>0,e<0 -> delta_minus; R<0,e>0 -> delta_minus;
        //      R<0,e<0 -> skipped.
        let modulators = self
            .modulator_engine
            .lock()
            .map_err(|_| FeagiError::RuntimeError("modulator engine lock poisoned".to_string()))?;
        let mut reward_gated_mappings: AHashSet<CorticalMappingKey> = AHashSet::new();
        let reward_signals: AHashMap<CorticalMappingKey, f32> = {
            let mut reward_signals: AHashMap<CorticalMappingKey, f32> =
                AHashMap::with_capacity(mappings.len());
            for (key, params) in &mappings {
                // A mapping that subscribes to `synaptic.reward` is reward-gated in every
                // plastic mode: plain Hebbian LTP must not run while the reward driver is
                // silent, otherwise the subscription has no effect in `stdp` mode.
                let reward_gated = matches!(params.plasticity_mode, PlasticityMode::RStdp)
                    || modulators.group_has_reward(params.modulation_group);
                let r = match params.plasticity_mode {
                    PlasticityMode::Off => continue,
                    PlasticityMode::Stdp | PlasticityMode::RStdp if reward_gated => {
                        modulators.reward_for_group(params.modulation_group)
                            * modulators.learning_factor(params.modulation_group)
                    }
                    PlasticityMode::Stdp | PlasticityMode::RStdp => {
                        modulators.learning_factor(params.modulation_group)
                    }
                };
                reward_signals.insert(*key, r);
                if reward_gated {
                    reward_gated_mappings.insert(*key);
                }
            }
            reward_signals
        };
        drop(modulators);

        {
            let neuron_storage = self.neuron_storage.read().unwrap();
            let mut synapse_storage = self.synapse_storage.write().unwrap();
            for (key, params) in &mappings {
                if matches!(params.plasticity_mode, PlasticityMode::Off) {
                    continue;
                }
                let Some(activity) = activity_sets.get(key) else {
                    continue;
                };
                let Some(syn_indices) = mapping_index.get(key) else {
                    continue;
                };

                let delta_plus = params.delta_plus_u8() as f32;
                let delta_minus = params.delta_minus_u8() as f32;
                let trace_decay = params.trace_decay_factor();
                let reward = *reward_signals.get(key).unwrap_or(&0.0);

                // No-op fast path: nothing to learn for this mapping this burst.
                if delta_plus == 0.0 && delta_minus == 0.0 && reward == 0.0 {
                    continue;
                }

                for &syn_idx in syn_indices {
                    if syn_idx >= synapse_storage.count() || !synapse_storage.valid_mask()[syn_idx]
                    {
                        continue;
                    }
                    // Episode links are ordered and flagged: the unordered pass never changes them.
                    if synapse_storage.edge_flags()[syn_idx] & SYNAPSE_EDGE_SEQUENTIAL_MEMORY != 0 {
                        continue;
                    }

                    let src_neuron = synapse_storage.source_neurons()[syn_idx];
                    let dst_neuron = synapse_storage.target_neurons()[syn_idx];

                    if params.bidirectional_stdp {
                        let src_idx = src_neuron as usize;
                        let dst_idx = dst_neuron as usize;
                        if src_idx < neuron_storage.count()
                            && dst_idx < neuron_storage.count()
                            && neuron_storage.valid_mask()[src_idx]
                            && neuron_storage.valid_mask()[dst_idx]
                        {
                            let weight = synapse_storage.weights()[syn_idx];
                            let psp = synapse_storage.postsynaptic_potentials()[syn_idx];
                            let src_threshold = neuron_storage.thresholds()[src_idx].to_f32();
                            let dst_threshold = neuron_storage.thresholds()[dst_idx].to_f32();
                            tracing::trace!(
                                target: "feagi-burst-engine",
                                "associative-stdp synapse burst={} mapping=({}->{}) synapse_idx={} src_neuron={} dst_neuron={} weight={} psp={} src_threshold={} dst_threshold={}",
                                burst_timestep,
                                key.0,
                                key.1,
                                syn_idx,
                                src_neuron,
                                dst_neuron,
                                weight,
                                psp,
                                src_threshold,
                                dst_threshold
                            );
                        }
                    }

                    // Step 1: decay any persistent trace (factor 0 for STDP = full reset).
                    let mut e_ij = synapse_storage.eligibility_traces()[syn_idx] * trace_decay;

                    // Step 2: apply correlation-window stimulus.
                    //
                    // For existing synapses, treat "both ends fired at least once in the
                    // configured window" as a positive association signal. Reserve LTD for
                    // one-sided activity in the same window.
                    //
                    // `src_all`/`dst_all` remain the stricter criterion for generic
                    // bidirectional STDP synthesis. Directed associative mappings use
                    // `src_any`/`dst_any`, allowing either pair to fire at any point in
                    // their configured plasticity window.
                    // Associative-memory edges can be seeded with a dense placeholder neuron id
                    // while runtime activity comes from dynamic memory neuron ids in the same
                    // cortical area. For a placeholder endpoint (id below
                    // `MEMORY_NEURON_ID_START`) treat "any activity in the area" as endpoint
                    // activity so seeded edges are not blocked by id mismatch. Learned synapses
                    // between concrete memory neurons carry the same edge flag, but their
                    // endpoints are exact ids: each counts as present only if that id fired in
                    // the window, otherwise unrelated learned links would share credit or
                    // punishment whenever any neuron in either area fires.
                    let associative_edge = (synapse_storage.edge_flags()[syn_idx]
                        & SYNAPSE_EDGE_ASSOCIATIVE_MEMORY)
                        != 0;
                    let src_any_present = activity.src_any.contains(src_neuron)
                        || (associative_edge
                            && src_neuron < MEMORY_NEURON_ID_START
                            && !activity.src_any.is_empty());
                    let dst_any_present = activity.dst_any.contains(dst_neuron)
                        || (associative_edge
                            && dst_neuron < MEMORY_NEURON_ID_START
                            && !activity.dst_any.is_empty());
                    let co_fired_within_window = src_any_present && dst_any_present;
                    if co_fired_within_window {
                        e_ij += 1.0;
                    } else if !params.associative_memory_mapping
                        && params.one_sided_firing == OneSidedFiring::Decrement
                        && (src_any_present || dst_any_present)
                        && delta_minus > 0.0
                    {
                        e_ij -= 1.0;
                    }

                    synapse_storage.eligibility_traces_mut()[syn_idx] = e_ij;

                    // Step 3: R(t)-modulated weight commit.
                    //
                    // `e_ij` counts events (+1 co-firing, -1 one-sided firing); the step
                    // magnitude is picked by sign:
                    //   R > 0, e > 0: delta_plus (LTP)
                    //   R > 0, e < 0: delta_minus (LTD, one-sided firing)
                    //   R < 0, e > 0: delta_minus (LTD, punished co-firing)
                    //   R < 0, e < 0: skipped (punishment must never potentiate)
                    // A step of 0 means no change, so LTP 0 disables reward only and
                    // LTD 0 disables punishment and one-sided depression.
                    //
                    // Positive deltas are clamped to `params.max_weight` (default
                    // `f32::INFINITY`) to prevent runaway potentiation when the integer-valued
                    // `delta_plus` and persistent eligibility traces would otherwise compound
                    // without bound under sustained reward. Negative deltas are floored at
                    // `0.0` as before so LTD / punishment can still drive a synapse to zero
                    // regardless of `max_weight`.
                    if reward != 0.0
                        && e_ij != 0.0
                        && (!params.associative_memory_mapping || co_fired_within_window)
                    {
                        let step = if reward > 0.0 && e_ij > 0.0 {
                            Some(delta_plus)
                        } else if reward > 0.0 || e_ij > 0.0 {
                            // R > 0 with e < 0, or R < 0 with e > 0.
                            Some(delta_minus)
                        } else {
                            // R < 0 with e < 0: skip.
                            None
                        };
                        let delta_w = match step {
                            Some(step) => params.plasticity_eta * reward * e_ij * step,
                            None => 0.0,
                        };
                        let old = synapse_storage.weights()[syn_idx];
                        let new_w = if delta_w >= 0.0 {
                            (old + delta_w).min(params.max_weight)
                        } else {
                            (old + delta_w).max(0.0)
                        };
                        if new_w != old {
                            synapse_storage.weights_mut()[syn_idx] = new_w;
                            synaptic_plasticity_committed = true;
                        }
                        // Reward consolidates the memories it trains (see
                        // `drain_reward_consolidated_memory_neurons`).
                        if delta_w > 0.0 && reward_gated_mappings.contains(key) {
                            self.note_reward_consolidated(src_neuron, dst_neuron);
                        }
                    }
                }
            }
        }

        // Create new synapses for synchronized activity.
        //
        // Directional associative-memory mappings (`bidirectional_stdp = false`) still need
        // forward synapse synthesis between concrete memory neuron ids; only the reverse
        // direction should require an explicit reverse mapping.
        let mut created_synapses = false;
        let mut created_by_mapping: Vec<(u32, u32, usize)> = Vec::new();
        for (key @ (src_area, dst_area), params) in &mappings {
            let allow_synapse_synthesis = params.bidirectional_stdp
                || params.associative_memory_mapping
                || associative_mapping_flags.get(key).copied().unwrap_or(false);
            if !allow_synapse_synthesis {
                continue;
            }
            let Some(activity) = activity_sets.get(key) else {
                continue;
            };
            let reward = *reward_signals.get(key).unwrap_or(&0.0);
            // Reward-gated mappings (R-STDP, or any mode subscribed to `synaptic.reward`)
            // require a positive net reward to commit the initial LTP that creates an
            // associative edge. Neutral activity records no connection; punishment cannot
            // depress a synapse that does not yet exist.
            if reward_gated_mappings.contains(key) && reward <= 0.0 {
                continue;
            }

            let delta_plus = params.delta_plus_u8();
            // New links are taught by encoding, not by recall: a memory neuron that only
            // fired through an associative synapse is not a synthesis candidate.
            let (source_candidates, destination_candidates) = if params.associative_memory_mapping {
                (&activity.src_any_encoded, &activity.dst_any_encoded)
            } else {
                (&activity.src_all_encoded, &activity.dst_all_encoded)
            };
            if delta_plus == 0 || source_candidates.is_empty() || destination_candidates.is_empty()
            {
                continue;
            }

            let assoc_pred = self.memory_neuron_assoc_predicate.read().unwrap().clone();

            let mut new_sources = Vec::new();
            let mut new_targets = Vec::new();
            let mut new_weights = Vec::new();
            let mut new_psps = Vec::new();
            let mut new_types = Vec::new();

            {
                let prop_engine = self.propagation_engine.read().unwrap();
                let synapse_storage = self.synapse_storage.read().unwrap();
                let neuron_storage = self.neuron_storage.read().unwrap();
                let neuron_count = neuron_storage.count();

                for src_neuron in source_candidates.iter() {
                    let source = NeuronId(src_neuron);
                    let mut existing_targets = AHashSet::new();
                    if let Some(indices) = prop_engine.synapse_index.get(&source) {
                        for &syn_idx in indices {
                            if syn_idx >= synapse_storage.count()
                                || !synapse_storage.valid_mask()[syn_idx]
                                || synapse_storage.edge_flags()[syn_idx]
                                    & SYNAPSE_EDGE_SEQUENTIAL_MEMORY
                                    != 0
                            {
                                continue;
                            }
                            let target = synapse_storage.target_neurons()[syn_idx];
                            if self.stdp_target_in_dst_cortical_area(
                                &prop_engine,
                                &*neuron_storage,
                                neuron_count,
                                target,
                                *dst_area,
                            ) {
                                existing_targets.insert(target);
                            }
                        }
                    }

                    for dst_neuron in destination_candidates.iter() {
                        if existing_targets.contains(&dst_neuron) {
                            continue;
                        }
                        if src_neuron >= MEMORY_NEURON_ID_START
                            && dst_neuron >= MEMORY_NEURON_ID_START
                        {
                            let both_assoc = assoc_pred
                                .as_ref()
                                .map(|p| p(src_neuron) && p(dst_neuron))
                                .unwrap_or(true);
                            if !both_assoc {
                                continue;
                            }
                        }
                        let src_idx = src_neuron as usize;
                        let dst_idx = dst_neuron as usize;
                        if src_idx < neuron_count && dst_idx < neuron_count {
                            let src_threshold = neuron_storage.thresholds()[src_idx].to_f32();
                            let dst_threshold = neuron_storage.thresholds()[dst_idx].to_f32();
                            tracing::trace!(
                                target: "feagi-burst-engine",
                                "associative-stdp LTP new synapse burst={} mapping=({}->{}) src_neuron={} dst_neuron={} weight={} psp={} src_threshold={} dst_threshold={}",
                                burst_timestep,
                                key.0,
                                key.1,
                                src_neuron,
                                dst_neuron,
                                delta_plus,
                                params.synapse_psp,
                                src_threshold,
                                dst_threshold
                            );
                        }
                        new_sources.push(NeuronId(src_neuron));
                        new_targets.push(NeuronId(dst_neuron));
                        new_weights.push(SynapticWeight(delta_plus as f32));
                        new_psps.push(SynapticPsp(params.synapse_psp));
                        new_types.push(params.synapse_type);
                    }
                }
            }

            if !new_sources.is_empty() {
                let source_ids: Vec<u32> = new_sources.iter().map(|n| n.0).collect();
                let target_ids: Vec<u32> = new_targets.iter().map(|n| n.0).collect();
                let weight_vals: Vec<f32> = new_weights.iter().map(|w| w.0).collect();
                let psp_vals: Vec<f32> = new_psps.iter().map(|c| c.0).collect();
                let type_vals: Vec<u8> = new_types.iter().map(|t| *t as u8).collect();
                let n_new = source_ids.len();
                let stdp_edge_flags: Vec<u8> = vec![SYNAPSE_EDGE_ASSOCIATIVE_MEMORY; n_new];
                let delay_bursts: Vec<u8> = vec![params.synapse_delay_bursts.max(1); n_new];

                self.synapse_storage
                    .write()
                    .unwrap()
                    .add_synapses_batch(
                        &source_ids,
                        &target_ids,
                        &weight_vals,
                        &psp_vals,
                        &type_vals,
                        Some(stdp_edge_flags.as_slice()),
                        &delay_bursts,
                    )
                    .map_err(|e| {
                        FeagiError::RuntimeError(format!("Failed to add synapses batch: {:?}", e))
                    })?;
                if reward_gated_mappings.contains(key) {
                    // reward > 0 here (checked above): consolidate both endpoints.
                    for (src_id, dst_id) in source_ids.iter().zip(target_ids.iter()) {
                        self.note_reward_consolidated(*src_id, *dst_id);
                    }
                }
                created_synapses = true;
                synaptic_plasticity_committed = true;
                created_by_mapping.push((*src_area, *dst_area, n_new));
            }
        }

        if created_synapses {
            let synapse_storage = self.synapse_storage.read().unwrap();
            let mut prop_engine = self.propagation_engine.write().unwrap();
            prop_engine.build_synapse_index(&*synapse_storage);
            drop(prop_engine);
            drop(synapse_storage);
            self.rebuild_stdp_mapping_index();
        }

        if synaptic_plasticity_committed {
            let state = feagi_state_manager::StateManager::instance();
            if let Some(manager) = state.try_read() {
                manager.note_synaptic_plasticity_change();
                // Area property counts only move when morphology builds synapses.
                // Learned associative edges are created here, so the same counters
                // have to move or a memory area keeps reporting 0.
                for (src_idx, dst_idx, count) in created_by_mapping {
                    let created_u32 = u32::try_from(count).map_err(|_| {
                        FeagiError::RuntimeError(format!("created synapse count overflow: {count}"))
                    })?;
                    if let Some(src_id) = self.cortical_id_for_index(src_idx) {
                        manager.add_cortical_area_outgoing_synapses(&src_id.as_base_64(), count);
                    }
                    if let Some(dst_id) = self.cortical_id_for_index(dst_idx) {
                        manager.add_cortical_area_incoming_synapses(&dst_id.as_base_64(), count);
                    }
                    manager.get_core_state().add_synapse_count(created_u32);
                }
            };
        }

        Ok(())
    }

    /// Get neuron state for diagnostics (CFC, extended refractory, potential, etc.)
    /// Returns (cfc, cfc_limit, extended_refrac_period, potential, threshold, refrac_countdown)
    pub fn get_neuron_state(&self, neuron_id: NeuronId) -> Option<(u16, u16, u16, f32, f32, u16)> {
        // neuron_id == array index (direct access)
        let idx = neuron_id.0 as usize;
        if idx >= self.neuron_storage.read().unwrap().count()
            || !self.neuron_storage.read().unwrap().valid_mask()[idx]
        {
            return None;
        }

        Some((
            self.neuron_storage
                .read()
                .unwrap()
                .consecutive_fire_counts()[idx],
            self.neuron_storage
                .read()
                .unwrap()
                .consecutive_fire_limits()[idx],
            self.neuron_storage.read().unwrap().snooze_periods()[idx], // Extended refractory period (additive)
            crate::neural_dynamics::caught_up_membrane_charge(
                &*self.neuron_storage.read().unwrap(),
                idx,
                self.get_burst_count(),
            ),
            self.neuron_storage.read().unwrap().thresholds()[idx].to_f32()
                + self.neuron_storage.read().unwrap().threshold_fractions()[idx],
            self.neuron_storage.read().unwrap().refractory_countdowns()[idx],
        ))
    }
}

/// Phase 1 injection result
///
/// Migration status: Metrics struct for burst processing. Will be used for monitoring
/// and debugging once telemetry system is migrated from Python.
/// Warning about unused struct is expected during migration.
#[derive(Debug)]
#[allow(dead_code)] // In development - used for monitoring/debugging
struct InjectionResult {
    power_injections: usize,
    fatigue_injections: usize,
    synaptic_injections: usize,
    sensory_injections: usize,
}

/// Phase 1 injection with automatic power neuron discovery
///
/// 🔋 Power neurons are identified by cortical_idx = 1 (_power area)
/// No separate list - scans neuron array directly!
#[allow(clippy::too_many_arguments)]
fn phase1_injection_with_synapses<T: NeuralValue, N: NeuronStorage<Value = T>>(
    burst_count: u64,
    fcl: &mut FireCandidateList,
    neuron_storage: &mut N,
    synaptic_arrival_schedule: &mut crate::synaptic_arrival_schedule::SynapticArrivalSchedule,
    // Fires from burst N-1 (`current_fire_queue` at start of burst N); used for sparse MP reset.
    previous_fire_queue: &FireQueue,
    // FCL from burst N-1 (`last_fcl_snapshot` at start of burst N); used for sparse MP reset.
    last_fcl_snapshot: &[(NeuronId, f32)],
    power_amount: f32,
    pending_sensory: &std::sync::Mutex<Vec<(NeuronId, f32)>>,
    fatigue_active: bool,
    power_neuron_id: u32,
    memory_associative_fcl_input: &mut AHashMap<u32, f32>,
) -> Result<InjectionResult> {
    // Clear FCL from previous burst, then apply PSP scheduled for this burst (synaptic delay).
    fcl.clear();
    memory_associative_fcl_input.clear();
    synaptic_arrival_schedule.drain_into_phase1(burst_count, fcl, memory_associative_fcl_input);
    // Scheduled PSP from prior bursts (synaptic delay path); distinct from sensory/power below.
    let synaptic_count = fcl.len() + memory_associative_fcl_input.len();

    let sim_timestep = crate::sim_timestep();

    let mut power_count = 0;
    let mut sensory_count = 0;

    // 0. Drain pending sensory injections (AFTER clear, BEFORE power/synapses)
    let sensory_start = std::time::Instant::now();
    if let Ok(mut pending) = pending_sensory.lock() {
        if !pending.is_empty() {
            // 🔍 DEBUG: Log first sensory injection
            static FIRST_SENSORY_LOG: std::sync::Once = std::sync::Once::new();
            FIRST_SENSORY_LOG.call_once(|| {
                debug!("╔══════════════════════════════════════════════════════════════");
                debug!("║ [SENSORY-INJECTION] DRAINING STAGED SENSORY DATA");
                debug!(
                    "║ Injecting {} neurons AFTER FCL clear (prevents race)",
                    pending.len()
                );
                debug!("╚══════════════════════════════════════════════════════════════");
            });

            for (neuron_id, potential) in pending.drain(..) {
                fcl.add_candidate(neuron_id, potential);
                sensory_count += 1;
            }
        }
    }
    let sensory_duration = sensory_start.elapsed();

    // Warn when injection exceeds the configured simulation timestep.
    // This accounts for all use-cases (real-time, batch, etc.) because timestep is runtime-configured.
    if sensory_count > 0
        && sim_timestep > std::time::Duration::from_nanos(0)
        && sensory_duration > sim_timestep
        && should_emit_throttled_warning(&LAST_PHASE1_SENSORY_WARN_MS, WARN_THROTTLE_INTERVAL_MS)
    {
        warn!(
            "[PHASE1-SENSORY] Injection exceeded timestep: {:.2}ms > {:.2}ms ({} neurons)",
            sensory_duration.as_secs_f64() * 1000.0,
            sim_timestep.as_secs_f64() * 1000.0,
            sensory_count
        );
    }

    // 1. Power Injection + Membrane Potential Reset
    // O(1) access to cached power neuron ID (core area 1).
    static FIRST_LOG: std::sync::Once = std::sync::Once::new();
    FIRST_LOG.call_once(|| {
        info!("╔══════════════════════════════════════════════════════════════");
        info!("║ [POWER-INJECTION] 🔋 DIRECT ACCESS TO CACHED POWER NEURON");
        info!("║ Power neuron is injected via cached ID - O(1) access");
        info!("╚══════════════════════════════════════════════════════════════");
    });

    let neuron_count = neuron_storage.count();

    let power_start = std::time::Instant::now();

    if power_neuron_id != POWER_NEURON_UNSET {
        let idx = power_neuron_id as usize;
        if idx < neuron_count
            && neuron_storage.valid_mask()[idx]
            && neuron_storage.cortical_areas()[idx] == 1
        {
            fcl.add_candidate(NeuronId(power_neuron_id), power_amount);
            power_count += 1;
        }
    }

    // mp_charge_accumulation=false: sub-threshold charge must not carry across bursts.
    // Sparse O(|FCL_{N-1}|): clear MP only for last burst's FCL members who did *not* fire in
    // burst N-1 (`previous_fire_queue`). Firing neurons already have MP=0 from dynamics.
    // `last_fcl_snapshot` / `previous_fire_queue` are both from burst N-1 when processing burst N.
    let mut fired_previous = AHashSet::with_capacity(previous_fire_queue.total_neurons());
    for n in previous_fire_queue.get_all_neuron_ids() {
        fired_previous.insert(n.0);
    }
    for &(neuron_id, _potential) in last_fcl_snapshot {
        let idx = neuron_id.0 as usize;
        if idx >= neuron_count || !neuron_storage.valid_mask()[idx] {
            continue;
        }
        if fired_previous.contains(&neuron_id.0) {
            continue;
        }
        // Option B refractory: membrane is frozen for the whole burst; do not clear sub-threshold MP
        // here or Phase 2 sees zeros while countdown > 0 (looks like cross-burst dilution).
        if neuron_storage.refractory_countdowns()[idx] > 0 {
            continue;
        }
        if !neuron_storage.mp_charge_accumulation()[idx] {
            neuron_storage.membrane_potentials_mut()[idx] = T::zero();
            neuron_storage.membrane_fractions_mut()[idx] = 0.0;
        }
    }

    let power_duration = power_start.elapsed();

    // Warn when injection exceeds the configured simulation timestep.
    if power_count > 0
        && sim_timestep > std::time::Duration::from_nanos(0)
        && power_duration > sim_timestep
        && should_emit_throttled_warning(&LAST_PHASE1_POWER_WARN_MS, WARN_THROTTLE_INTERVAL_MS)
    {
        warn!(
            "[PHASE1-POWER] Injection exceeded timestep: {:.2}ms > {:.2}ms ({} neurons, total: {})",
            power_duration.as_secs_f64() * 1000.0,
            sim_timestep.as_secs_f64() * 1000.0,
            power_count,
            neuron_count
        );
    }

    // Log first injection and track power neuron count changes
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    static FIRST_INJECTION: AtomicBool = AtomicBool::new(false);
    static LAST_POWER_COUNT: AtomicUsize = AtomicUsize::new(0);

    let last_count = LAST_POWER_COUNT.load(Ordering::Relaxed);

    if !FIRST_INJECTION.load(Ordering::Relaxed) && power_count > 0 {
        // First burst with power neurons found
        info!(
            "[POWER-INJECTION] ✅ Injected {} power neurons into FCL",
            power_count
        );
        FIRST_INJECTION.store(true, Ordering::Relaxed);
        LAST_POWER_COUNT.store(power_count, Ordering::Relaxed);
    } else if power_count == 0 && FIRST_INJECTION.load(Ordering::Relaxed) && last_count > 0 {
        // Power neurons disappeared after working
        error!(
            "[POWER-INJECTION] ❌ ERROR: Power neurons DISAPPEARED! (was {}, now 0)",
            last_count
        );
        LAST_POWER_COUNT.store(0, Ordering::Relaxed);
    } else if power_count == 0 && !FIRST_INJECTION.load(Ordering::Relaxed) {
        // First burst with no power neurons (pre-embryogenesis)
        warn!("[POWER-INJECTION] ⚠️ No power neurons found yet (cortical_idx=1 '_power' area not created or empty) - will auto-discover after genome load");
        FIRST_INJECTION.store(true, Ordering::Relaxed);
        LAST_POWER_COUNT.store(0, Ordering::Relaxed);
    } else if power_count > 0 && last_count == 0 {
        // Power neurons APPEARED after being absent (0→N transition) - CRITICAL LOG
        info!(
            "[POWER-INJECTION] ✅ Power neurons NOW ACTIVE! Injected {} neurons into FCL (was 0, genome loaded successfully)",
            power_count
        );
        LAST_POWER_COUNT.store(power_count, Ordering::Relaxed);
    } else if power_count != last_count && power_count > 0 && last_count > 0 {
        // Power neuron count changed (N→M transition where both are non-zero)
        info!(
            "[POWER-INJECTION] ℹ️  Power neuron count changed: {} → {} neurons",
            last_count, power_count
        );
        LAST_POWER_COUNT.store(power_count, Ordering::Relaxed);
    }

    // 1.5. Fatigue Injection (conditional, extremely light)
    // Check fatigue_active boolean - if true, inject fatigue neurons (cortical_area = 2)
    let mut fatigue_count = 0;

    if fatigue_active {
        // Scan all neurons for _fatigue cortical area (cortical_idx = 2)
        for array_idx in 0..neuron_storage.count() {
            let neuron_id = array_idx as u32;
            if array_idx < neuron_storage.count() && neuron_storage.valid_mask()[array_idx] {
                let cortical_area = neuron_storage.cortical_areas()[array_idx];

                // Check if this is a fatigue neuron (cortical_area = 2)
                if cortical_area == 2 {
                    fcl.add_candidate(NeuronId(neuron_id), power_amount);
                    fatigue_count += 1;
                }
            }
        }

        if fatigue_count > 0 {
            trace!(
                "[FATIGUE-INJECTION] ⚠️  Fatigue detected! Injected {} fatigue neurons into FCL",
                fatigue_count
            );
        }
    }

    Ok(InjectionResult {
        power_injections: power_count,
        fatigue_injections: fatigue_count,
        synaptic_injections: synaptic_count,
        sensory_injections: sensory_count,
    })
}

// ═══════════════════════════════════════════════════════════
// Fire Ledger API (Extension of RustNPU impl)
// ═══════════════════════════════════════════════════════════
impl<
        R: Runtime,
        T: NeuralValue,
        B: crate::backend::ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>,
    > RustNPU<R, T, B>
{
    /// Neuron ids that fired in `cortical_idx` on the burst currently in the fire queue.
    ///
    /// `Some` means the queue timestep is `timestep`, including an empty list when that
    /// area did not fire. `None` means the queue is for a different burst, so the caller
    /// must keep the ledger frame.
    pub fn fired_neuron_ids_if_queue_timestep(
        &self,
        cortical_idx: u32,
        timestep: u64,
    ) -> Option<Vec<u32>> {
        let fire_structures = self.fire_structures.lock().unwrap();
        if fire_structures.current_fire_queue.timestep != timestep {
            return None;
        }
        let ids = fire_structures
            .current_fire_queue
            .get_area_neurons(cortical_idx)
            .map(|neurons| neurons.iter().map(|neuron| neuron.neuron_id.0).collect())
            .unwrap_or_default();
        Some(ids)
    }

    /// Get a dense, burst-aligned window of firing history as RoaringBitmaps.
    ///
    /// Returns exactly `depth` frames covering `[end_timestep - depth + 1 .. end_timestep]`.
    pub fn get_fire_ledger_dense_window_bitmaps(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_dense_window_bitmaps(cortical_idx, end_timestep, depth)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger query failed: {e}")))
    }

    /// Get the tracked FireLedger window size for a cortical area.
    pub fn get_fire_ledger_window_size(&self, cortical_idx: u32) -> Result<usize> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_tracked_window(cortical_idx)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger query failed: {e}")))
    }

    /// Track a cortical area in the FireLedger with an explicit window size.
    pub fn configure_fire_ledger_window(
        &mut self,
        cortical_idx: u32,
        window_size: usize,
    ) -> Result<()> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .track_area(cortical_idx, window_size)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger track failed: {e}")))?;
        Ok(())
    }

    /// Most recent FireLedger frames of a tracked area (oldest first, at most `max_depth`).
    pub fn get_fire_ledger_recent_frames(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_recent_frames(cortical_idx, max_depth)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger query failed: {e}")))
    }

    /// Most recent FireLedger frames of a tracked area with each fired id's stored fire kind
    /// (oldest first, at most `max_depth`). Read-only.
    pub fn get_fire_ledger_recent_frames_with_kinds(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<crate::fire_ledger::LedgerFrame>> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_recent_frames_with_kinds(cortical_idx, max_depth)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger query failed: {e}")))
    }

    /// Stop tracking a cortical area in the FireLedger. Returns whether it was tracked.
    pub fn untrack_fire_ledger_area(&mut self, cortical_idx: u32) -> bool {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .untrack_area(cortical_idx)
    }

    /// Get all tracked FireLedger window sizes (tracked areas only).
    pub fn get_all_fire_ledger_configs(&self) -> Vec<(u32, usize)> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_tracked_windows()
    }

    /// Enable membrane potential archival for a tracked area in the FireLedger.
    /// The area must already be tracked via `configure_fire_ledger_window`.
    pub fn enable_fire_ledger_mp_archival(&mut self, cortical_idx: u32) -> Result<()> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .enable_mp_archival(cortical_idx)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("FireLedger MP archival enable failed: {e}"))
            })
    }

    /// Get dense MP window for a tracked area (membrane potentials per neuron per timestep).
    pub fn get_fire_ledger_dense_window_mp(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, AHashMap<u32, f32>)>> {
        self.fire_structures
            .lock()
            .unwrap()
            .fire_ledger
            .get_dense_window_mp(cortical_idx, end_timestep, depth)
            .map_err(|e| FeagiError::RuntimeError(format!("FireLedger MP query failed: {e}")))
    }

    /// Track a cortical area on the episodic memory FireLedger (pattern-injection fires only).
    pub fn configure_episodic_memory_fire_ledger_window(
        &mut self,
        cortical_idx: u32,
        window_size: usize,
    ) -> Result<()> {
        self.fire_structures
            .lock()
            .unwrap()
            .episodic_memory_fire_ledger
            .track_area(cortical_idx, window_size)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Episodic memory FireLedger track failed: {e}"))
            })?;
        Ok(())
    }

    /// Most recent frames (oldest first) of the episodic memory FireLedger for a tracked area:
    /// the memory neurons that fired with [`crate::fire_structures::FIRE_KIND_EPISODIC_MEMORY`].
    /// Errors when the area is not tracked there. Read-only.
    pub fn get_episodic_memory_fire_ledger_recent_frames(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>> {
        self.fire_structures
            .lock()
            .unwrap()
            .episodic_memory_fire_ledger
            .get_recent_frames(cortical_idx, max_depth)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Episodic memory FireLedger query failed: {e}"))
            })
    }

    pub fn get_episodic_memory_fire_ledger_window_size(&self, cortical_idx: u32) -> Result<usize> {
        self.fire_structures
            .lock()
            .unwrap()
            .episodic_memory_fire_ledger
            .get_tracked_window(cortical_idx)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Episodic memory FireLedger query failed: {e}"))
            })
    }

    pub fn get_episodic_memory_fire_ledger_dense_window_bitmaps(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>> {
        self.fire_structures
            .lock()
            .unwrap()
            .episodic_memory_fire_ledger
            .get_dense_window_bitmaps(cortical_idx, end_timestep, depth)
            .map_err(|e| {
                FeagiError::RuntimeError(format!("Episodic memory FireLedger query failed: {e}"))
            })
    }

    /// Tracked areas for the episodic memory FireLedger only.
    pub fn get_all_episodic_memory_fire_ledger_configs(&self) -> Vec<(u32, usize)> {
        self.fire_structures
            .lock()
            .unwrap()
            .episodic_memory_fire_ledger
            .get_tracked_windows()
    }

    /// Set associative sparse LIF defaults for a memory cortical area (`cortical_idx`).
    ///
    /// See `plasticity/docs/memory-episodic-associative-design.md` §10.
    pub fn set_memory_associative_lif_params(
        &mut self,
        cortical_idx: u32,
        params: MemoryAssociativeLifParams,
    ) {
        self.fire_structures
            .lock()
            .unwrap()
            .memory_associative_lif_params
            .insert(cortical_idx, params);
    }

    /// Associative sparse LIF params currently registered for a memory area, if any.
    pub fn get_memory_associative_lif_params(
        &self,
        cortical_idx: u32,
    ) -> Option<MemoryAssociativeLifParams> {
        self.fire_structures
            .lock()
            .unwrap()
            .memory_associative_lif_params
            .get(&cortical_idx)
            .cloned()
    }

    /// Patch one field of an already-registered memory area's associative LIF params.
    ///
    /// No-op for areas without an entry (non-memory areas), so the regular per-area
    /// `update_cortical_area_*` setters keep memory areas in sync without a separate path.
    pub(crate) fn patch_memory_lif_params(
        &self,
        cortical_idx: u32,
        patch: impl FnOnce(&mut MemoryAssociativeLifParams),
    ) {
        if let Some(p) = self
            .fire_structures
            .lock()
            .unwrap()
            .memory_associative_lif_params
            .get_mut(&cortical_idx)
        {
            patch(p);
        }
    }
}

// ═══════════════════════════════════════════════════════════
// FQ Sampler API (Entry Point #2: Motor/Visualization Output)
// ═══════════════════════════════════════════════════════════
impl<
        R: Runtime,
        T: NeuralValue,
        B: crate::backend::ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>,
    > RustNPU<R, T, B>
{
    /// Sample the current Fire Queue for visualization/motor output
    ///
    /// Returns None if:
    /// - Rate limit not met
    /// - Fire Queue is empty
    /// - Burst already sampled (deduplication)
    ///
    /// Returns HashMap of cortical_idx -> area data
    ///
    /// ⚠️ DEPRECATED: This method triggers deduplication and may return None if burst already sampled.
    /// Use `get_latest_fire_queue_sample()` instead for non-consuming reads.
    pub fn sample_fire_queue(&mut self) -> Option<FireQueueSample> {
        let mut fire_structures = self.fire_structures.lock().unwrap();
        let current_fq_clone = fire_structures.current_fire_queue.clone();
        let sample_result = fire_structures.fq_sampler.sample(&current_fq_clone)?;
        drop(fire_structures);

        // Convert to Python-friendly format
        let mut result = AHashMap::new();
        for (cortical_idx, area_data) in sample_result.areas {
            result.insert(
                cortical_idx,
                (
                    area_data.neuron_ids,
                    area_data.coordinates_x,
                    area_data.coordinates_y,
                    area_data.coordinates_z,
                    area_data.potentials,
                ),
            );
        }

        Some(result)
    }

    /// Get the latest cached Fire Queue sample (non-consuming read)
    ///
    /// This returns the most recent sample WITHOUT triggering rate limiting or deduplication.
    /// Perfect for Python wrappers and SHM writers that need to read the same burst multiple times.
    ///
    /// Returns None if no sample has been taken yet (no bursts processed).
    pub fn get_latest_fire_queue_sample(&self) -> Option<FireQueueSample> {
        let fire_structures = self.fire_structures.lock().unwrap();
        let sample_result = fire_structures.fq_sampler.get_latest_sample()?;

        // Convert to Python-friendly format
        let mut result = AHashMap::new();
        for (cortical_idx, area_data) in &sample_result.areas {
            result.insert(
                *cortical_idx,
                (
                    area_data.neuron_ids.clone(),
                    area_data.coordinates_x.clone(),
                    area_data.coordinates_y.clone(),
                    area_data.coordinates_z.clone(),
                    area_data.potentials.clone(),
                ),
            );
        }

        Some(result)
    }

    /// Force sample the Fire Queue (for burst loop, bypasses rate limiting)
    ///
    /// This is used by the burst loop to sample on every burst, regardless of the FQ sampler's
    /// configured rate limit. The rate limiting is meant for external consumers, not the burst loop itself.
    pub fn force_sample_fire_queue(&mut self) -> Option<FireQueueSample> {
        // FIXED: Use get_current_fire_queue() instead of accessing private fields
        Some(self.get_current_fire_queue())
    }

    /// Get current Fire Queue directly (bypasses FQ Sampler rate limiting)
    /// Used by FCL endpoint to get real-time firing data without sampling delays
    pub fn get_current_fire_queue(&self) -> FireQueueSample {
        let mut result = AHashMap::new();

        // Convert current Fire Queue to the same format as sample_fire_queue
        for (cortical_idx, neurons) in &self
            .fire_structures
            .lock()
            .unwrap()
            .current_fire_queue
            .neurons_by_area
        {
            let mut neuron_ids = Vec::with_capacity(neurons.len());
            let mut coords_x = Vec::with_capacity(neurons.len());
            let mut coords_y = Vec::with_capacity(neurons.len());
            let mut coords_z = Vec::with_capacity(neurons.len());
            let mut potentials = Vec::with_capacity(neurons.len());

            for neuron in neurons {
                neuron_ids.push(neuron.neuron_id.0);
                coords_x.push(neuron.x);
                coords_y.push(neuron.y);
                coords_z.push(neuron.z);
                potentials.push(neuron.membrane_potential);
            }

            result.insert(
                *cortical_idx,
                (neuron_ids, coords_x, coords_y, coords_z, potentials),
            );
        }

        result
    }

    /// Set FQ Sampler frequency (Hz)
    pub fn set_fq_sampler_frequency(&mut self, frequency_hz: f64) {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .set_sample_frequency(frequency_hz);
    }

    /// Get FQ Sampler frequency (Hz)
    pub fn get_fq_sampler_frequency(&self) -> f64 {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .get_sample_frequency()
    }

    /// Set visualization subscriber state
    pub fn set_visualization_subscribers(&mut self, has_subscribers: bool) {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .set_visualization_subscribers(has_subscribers);
    }

    /// Check if visualization subscribers are connected
    pub fn has_visualization_subscribers(&self) -> bool {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .has_visualization_subscribers()
    }

    /// Set motor subscriber state
    pub fn set_motor_subscribers(&mut self, has_subscribers: bool) {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .set_motor_subscribers(has_subscribers);
    }

    /// Check if motor subscribers are connected
    pub fn has_motor_subscribers(&self) -> bool {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .has_motor_subscribers()
    }

    /// Get total FQ Sampler samples taken
    pub fn get_fq_sampler_samples_taken(&self) -> u64 {
        self.fire_structures
            .lock()
            .unwrap()
            .fq_sampler
            .get_samples_taken()
    }
}

/// Incoming synapses grouped by target neuron:
/// `target -> [(source, weight, psp, synapse_type, edge_flags, modulation_group)]`.
pub type IncomingSynapsesByTarget =
    std::collections::HashMap<u32, Vec<(u32, f32, f32, u8, u8, u16)>>;

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_structures::genomic::cortical_area::CoreCorticalType;

    // ═══════════════════════════════════════════════════════════
    // Core NPU Creation & Initialization
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn incoming_synapses_detailed_batch_matches_per_neuron() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        let area = 3u32;
        npu.register_cortical_area(area, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let mut ids = Vec::new();
        for i in 0..4u32 {
            ids.push(
                npu.add_neuron(
                    1.0, 0.0, 0.25, 0.0, 0.0, 0, 0, 1.0, 1, 0, true, area, i, 0, 0,
                )
                .unwrap(),
            );
        }
        // Mixed edges: several targets, one target with none, varied weights.
        let edges = [
            (0usize, 1usize, 10u8),
            (2, 1, 20),
            (3, 1, 30),
            (1, 2, 40),
            (0, 2, 50),
            (2, 0, 60),
        ];
        for (s, t, w) in edges {
            npu.add_synapse(
                ids[s],
                ids[t],
                SynapticWeight(w as f32),
                SynapticPsp(w as f32),
                SynapseType::Excitatory,
                0,
                1,
            )
            .unwrap();
        }
        let targets: Vec<u32> = ids.iter().map(|n| n.0).collect();
        let batch = npu.get_incoming_synapses_detailed_batch(&targets);
        assert_eq!(batch.len(), targets.len());
        for &t in &targets {
            assert_eq!(batch[&t], npu.get_incoming_synapses_detailed(t));
        }
        assert_eq!(batch[&ids[1].0].len(), 3);
        assert!(batch[&ids[3].0].is_empty());
        assert!(npu.get_incoming_synapses_detailed_batch(&[]).is_empty());
    }

    #[test]
    fn sync_rate_modulated_leak_tracks_homeostatic_leak_area() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        let idx = 5u32;
        npu.sync_rate_modulated_leak_from_cortical_property(
            idx,
            &serde_json::json!({ "enabled": true }),
            0.1,
            vec![0, 1],
        );
        assert!(npu.has_rate_modulated_leak(idx));
        assert!(npu.is_homeostatic_leak_area(idx));

        npu.sync_rate_modulated_leak_from_cortical_property(
            idx,
            &serde_json::json!({ "enabled": false }),
            0.1,
            vec![0, 1],
        );
        assert!(!npu.has_rate_modulated_leak(idx));
        assert!(!npu.is_homeostatic_leak_area(idx));
    }

    #[test]
    fn neuron_state_columns_report_storage_and_rate_ema_only_when_registered() {
        use crate::neuron_state::NeuronStateField as F;
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        let area = 7u32;
        npu.register_cortical_area(area, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let a = npu
            .add_neuron(
                1.0, 0.0, 0.25, 0.0, 0.0, 0, 0, 1.0, 1, 0, true, area, 0, 0, 0,
            )
            .unwrap();
        let _b = npu
            .add_neuron(
                1.0, 0.0, 0.25, 0.0, 0.0, 0, 0, 1.0, 1, 0, true, area, 1, 0, 0,
            )
            .unwrap();
        let fields = [
            F::LeakCoefficient,
            F::Threshold,
            F::RateEma,
            F::RateTarget,
            F::HomeostatRegulated,
        ];

        let cols = npu.read_neuron_state_columns(area, &fields);
        assert_eq!(cols.count(), 2);
        assert_eq!(cols.fields.len(), 5);
        assert!(cols.fields[0].1.iter().all(|v| *v == Some(0.25)));
        assert!(cols.fields[1].1.iter().all(|v| *v == Some(1.0)));
        assert!(cols.fields[2].1.iter().all(|v| v.is_none()));
        assert!(cols.fields[3].1.iter().all(|v| v.is_none()));
        assert!(cols.fields[4].1.iter().all(|v| v.is_none()));

        npu.sync_rate_modulated_leak_from_cortical_property(
            area,
            &serde_json::json!({ "enabled": true, "target_firing_per_burst": 0.1 }),
            0.25,
            vec![a.0 as usize, (a.0 + 1) as usize],
        );
        let cols = npu.read_neuron_state_columns(area, &fields);
        assert!(cols.fields[2].1.iter().all(|v| *v == Some(0.0)));
        assert!(cols.fields[3].1.iter().all(|v| *v == Some(0.1)));
        assert!(cols.fields[4].1.iter().all(|v| *v == Some(1.0)));
        // An unrelated area reads empty.
        assert_eq!(npu.read_neuron_state_columns(99, &fields).count(), 0);
    }

    #[test]
    fn classifier_error_schedules_without_relocking_fire_structures() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        npu.set_classifier_error_watches(vec![ClassifierErrorWatch {
            error_area_idx: 9,
            correct_area_idx: None,
            answer_delay_bursts: 0,
            pairs: vec![ClassifierErrorPair {
                input_area_idx: 2,
                output_area_idx: 3,
            }],
            input_history: Default::default(),
        }]);
        let mut fire_queue = FireQueue::new();
        fire_queue.add_neuron(FiringNeuron {
            neuron_id: NeuronId(1),
            membrane_potential: 1.0,
            cortical_idx: 2,
            x: 1,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        let mut fire_structures = npu.fire_structures.lock().unwrap();
        npu.schedule_classifier_error_outputs(&fire_queue, 10, &mut fire_structures);
        assert_eq!(fire_structures.pending_replay_injections.len(), 1);
        let injection = &fire_structures.pending_replay_injections[0];
        assert_eq!(injection.target_burst, 11);
        assert_eq!(injection.twin_area_idx, 9);
        assert_eq!(injection.coords, vec![(0, 0, 0)]);
    }

    #[test]
    fn classifier_answer_is_graded_against_the_delayed_input() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        npu.set_classifier_error_watches(vec![ClassifierErrorWatch {
            error_area_idx: 9,
            correct_area_idx: Some(8),
            answer_delay_bursts: 2,
            pairs: vec![ClassifierErrorPair {
                input_area_idx: 2,
                output_area_idx: 3,
            }],
            input_history: Default::default(),
        }]);
        let firing = |area: u32, x: u32| FiringNeuron {
            neuron_id: NeuronId(area * 10 + x),
            membrane_potential: 1.0,
            cortical_idx: area,
            x,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        };
        let mut fired = Vec::new();
        for burst in 0..3u64 {
            let mut fire_queue = FireQueue::new();
            if burst == 0 {
                fire_queue.add_neuron(firing(2, 1));
            }
            if burst == 2 {
                fire_queue.add_neuron(firing(3, 1));
            }
            let mut fire_structures = npu.fire_structures.lock().unwrap();
            npu.schedule_classifier_error_outputs(&fire_queue, burst, &mut fire_structures);
            fired.extend(
                fire_structures
                    .pending_replay_injections
                    .drain(..)
                    .map(|injection| (injection.target_burst, injection.twin_area_idx)),
            );
        }
        assert_eq!(
            fired,
            vec![(3, 8)],
            "only the answer two bursts later is graded, as correct"
        );
    }

    #[test]
    fn classifier_without_correct_area_reports_only_errors() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                64, 64, 4,
            );
        npu.set_classifier_error_watches(vec![ClassifierErrorWatch {
            error_area_idx: 9,
            correct_area_idx: None,
            answer_delay_bursts: 0,
            pairs: vec![ClassifierErrorPair {
                input_area_idx: 2,
                output_area_idx: 3,
            }],
            input_history: Default::default(),
        }]);
        let neuron = |area: u32, x: u32| FiringNeuron {
            neuron_id: NeuronId(area * 10 + x),
            membrane_potential: 1.0,
            cortical_idx: area,
            x,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        };
        let mut answered = FireQueue::new();
        answered.add_neuron(neuron(2, 1));
        answered.add_neuron(neuron(3, 1));
        let mut wrong = FireQueue::new();
        wrong.add_neuron(neuron(2, 1));
        wrong.add_neuron(neuron(3, 0));
        let mut fire_structures = npu.fire_structures.lock().unwrap();
        npu.schedule_classifier_error_outputs(&answered, 1, &mut fire_structures);
        assert!(fire_structures.pending_replay_injections.is_empty());
        npu.schedule_classifier_error_outputs(&wrong, 2, &mut fire_structures);
        assert_eq!(fire_structures.pending_replay_injections.len(), 1);
        assert_eq!(
            fire_structures.pending_replay_injections[0].twin_area_idx,
            9
        );
    }

    #[test]
    fn test_npu_creation() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        assert_eq!(npu.get_neuron_count(), 0);
        assert_eq!(npu.get_synapse_count(), 0);
        assert_eq!(npu.get_burst_count(), 0);
    }

    #[test]
    fn test_npu_creation_with_zero_capacity() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                0, 0, 0,
            );
        assert_eq!(npu.get_neuron_count(), 0);
        assert_eq!(npu.get_synapse_count(), 0);
    }

    #[test]
    fn test_npu_creation_with_large_capacity() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1_000_000, 10_000_000, 100,
            );
        assert_eq!(npu.get_neuron_count(), 0);
    }

    #[test]
    fn test_reset_for_new_genome_clears_runtime_state() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                128, 128, 20,
            );

        npu.register_cortical_area(3, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(4, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let src = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                1,
                1.0,
                u16::MAX,
                0,
                true,
                3,
                0,
                0,
                0,
            )
            .unwrap();
        let dst = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                1,
                1.0,
                u16::MAX,
                0,
                true,
                4,
                0,
                0,
                0,
            )
            .unwrap();

        npu.add_synapse(
            src,
            dst,
            SynapticWeight(1.0),
            SynapticPsp(1.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.configure_fire_ledger_window(3, 4).unwrap();
        npu.configure_episodic_memory_fire_ledger_window(3, 4)
            .unwrap();
        npu.process_burst().unwrap();

        assert!(npu.get_neuron_count() > 0);
        assert!(npu.get_synapse_count() > 0);
        assert!(npu.get_burst_count() > 0);
        assert_eq!(npu.get_all_fire_ledger_configs(), vec![(3, 4)]);
        assert_eq!(
            npu.get_all_episodic_memory_fire_ledger_configs(),
            vec![(3, 4)]
        );
        assert!(npu
            .get_fire_ledger_dense_window_bitmaps(3, npu.get_burst_count(), 1)
            .is_ok());

        npu.reset_for_new_genome().unwrap();

        assert_eq!(npu.get_neuron_count(), 0);
        assert_eq!(npu.get_synapse_count(), 0);
        assert_eq!(npu.get_burst_count(), 0);
        assert!(npu.get_neurons_in_cortical_area(3).is_empty());
        assert!(npu.get_neurons_in_cortical_area(4).is_empty());
        assert!(npu.get_all_fire_ledger_configs().is_empty());
        assert!(npu.get_all_episodic_memory_fire_ledger_configs().is_empty());
        assert!(npu.get_fire_ledger_dense_window_bitmaps(3, 1, 1).is_err());
    }

    // ═══════════════════════════════════════════════════════════
    // Neuron Management
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_add_neurons() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        // Use area_id > 6 so register_cortical_area does not auto-create core neurons (0..=6).
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let id1 = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        let id2 = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                1,
                0,
                0,
            )
            .unwrap();

        assert_eq!(id1.0, 0);
        assert_eq!(id2.0, 1);
        assert_eq!(npu.get_neuron_count(), 2);
    }

    #[test]
    fn test_add_neuron_sequential_ids() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        for i in 0..10 {
            let id = npu
                .add_neuron(
                    1.0,
                    f32::MAX,
                    0.1,
                    0.0,
                    0.0,
                    0,
                    5,
                    1.0,
                    u16::MAX,
                    0,
                    true,
                    10,
                    i,
                    0,
                    0,
                )
                .unwrap();
            assert_eq!(id.0, i);
        }

        assert_eq!(npu.get_neuron_count(), 10);
    }

    #[test]
    fn test_overdue_replay_injections_are_dropped() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(3, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.configure_fire_ledger_window(3, 1).unwrap();

        let neuron = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                3,
                0,
                0,
                0,
            )
            .unwrap();

        {
            let mut fire_structures = npu.fire_structures.lock().unwrap();
            fire_structures
                .pending_replay_injections
                .push(ReplayInjection {
                    target_burst: 0,
                    twin_area_idx: 3,
                    coords: vec![(0, 0, 0)],
                    potentials: ReplayPotentialMode::ForceFire,
                });
        }

        let burst = npu.process_burst().unwrap().burst;
        let window = npu
            .get_fire_ledger_dense_window_bitmaps(3, burst, 1)
            .unwrap();
        assert!(
            window.is_empty() || window.iter().all(|(_, bm)| !bm.contains(neuron.0)),
            "Expected overdue replay injection to be dropped"
        );
    }

    #[test]
    fn test_valued_force_fire_records_exact_potential_past_threshold() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(3, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.configure_fire_ledger_window(3, 1).unwrap();
        npu.enable_fire_ledger_mp_archival(3).unwrap();

        // Threshold 100 and leak 0.5 would both distort a LIF injection of 0.7.
        let neuron = npu
            .add_neuron(
                100.0,
                f32::MAX,
                0.5,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                false,
                3,
                2,
                1,
                0,
            )
            .unwrap();
        let potential = 14.0 / 19.0;
        npu.schedule_valued_force_fire(1, 3, vec![(2, 1, 0)], vec![potential])
            .unwrap();

        let burst = npu.process_burst().unwrap();
        assert!(burst.fired_neurons.contains(&neuron));
        let window = npu
            .get_fire_ledger_dense_window_mp(3, burst.burst, 1)
            .unwrap();
        let recorded = window
            .last()
            .and_then(|(_, mps)| mps.get(&neuron.0).copied())
            .expect("valued force-fire must be archived with its potential");
        assert_eq!(recorded, potential);
    }

    #[test]
    fn test_valued_force_fire_rejects_mismatched_potentials() {
        let npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        assert!(npu
            .schedule_valued_force_fire(1, 3, vec![(0, 0, 0), (1, 0, 0)], vec![0.5])
            .is_err());
    }

    #[test]
    fn test_add_neuron_different_parameters() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // High threshold
        let _n1 = npu
            .add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();

        // High leak
        let _n2 = npu
            .add_neuron(1.0, 0.0, 0.9, 0.0, 0.0, 0, 0, 1.0, 0, 0, true, 10, 1, 0, 0)
            .unwrap();

        // Long refractory period
        let _n3 = npu
            .add_neuron(
                1.0, 0.0, 0.1, 0.0, 0.0, 0, 100, 1.0, 0, 0, true, 10, 2, 0, 0,
            )
            .unwrap();

        // Low excitability
        let _n4 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 0.1, 0, 0, true, 10, 3, 0, 0)
            .unwrap();

        assert_eq!(npu.get_neuron_count(), 4);
    }

    #[test]
    fn test_add_neuron_different_cortical_areas() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        // Use area_id > 6 to avoid implicit core neuron creation (0..=6).
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(11, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(12, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let _power = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 10, 0, 0, 0)
            .unwrap();
        let _area2 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 11, 0, 0, 0)
            .unwrap();
        let _area3 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 12, 0, 0, 0)
            .unwrap();

        assert_eq!(npu.get_neuron_count(), 3);
    }

    #[test]
    fn test_add_neuron_3d_coordinates() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let _n1 = npu
            .add_neuron(
                1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 10, 5, 10, 15,
            )
            .unwrap();

        assert_eq!(npu.get_neuron_count(), 1);
    }

    /// Lazy leak: a reader between inputs reports V decayed to the current burst and leaves
    /// storage (value and last-update burst) untouched.
    #[test]
    fn test_membrane_reader_catches_up_leak_without_mutating_state() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let nid = npu
            .add_neuron(
                1000.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                0,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        let idx = nid.0 as usize;

        npu.inject_sensory_with_potentials(&[(nid, 5.0)]);
        npu.process_burst().unwrap(); // burst 1 receives the input
        let input_burst = npu.get_burst_count();
        for _ in 0..3 {
            npu.process_burst().unwrap(); // idle bursts: neuron is not touched
        }
        let now = npu.get_burst_count();
        assert_eq!(now, input_burst + 3);

        let (raw_before, last_before) = {
            let ns = npu.neuron_storage.read().unwrap();
            (ns.membrane_potentials()[idx], ns.last_update_bursts()[idx])
        };
        assert_eq!(
            last_before, input_burst,
            "idle bursts must not touch the neuron"
        );

        let read = npu
            .get_neuron_property_by_index(idx, "membrane_potential")
            .unwrap();
        let expected = 5.0_f32 * 0.9_f32.powi(3);
        assert!(
            (read - expected).abs() < 1e-5,
            "read {read} expected {expected}"
        );
        let state_mp = npu.get_neuron_state(nid).unwrap().3;
        assert!(
            (state_mp - expected).abs() < 1e-5,
            "get_neuron_state {state_mp}"
        );

        let ns = npu.neuron_storage.read().unwrap();
        assert_eq!(
            ns.membrane_potentials()[idx],
            raw_before,
            "reader mutated V"
        );
        assert_eq!(
            ns.last_update_bursts()[idx],
            last_before,
            "reader mutated t_last"
        );
        eprintln!(
            "reader: stored V={} (t_last={}), V read at burst {}={:.6}",
            raw_before, last_before, now, read
        );
    }

    /// Save/load: export stores V caught up to the saved burst; import sets t_last to that burst.
    #[cfg(feature = "connectome-io")]
    #[test]
    fn test_connectome_roundtrip_keeps_caught_up_membrane() {
        type TestNpu = RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>;
        let mut npu = TestNpu::new_cpu_only(100, 1000, 10);
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let nid = npu
            .add_neuron(
                1000.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                0,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        npu.inject_sensory_with_potentials(&[(nid, 5.0)]);
        for _ in 0..4 {
            npu.process_burst().unwrap();
        }
        let saved_burst = npu.get_burst_count();
        let expected = 5.0_f32 * 0.9_f32.powi(3);

        let snapshot = npu.export_connectome();
        assert_eq!(snapshot.burst_count, saved_burst);
        assert!((snapshot.neurons.membrane_potentials[0] - expected).abs() < 1e-5);

        let mut restored = TestNpu::new_cpu_only(100, 1000, 10);
        restored.apply_connectome_snapshot(&snapshot).unwrap();
        let idx = nid.0 as usize;
        assert_eq!(restored.get_burst_count(), saved_burst);
        {
            let ns = restored.neuron_storage.read().unwrap();
            assert_eq!(ns.last_update_bursts()[idx], saved_burst);
        }
        let read = restored
            .get_neuron_property_by_index(idx, "membrane_potential")
            .unwrap();
        assert!(
            (read - expected).abs() < 1e-5,
            "restored V {read} expected {expected}"
        );
    }

    /// Option B: Phase 1 sparse MP clear (mp_charge_accumulation=false) must not wipe membrane while
    /// refractory_countdown > 0 — otherwise sub-threshold state looks "diluted" across bursts.
    #[test]
    fn test_phase1_sparse_mp_reset_skips_neurons_in_refractory() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let nid = npu
            .add_neuron(
                100.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                u16::MAX,
                0,
                false, // mp_charge_accumulation: Phase 1 normally clears carry-over next burst
                10,
                0,
                0,
                0,
            )
            .unwrap();

        npu.inject_sensory_with_potentials(&[(nid, 5.0)]);
        npu.process_burst().unwrap();

        let mp_after_b1 = {
            let ns = npu.neuron_storage.read().unwrap();
            ns.membrane_potentials()[nid.0 as usize].to_f32()
        };
        assert!(
            (mp_after_b1 - 5.0).abs() < 0.02,
            "sub-threshold MP should reflect injected candidate (~5), got {}",
            mp_after_b1
        );

        {
            let mut ns = npu.neuron_storage.write().unwrap();
            ns.refractory_countdowns_mut()[nid.0 as usize] = 3;
        }

        npu.process_burst().unwrap();

        let mp_after_b2 = {
            let ns = npu.neuron_storage.read().unwrap();
            ns.membrane_potentials()[nid.0 as usize].to_f32()
        };
        assert!(
            (mp_after_b2 - mp_after_b1).abs() < 0.02,
            "MP must not be cleared at Phase 1 while refractory (got {} vs {})",
            mp_after_b2,
            mp_after_b1
        );
    }

    // ═══════════════════════════════════════════════════════════
    // Synapse Management
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_add_synapses() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();

        npu.add_synapse(
            n1,
            n2,
            SynapticWeight(128.0),
            SynapticPsp(255.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();

        assert_eq!(npu.get_synapse_count(), 1);
    }

    #[test]
    fn test_add_multiple_synapses() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();
        let n3 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 2, 0, 0)
            .unwrap();

        npu.add_synapse(
            n1,
            n2,
            SynapticWeight(128.0),
            SynapticPsp(255.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.add_synapse(
            n1,
            n3,
            SynapticWeight(64.0),
            SynapticPsp(128.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.add_synapse(
            n2,
            n3,
            SynapticWeight(32.0),
            SynapticPsp(64.0),
            SynapseType::Inhibitory,
            0,
            1,
        )
        .unwrap();

        assert_eq!(npu.get_synapse_count(), 3);
    }

    #[test]
    fn test_add_inhibitory_synapse() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();

        npu.add_synapse(
            n1,
            n2,
            SynapticWeight(128.0),
            SynapticPsp(255.0),
            SynapseType::Inhibitory,
            0,
            1,
        )
        .unwrap();

        assert_eq!(npu.get_synapse_count(), 1);
    }

    #[test]
    fn test_synapse_removal() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();

        npu.add_synapse(
            n1,
            n2,
            SynapticWeight(128.0),
            SynapticPsp(255.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        assert_eq!(npu.get_synapse_count(), 1);

        assert!(npu.remove_synapse(n1, n2));
        assert_eq!(npu.get_synapse_count(), 0);
    }

    #[test]
    fn test_remove_nonexistent_synapse() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();

        assert!(!npu.remove_synapse(n1, n2));
    }

    #[test]
    fn test_delete_neuron_invalidates_incoming_and_outgoing_synapses() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let source = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let deleted = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();
        let target = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 2, 0, 0)
            .unwrap();

        for (from, to) in [(source, deleted), (deleted, target), (source, target)] {
            npu.add_synapse(
                from,
                to,
                SynapticWeight(128.0),
                SynapticPsp(255.0),
                SynapseType::Excitatory,
                0,
                1,
            )
            .unwrap();
        }
        assert_eq!(npu.get_synapse_count(), 3);

        assert!(npu.delete_neuron(deleted.0));
        assert!(!npu.is_neuron_valid(deleted.0));
        assert_eq!(npu.get_synapse_count(), 1);
        assert!(npu.remove_synapse(source, target));
        assert_eq!(npu.get_synapse_count(), 0);
    }

    #[test]
    fn test_delete_neurons_clears_touched_synapses_in_one_pass() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let keep_a = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let drop_a = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();
        let drop_b = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 2, 0, 0)
            .unwrap();
        let keep_b = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 3, 0, 0)
            .unwrap();

        for (from, to) in [
            (keep_a, drop_a),
            (drop_a, drop_b),
            (drop_b, keep_b),
            (keep_a, keep_b),
        ] {
            npu.add_synapse(
                from,
                to,
                SynapticWeight(128.0),
                SynapticPsp(255.0),
                SynapseType::Excitatory,
                0,
                1,
            )
            .unwrap();
        }
        assert_eq!(npu.get_synapse_count(), 4);

        let deleted = npu.delete_neurons(&[drop_a.0, drop_b.0, 10_000]);
        assert_eq!(deleted, 2);
        assert!(!npu.is_neuron_valid(drop_a.0));
        assert!(!npu.is_neuron_valid(drop_b.0));
        assert!(npu.is_neuron_valid(keep_a.0));
        assert!(npu.is_neuron_valid(keep_b.0));
        assert_eq!(npu.get_synapse_count(), 1);
        assert!(npu.remove_synapse(keep_a, keep_b));
        assert_eq!(npu.get_synapse_count(), 0);
    }

    #[test]
    fn test_remove_synapses_between_batch_sets() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let src_a = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let src_b = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let src_keep = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();

        let dst_a = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();
        let dst_b = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();
        let dst_keep = npu
            .add_neuron(1.0, 0.0, 0.1, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 1, 0, 0)
            .unwrap();

        // 4 candidate synapses should be removed (2x2 cross-product).
        for (s, t) in [
            (src_a, dst_a),
            (src_a, dst_b),
            (src_b, dst_a),
            (src_b, dst_b),
        ] {
            npu.add_synapse(
                s,
                t,
                SynapticWeight(128.0),
                SynapticPsp(255.0),
                SynapseType::Excitatory,
                0,
                1,
            )
            .unwrap();
        }

        // These should remain after batch removal.
        for (s, t) in [(src_keep, dst_a), (src_a, dst_keep), (src_keep, dst_keep)] {
            npu.add_synapse(
                s,
                t,
                SynapticWeight(128.0),
                SynapticPsp(255.0),
                SynapseType::Excitatory,
                0,
                1,
            )
            .unwrap();
        }

        let removed = npu.remove_synapses_between(vec![src_a, src_b], vec![dst_a, dst_b]);
        assert_eq!(removed, 4);
        assert_eq!(npu.get_synapse_count(), 3);
    }

    // ═══════════════════════════════════════════════════════════
    // Burst Processing & Power Injection
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_burst_processing() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 20,
            );
        // Register core areas in order so the deterministic core neurons land at IDs 0/1/2.
        npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        // Ensure power injection exceeds threshold (>= vs > comparisons can differ by backend/encoding).
        npu.set_power_amount(2.0);

        // Process burst with power injection
        let result = npu.process_burst().unwrap();

        assert_eq!(result.burst, 1);
        assert_eq!(result.power_injections, 1);
        assert_eq!(result.neuron_count, 1);
    }

    #[test]
    fn test_burst_counter_increments() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        for i in 1..=10 {
            let result = npu.process_burst().unwrap();
            assert_eq!(result.burst, i as u64);
            assert_eq!(npu.get_burst_count(), i as u64);
        }
    }

    #[test]
    fn test_power_injection_auto_discovery() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        // Register core areas in order so neuron ID 1 is the deterministic power neuron.
        npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // Add 5 power neurons (cortical_area=1)
        for i in 0..5 {
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                1,
                i,
                0,
                0,
            )
            .unwrap();
        }

        // Add 5 regular neurons (cortical_area=2)
        for i in 0..5 {
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                2,
                i,
                0,
                0,
            )
            .unwrap();
        }

        let result = npu.process_burst().unwrap();

        // Power injection is an O(1) deterministic injection into neuron ID 1 (the core _power neuron).
        assert_eq!(result.power_injections, 1);
    }

    #[test]
    fn test_set_power_amount() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        // Set high power amount
        npu.set_power_amount(10.0);

        // Should fire immediately (10.0 > 5.0 threshold)
        let result = npu.process_burst().unwrap();
        assert_eq!(result.neuron_count, 1);
    }

    #[test]
    fn test_mp_charge_accumulation_false_respects_threshold() {
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};

        // REGRESSION TEST: Verify that neurons with mp_charge_accumulation=false
        // do NOT fire when PSP < threshold, even if they had residual potential
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );

        // Use non-core area IDs to avoid implicit core neuron creation (0..=2).
        npu.register_cortical_area(3, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(4, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // Area A: 1x1x1 with threshold 1.0, mp_acc=false
        let neuron_a = npu
            .add_neuron(
                1.0,      // threshold
                f32::MAX, // threshold_limit (MAX = no limit, SIMD-friendly encoding)
                0.0,      // leak_coefficient (no leak)
                0.0,      // constant leak
                0.0,      // resting_potential
                0,        // neuron_type
                0,        // refractory_period (fire every burst)
                1.0,      // excitability (always fire)
                0,        // consecutive_fire_limit (unlimited)
                0,        // snooze_period
                false,    // mp_charge_accumulation=FALSE (reset each burst)
                3,        // cortical_area
                0,
                0,
                0,
            )
            .unwrap();

        // Area B: 1x1x1 with threshold 1.1, mp_acc=false
        let neuron_b = npu
            .add_neuron(
                1.1,      // threshold (HIGHER than PSP)
                f32::MAX, // threshold_limit (MAX = no limit, SIMD-friendly encoding)
                0.0,      // leak_coefficient (no leak)
                0.0,      // constant leak
                0.0,      // resting_potential
                0,        // neuron_type
                0,        // refractory_period
                1.0,      // excitability (always fire if threshold met)
                0,        // consecutive_fire_limit
                0,        // snooze_period
                false,    // mp_charge_accumulation=FALSE (reset each burst)
                4,        // cortical_area
                0,
                0,
                0,
            )
            .unwrap();

        // Connect A → B with PSP=1.0
        // CRITICAL: Using weight=1, PSP=1 → PSP = 1×1 = 1.0
        npu.add_synapse(
            neuron_a,
            neuron_b,
            SynapticWeight(1.0),     // weight = 1
            SynapticPsp(1.0),        // PSP = 1 → PSP = 1×1 = 1.0
            SynapseType::Excitatory, // synapse_type (excitatory)
            0,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();

        // Burst 1: Inject neuron_a manually to make it fire
        // NOTE: Synaptic propagation is applied on burst t+1 (Phase 1 uses previous burst's fire queue).
        npu.inject_sensory_with_potentials(&[(neuron_a, 1.5)]);
        let result1 = npu.process_burst().unwrap();

        println!("Burst 1 Results:");
        println!("  - Fired neurons: {:?}", result1.fired_neurons);
        println!("  - Synaptic injections: {}", result1.synaptic_injections);
        println!("  - Neurons processed: {}", result1.neurons_processed);

        // Neuron A should fire (1.5 > 1.0 threshold)
        assert!(
            result1.fired_neurons.contains(&neuron_a),
            "Neuron A should fire with 1.5 input"
        );

        // Burst 1 should NOT include synaptic propagation yet (previous fire queue was empty).
        assert_eq!(
            result1.synaptic_injections, 0,
            "No synaptic propagation should occur on the first burst"
        );

        // Burst 2: Fire neuron A again.
        // This burst should receive synaptic input to neuron B from burst 1.
        npu.inject_sensory_with_potentials(&[(neuron_a, 1.5)]);
        let result2 = npu.process_burst().unwrap();

        println!("Burst 2: Fired neurons: {:?}", result2.fired_neurons);

        // Check if synaptic propagation happened (from burst 1 → burst 2).
        assert!(
            result2.synaptic_injections > 0,
            "Synapse from A to B should have propagated on burst 2 (t+1)"
        );

        // Neuron A should fire again
        assert!(result2.fired_neurons.contains(&neuron_a));

        // Neuron B should NOT fire (PSP=1.0 < 1.1 threshold) on burst 2
        assert!(
            !result2.fired_neurons.contains(&neuron_b),
            "BUG: Neuron B fired with PSP=1.0 but threshold=1.1! mp_charge_accumulation=false not respected"
        );

        // Verify membrane potentials after burst 2
        {
            let neuron_storage = npu.neuron_storage.read().unwrap();
            let mp_a = neuron_storage.membrane_potentials()[neuron_a.0 as usize].to_f32();
            let mp_b = neuron_storage.membrane_potentials()[neuron_b.0 as usize].to_f32();

            // Neuron A fired, so it should be reset to 0
            assert_eq!(
                mp_a, 0.0,
                "Neuron A should have 0 membrane potential after firing"
            );

            // Neuron B should have received ~1.0 PSP on burst 2 (from burst 1 firing of A)
            println!(
                "Neuron B membrane potential after burst 2: {} (expected: 1.0 from PSP)",
                mp_b
            );
            assert!(
                (mp_b - 1.0).abs() < 0.01,
                "Neuron B should have ~1.0 potential from PSP"
            );
        } // Drop the read lock here

        // Burst 3: Fire neuron A again (B receives another PSP from burst 2).
        npu.inject_sensory_with_potentials(&[(neuron_a, 1.5)]);
        let result3 = npu.process_burst().unwrap();

        // Neuron A should fire again
        assert!(result3.fired_neurons.contains(&neuron_a));

        // Neuron B should STILL NOT fire (mp_charge_accumulation=false should prevent carry-over)
        assert!(
            !result3.fired_neurons.contains(&neuron_b),
            "BUG: Neuron B fired on burst 3! Membrane potential not reset despite mp_charge_accumulation=false"
        );
    }

    #[test]
    fn test_reset_membrane_potentials_for_cortical_area_and_clear_when_accum_turned_off() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(11, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let n_area5 = npu
            .add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        let n_area6 = npu
            .add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                11,
                0,
                0,
                0,
            )
            .unwrap();

        npu.inject_sensory_with_potentials(&[(n_area5, 5.0)]);
        npu.process_burst().unwrap();

        {
            let ns = npu.neuron_storage.read().unwrap();
            assert!(
                ns.membrane_potentials()[n_area5.0 as usize].to_f32() > 0.0,
                "expected sub-threshold MP on area-5 neuron"
            );
        }

        assert_eq!(npu.reset_membrane_potentials_for_cortical_area(10), 1);
        {
            let ns = npu.neuron_storage.read().unwrap();
            assert_eq!(ns.membrane_potentials()[n_area5.0 as usize].to_f32(), 0.0);
            assert_eq!(ns.membrane_potentials()[n_area6.0 as usize].to_f32(), 0.0);
        }

        npu.inject_sensory_with_potentials(&[(n_area5, 3.0)]);
        npu.process_burst().unwrap();
        {
            let ns = npu.neuron_storage.read().unwrap();
            assert!(
                ns.membrane_potentials()[n_area5.0 as usize].to_f32() > 0.0,
                "MP should build again before accum off"
            );
        }

        assert_eq!(
            npu.update_cortical_area_mp_charge_accumulation(10, false),
            1
        );
        {
            let ns = npu.neuron_storage.read().unwrap();
            assert_eq!(ns.membrane_potentials()[n_area5.0 as usize].to_f32(), 0.0);
            assert!(!ns.mp_charge_accumulation()[n_area5.0 as usize]);
        }
    }

    #[test]
    fn test_reset_mapping_synapse_weights_only_touches_named_mapping() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(5, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(6, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(7, CoreCorticalType::Power.to_cortical_id().as_base_64());
        let mk = |npu: &mut RustNPU<_, f32, _>, area: u32| {
            npu.add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                area,
                0,
                0,
                0,
            )
            .unwrap()
        };
        let srcs = [mk(&mut npu, 5), mk(&mut npu, 5)];
        let others = [mk(&mut npu, 7), mk(&mut npu, 7)];
        let dsts = [mk(&mut npu, 6), mk(&mut npu, 6)];
        let initial = 25.0f32;
        // Mapping 5 -> 6: 4 synapses; mapping 7 -> 6: 4 synapses (same dst area).
        for s in srcs.iter().chain(others.iter()) {
            for d in dsts.iter() {
                npu.add_synapse(
                    *s,
                    *d,
                    SynapticWeight(initial),
                    SynapticPsp(1.0),
                    SynapseType::Excitatory,
                    0,
                    1,
                )
                .unwrap();
            }
        }
        let n = npu.synapse_count();
        assert_eq!(n, 8);
        // Learn: change every weight and leave eligibility traces behind.
        for i in 0..n {
            npu.synapse_storage.write().unwrap().weights_mut()[i] = 3.0 + i as f32;
            assert!(npu.set_synapse_eligibility_trace(i, 0.75));
        }

        // (1) Reset 5 -> 6 only.
        let reset = npu.reset_mapping_synapse_weights(5, 6, initial);
        assert_eq!(reset, 4);
        {
            let ss = npu.synapse_storage.read().unwrap();
            for i in 0..n {
                let from_src = srcs.iter().any(|s| s.0 == ss.source_neurons()[i]);
                if from_src {
                    assert_eq!(ss.weights()[i], initial);
                    assert_eq!(ss.eligibility_traces()[i], 0.0);
                } else {
                    assert_eq!(ss.weights()[i], 3.0 + i as f32, "other mapping untouched");
                    assert_eq!(ss.eligibility_traces()[i], 0.75);
                }
            }
        }
        // (2) The second mapping into the same destination is reset by its own call.
        assert_eq!(npu.reset_mapping_synapse_weights(7, 6, initial), 4);
        {
            let ss = npu.synapse_storage.read().unwrap();
            for i in 0..n {
                assert_eq!(ss.weights()[i], initial);
                assert_eq!(ss.eligibility_traces()[i], 0.0);
            }
        }
        // Unrelated pair resets nothing.
        assert_eq!(npu.reset_mapping_synapse_weights(6, 5, initial), 0);
    }

    #[test]
    fn test_reset_cortical_area_runtime_state_clears_mp_and_fcl() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(5, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let n_id = npu
            .add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                5,
                0,
                0,
                0,
            )
            .unwrap();
        npu.inject_sensory_with_potentials(&[(n_id, 5.0)]);
        npu.process_burst().unwrap();
        {
            let ns = npu.neuron_storage.read().unwrap();
            assert!(ns.membrane_potentials()[n_id.0 as usize].to_f32() > 0.0);
        }
        npu.inject_sensory_batch(&[n_id], 1.0);
        {
            let mut fs = npu.fire_structures.lock().unwrap();
            fs.last_fcl_snapshot.push((n_id, 99.0));
        }
        let reset_count = npu.reset_cortical_area_runtime_state(5);
        assert!(
            reset_count >= 1,
            "expected at least source neuron to be reset"
        );
        assert!(
            !npu.get_last_fcl_snapshot()
                .iter()
                .any(|(n, _)| n.0 == n_id.0),
            "reset must strip last_fcl_snapshot rows so FCL APIs do not show stale MPs"
        );
        {
            let ns = npu.neuron_storage.read().unwrap();
            assert_eq!(ns.membrane_potentials()[n_id.0 as usize].to_f32(), 0.0);
            assert_eq!(ns.refractory_countdowns()[n_id.0 as usize], 0);
            assert_eq!(ns.consecutive_fire_counts()[n_id.0 as usize], 0);
        }
        let fs = npu.fire_structures.lock().unwrap();
        assert!(fs.fire_candidate_list.get(n_id).is_none());
    }

    #[test]
    fn test_clear_memory_area_activation_records_drops_history_and_mappings() {
        use crate::fire_structures::{FireQueue, FiringNeuron, FIRE_KIND_STDP_ELIGIBLE};
        use feagi_npu_neural::types::NeuronId;
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let memory_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let other_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();
        npu.register_cortical_area(20, memory_id.as_base_64());
        npu.register_cortical_area(21, other_id.as_base_64());
        npu.configure_fire_ledger_window(20, 4).unwrap();
        npu.configure_fire_ledger_window(21, 4).unwrap();
        npu.configure_episodic_memory_fire_ledger_window(20, 4)
            .unwrap();

        let memory_neuron = 50_000_000u32;
        let other_memory_neuron = 50_000_001u32;
        npu.register_dynamic_neuron_mapping(memory_neuron, memory_id);
        npu.register_dynamic_neuron_mapping(other_memory_neuron, other_id);
        npu.inject_memory_neuron_to_fcl(memory_neuron, 20, 1.5);

        {
            let mut fs = npu.fire_structures.lock().unwrap();
            let mut queue = FireQueue::new();
            queue.add_neuron(FiringNeuron {
                neuron_id: NeuronId(memory_neuron),
                membrane_potential: 1.5,
                cortical_idx: 20,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: FIRE_KIND_STDP_ELIGIBLE,
            });
            queue.add_neuron(FiringNeuron {
                neuron_id: NeuronId(other_memory_neuron),
                membrane_potential: 1.5,
                cortical_idx: 21,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: FIRE_KIND_STDP_ELIGIBLE,
            });
            fs.fire_ledger.archive_burst(1, &queue).unwrap();
            fs.episodic_memory_fire_ledger
                .archive_burst(1, &queue)
                .unwrap();
            fs.current_fire_queue.add_neuron(FiringNeuron {
                neuron_id: NeuronId(memory_neuron),
                membrane_potential: 1.5,
                cortical_idx: 20,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: FIRE_KIND_STDP_ELIGIBLE,
            });
        }

        npu.clear_memory_area_activation_records(20, &[memory_neuron]);
        assert_eq!(npu.forget_dynamic_memory_neuron_mappings(20), 1);

        let cleared = npu.get_fire_ledger_dense_window_bitmaps(20, 1, 1).unwrap();
        assert!(cleared[0].1.is_empty());
        let kept = npu.get_fire_ledger_dense_window_bitmaps(21, 1, 1).unwrap();
        assert!(kept[0].1.contains(other_memory_neuron));
        let episodic = npu
            .get_episodic_memory_fire_ledger_dense_window_bitmaps(20, 1, 1)
            .unwrap();
        assert!(episodic[0].1.is_empty());
        assert!(npu.dynamic_memory_neuron_ids_in_area(20).is_empty());
        assert_eq!(
            npu.dynamic_memory_neuron_ids_in_area(21),
            vec![other_memory_neuron]
        );
        let fs = npu.fire_structures.lock().unwrap();
        assert!(fs.pending_memory_injections.is_empty());
        assert!(fs.current_fire_queue.get_area_neurons(20).is_none());
    }

    #[test]
    fn per_area_synapse_counts_include_memory_neuron_synapses() {
        use feagi_npu_neural::types::NeuronId;
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let dense_area = CorticalID::try_from_bytes(b"mdns0001").unwrap();
        let memory_area = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        npu.register_cortical_area(10, dense_area.as_base_64());
        npu.register_cortical_area(20, memory_area.as_base_64());
        let dense_a = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        let dense_b = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                10,
                1,
                0,
                0,
            )
            .unwrap();
        let mem_a = 50_000_000u32;
        let mem_b = 50_000_001u32;
        npu.register_dynamic_neuron_mapping(mem_a, memory_area);
        npu.register_dynamic_neuron_mapping(mem_b, memory_area);

        // dense->dense, dense->memory, memory->dense, memory->memory
        for (src, dst) in [
            (dense_a.0, dense_b.0),
            (dense_a.0, mem_a),
            (mem_a, dense_b.0),
            (mem_a, mem_b),
        ] {
            npu.add_synapse(
                NeuronId(src),
                NeuronId(dst),
                SynapticWeight(1.0),
                SynapticPsp(1.0),
                SynapseType::Excitatory,
                SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                1,
            )
            .unwrap();
        }

        let total = npu.get_synapse_count();
        assert_eq!(total, 4);
        assert_eq!(npu.get_cortical_area_synapse_counts(10), (2, 2));
        assert_eq!(npu.get_cortical_area_synapse_counts(20), (2, 2));
        // Every synapse has exactly one source area and one target area, so the per-area
        // sums must equal the global count.
        let (inc, out): (usize, usize) = [10u32, 20]
            .iter()
            .map(|&idx| npu.get_cortical_area_synapse_counts(idx))
            .fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
        assert_eq!(inc, total);
        assert_eq!(out, total);
    }

    #[test]
    fn all_area_synapse_counts_match_per_area_counts() {
        use feagi_npu_neural::types::NeuronId;
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let area_a = CorticalID::try_from_bytes(b"mdns0001").unwrap();
        let area_b = CorticalID::try_from_bytes(b"mdns0002").unwrap();
        let area_m = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        let area_empty = CorticalID::try_from_bytes(b"mdns0003").unwrap();
        npu.register_cortical_area(10, area_a.as_base_64());
        npu.register_cortical_area(11, area_b.as_base_64());
        npu.register_cortical_area(20, area_m.as_base_64());
        npu.register_cortical_area(30, area_empty.as_base_64());
        let add = |npu: &mut RustNPU<_, f32, _>, area: u32, x: u32| {
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                area,
                x,
                0,
                0,
            )
            .unwrap()
        };
        let a0 = add(&mut npu, 10, 0);
        let a1 = add(&mut npu, 10, 1);
        let b0 = add(&mut npu, 11, 0);
        let b1 = add(&mut npu, 11, 1);
        let mem = 50_000_000u32;
        npu.register_dynamic_neuron_mapping(mem, area_m);
        // Memory neuron whose mapping is never registered: counts for no area.
        let orphan_mem = 50_000_005u32;

        let edges = [
            (a0.0, a1.0), // inside A
            (a0.0, b0.0), // A -> B
            (a1.0, b0.0), // A -> B
            (b0.0, a0.0), // B -> A
            (b1.0, b1.0), // self loop in B
            (a0.0, mem),  // A -> memory
            (mem, b1.0),  // memory -> B
            (mem, mem),   // inside memory
            (orphan_mem, a0.0),
            (b0.0, b1.0), // removed below: invalid
        ];
        for (src, dst) in edges {
            npu.add_synapse(
                NeuronId(src),
                NeuronId(dst),
                SynapticWeight(1.0),
                SynapticPsp(1.0),
                SynapseType::Excitatory,
                SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                1,
            )
            .unwrap();
        }
        assert!(npu.remove_synapse(b0, b1));

        let all = npu.get_all_cortical_area_synapse_counts();
        assert_eq!(all.len(), 4);
        for idx in [10u32, 11, 20, 30] {
            assert_eq!(
                all[&idx],
                npu.get_cortical_area_synapse_counts(idx),
                "area {idx}"
            );
        }
        assert_eq!(all[&10], (3, 4));
        assert_eq!(all[&11], (4, 2));
        assert_eq!(all[&20], (2, 2));
        assert_eq!(all[&30], (0, 0));
    }

    #[test]
    fn genome_synapse_count_excludes_cross_boundary_and_memory_synapses() {
        use feagi_npu_neural::types::NeuronId;
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let area_a = CorticalID::try_from_bytes(b"cnta0001").unwrap();
        let area_b = CorticalID::try_from_bytes(b"cntb0001").unwrap();
        let area_c = CorticalID::try_from_bytes(b"cntc0001").unwrap();
        let area_m = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        npu.register_cortical_area(10, area_a.as_base_64());
        npu.register_cortical_area(20, area_b.as_base_64());
        npu.register_cortical_area(30, area_c.as_base_64());
        npu.register_cortical_area(40, area_m.as_base_64());
        let mut add = |area: u32, x: u32| {
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                area,
                x,
                0,
                0,
            )
            .unwrap()
            .0
        };
        let (a0, a1) = (add(10, 0), add(10, 1));
        let (b0, b1) = (add(20, 0), add(20, 1));
        let c0 = add(30, 0);
        let mem_a = 50_000_000u32;
        let mem_b = 50_000_001u32;
        npu.register_dynamic_neuron_mapping(mem_a, area_m);
        npu.register_dynamic_neuron_mapping(mem_b, area_m);

        // Expressed inside {A, B}: a0->a1 (internal to A), a0->b0, a1->b1, b0->b1 (internal to B).
        // Crossing out of {A, B}: b0->c0, c0->a0. Touching memory: a0->mem_a, mem_a->b0, mem_a->mem_b.
        for (src, dst) in [
            (a0, a1),
            (a0, b0),
            (a1, b1),
            (b0, b1),
            (b0, c0),
            (c0, a0),
            (a0, mem_a),
            (mem_a, b0),
            (mem_a, mem_b),
        ] {
            npu.add_synapse(
                NeuronId(src),
                NeuronId(dst),
                SynapticWeight(1.0),
                SynapticPsp(1.0),
                SynapseType::Excitatory,
                SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                1,
            )
            .unwrap();
        }
        assert_eq!(npu.get_synapse_count(), 9);
        assert_eq!(npu.count_genome_synapses_within_areas(&[10, 20]), 4);
        // Whole brain (memory area listed too): the two cross synapses now count, memory still not.
        assert_eq!(npu.count_genome_synapses_within_areas(&[10, 20, 30, 40]), 6);
        assert_eq!(npu.count_genome_synapses_within_areas(&[10]), 1);
        assert_eq!(npu.count_genome_synapses_within_areas(&[]), 0);
        // A duplicated index in the set does not double count.
        assert_eq!(npu.count_genome_synapses_within_areas(&[10, 10, 20]), 4);
    }

    #[test]
    fn rename_cortical_areas_rekeys_name_map_neuron_map_and_flags() {
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let a = CorticalID::try_from_bytes(b"cren0001").unwrap();
        let b = CorticalID::try_from_bytes(b"cren0002").unwrap();
        let free = CorticalID::try_from_bytes(b"cren0003").unwrap();
        npu.register_cortical_area(20, a.as_base_64());
        npu.register_cortical_area(21, b.as_base_64());
        npu.register_dynamic_neuron_mapping(50_000_000, a);
        npu.register_dynamic_neuron_mapping(50_000_001, b);
        npu.set_postsynaptic_current_flag(a, 0.25);
        npu.set_mp_driven_psp_flag(b, true);

        // A new id taken by an area that is not renamed is refused and changes nothing.
        assert!(npu.rename_cortical_areas(&[(a, b)]).is_err());
        assert_eq!(npu.get_cortical_area_name(20), Some(a.as_base_64()));

        // Swap: both entries follow their area.
        npu.rename_cortical_areas(&[(a, b), (b, a)]).unwrap();
        assert_eq!(npu.get_cortical_area_name(20), Some(b.as_base_64()));
        assert_eq!(npu.get_cortical_area_name(21), Some(a.as_base_64()));
        assert_eq!(npu.get_cortical_area_id(&b.as_base_64()), Some(20));
        {
            let engine = npu.propagation_engine.read().unwrap();
            assert_eq!(engine.neuron_to_area[&NeuronId(50_000_000)], b);
            assert_eq!(engine.neuron_to_area[&NeuronId(50_000_001)], a);
            assert_eq!(engine.area_postsynaptic_current.get(&b), Some(&0.25));
            assert_eq!(engine.area_mp_driven_psp.get(&a), Some(&true));
            assert!(!engine.area_postsynaptic_current.contains_key(&a));
        }

        // Move to a free id, then back with the inverse.
        npu.rename_cortical_areas(&[(b, free)]).unwrap();
        assert_eq!(npu.get_cortical_area_id(&free.as_base_64()), Some(20));
        assert_eq!(npu.get_cortical_area_id(&b.as_base_64()), None);
        npu.rename_cortical_areas(&[(free, b)]).unwrap();
        assert_eq!(npu.get_cortical_area_id(&b.as_base_64()), Some(20));
    }

    #[test]
    fn remove_memory_neuron_runtime_state_is_per_neuron() {
        use feagi_npu_neural::types::NeuronId;
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};
        use feagi_structures::genomic::cortical_area::CorticalID;

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 8,
            );
        let area = CorticalID::try_from_bytes(b"mmem0001").unwrap();
        npu.register_cortical_area(20, area.as_base_64());
        let evicted = 50_000_000u32;
        let kept = 50_000_001u32;
        npu.register_dynamic_neuron_mapping(evicted, area);
        npu.register_dynamic_neuron_mapping(kept, area);
        for (src, dst) in [(1u32, evicted), (evicted, 2), (1, kept), (kept, 2)] {
            npu.add_synapse(
                NeuronId(src),
                NeuronId(dst),
                SynapticWeight(1.0),
                SynapticPsp(1.0),
                SynapseType::Excitatory,
                SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
                1,
            )
            .unwrap();
        }
        npu.register_memory_replay_frames(evicted, Vec::new());
        npu.register_memory_replay_frames(kept, Vec::new());

        let removed = npu.remove_memory_neuron_runtime_state(&[(20, evicted)]);
        assert_eq!(
            removed, 2,
            "incoming and outgoing synapses of the evicted id"
        );
        assert_eq!(npu.dynamic_memory_neuron_ids_in_area(20), vec![kept]);
        assert!(npu.get_memory_replay_frames(evicted).is_none());
        assert!(npu.get_memory_replay_frames(kept).is_some());
        let synapses = npu.synapse_storage.read().unwrap();
        let valid = (0..synapses.count())
            .filter(|&i| synapses.valid_mask()[i])
            .count();
        assert_eq!(valid, 2, "the other memory neuron's synapses survive");
    }

    #[test]
    fn test_reset_cortical_area_runtime_state_clears_delayed_synaptic_schedule() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(5, CoreCorticalType::Death.to_cortical_id().as_base_64());
        let n_id = npu
            .add_neuron(
                10.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                5,
                0,
                0,
                0,
            )
            .unwrap();
        {
            let mut fs = npu.fire_structures.lock().unwrap();
            fs.synaptic_arrival_schedule
                .fcl_by_arrival_burst
                .entry(10_000)
                .or_default()
                .add_candidate(n_id, 3.0);
        }
        let reset_count = npu.reset_cortical_area_runtime_state(5);
        assert!(
            reset_count >= 1,
            "expected at least source neuron to be reset"
        );
        let fs = npu.fire_structures.lock().unwrap();
        assert!(
            fs.synaptic_arrival_schedule
                .fcl_by_arrival_burst
                .values()
                .all(|fcl| fcl.get(n_id).is_none()),
            "delayed FCL arrivals targeting reset neurons must be scrubbed"
        );
    }

    #[test]
    fn test_reset_cortical_area_runtime_state_restores_psp_after_degeneration() {
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        let src_id = CoreCorticalType::Death.to_cortical_id();
        let dst_id = CoreCorticalType::Power.to_cortical_id();
        npu.register_cortical_area(5, src_id.as_base_64());
        npu.register_cortical_area(6, dst_id.as_base_64());

        let source = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                5,
                0,
                0,
                0,
            )
            .unwrap();
        let target = npu
            .add_neuron(
                0.8,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                6,
                0,
                0,
                0,
            )
            .unwrap();

        npu.add_synapse(
            source,
            target,
            SynapticWeight(1.0),
            SynapticPsp(1.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();
        npu.set_postsynaptic_current_flag(src_id, 1.0);
        npu.set_degeneration_flag(src_id, 0.6);

        // Fire once; target fires on next burst with PSP=1.0. Then PSP decays to 0.4.
        npu.inject_sensory_with_potentials(&[(source, 2.0)]);
        let burst1 = npu.process_burst().unwrap();
        assert!(burst1.fired_neurons.contains(&source));
        let burst2 = npu.process_burst().unwrap();
        assert!(burst2.fired_neurons.contains(&target));

        // Reset source area runtime state; this must revive outgoing PSP to configured baseline.
        let reset_count = npu.reset_cortical_area_runtime_state(5);
        assert!(
            reset_count >= 1,
            "expected at least source neuron to be reset"
        );

        // Fire again; target should fire again, proving PSP was restored to 1.0.
        npu.inject_sensory_with_potentials(&[(source, 2.0)]);
        let burst3 = npu.process_burst().unwrap();
        assert!(burst3.fired_neurons.contains(&source));
        let burst4 = npu.process_burst().unwrap();
        assert!(
            burst4.fired_neurons.contains(&target),
            "reset must restore outgoing PSP for source area despite prior degeneration"
        );
    }

    #[test]
    fn test_mp_driven_psp_uses_firing_time_membrane_potential() {
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};

        // REGRESSION TEST:
        // mp_driven_psp must use the firing-time MP captured in FireQueue, NOT neuron_storage MP
        // (neuron_storage MP is reset to 0 after firing).
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );

        // Avoid core areas (0..=2) so the test doesn't rely on implicit deterministic core neurons.
        let cortical_id = CoreCorticalType::Death.to_cortical_id();
        npu.register_cortical_area(3, cortical_id.as_base_64());
        npu.register_cortical_area(4, cortical_id.as_base_64());

        // Source neuron in cortical_area=3 (will be the mp_driven_psp source area).
        let neuron_src = npu
            .add_neuron(
                1.0,      // threshold
                f32::MAX, // threshold_limit (MAX = no limit, SIMD-friendly encoding)
                0.0,      // leak_coefficient
                0.0,      // constant leak
                0.0,      // resting_potential
                0,        // neuron_type
                0,        // refractory_period
                1.0,      // excitability
                0,        // consecutive_fire_limit
                0,        // snooze_period
                true,     // mp_charge_accumulation
                3,        // cortical_area
                0,
                0,
                0,
            )
            .unwrap();

        // Target neuron in cortical_area=4. Threshold=100 so it will fire only if it receives
        // a PSP roughly >= 100 from mp_driven_psp propagation.
        let neuron_dst = npu
            .add_neuron(
                100.0,    // threshold
                f32::MAX, // threshold_limit (MAX = no limit, SIMD-friendly encoding)
                0.0,      // leak_coefficient
                0.0,      // constant leak
                0.0,      // resting_potential
                0,        // neuron_type
                0,        // refractory_period
                1.0,      // excitability
                0,        // consecutive_fire_limit
                0,        // snooze_period
                true,     // mp_charge_accumulation
                4,        // cortical_area
                0,
                0,
                0,
            )
            .unwrap();

        // Connect src → dst. With mp_driven_psp enabled, the synapse PSP is ignored
        // and replaced by the source neuron's MP (converted to u8).
        npu.add_synapse(
            neuron_src,
            neuron_dst,
            SynapticWeight(1.0),
            SynapticPsp(1.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();

        // Enable mp_driven_psp on the source cortical ID.
        let mut flags = ahash::AHashMap::new();
        flags.insert(cortical_id, true);
        npu.set_mp_driven_psp_flags(flags);

        // Burst 1: force src to fire with MP=128.0 (captured in FireQueue before reset).
        // IMPORTANT: Use staged sensory injection so it survives Phase-1 FCL clear.
        npu.inject_sensory_with_potentials(&[(neuron_src, 128.0)]);
        let result1 = npu.process_burst().unwrap();
        assert!(
            result1.fired_neurons.contains(&neuron_src),
            "Source neuron should fire with injected MP=128.0"
        );

        // Burst 2: no injection. Propagation should use the firing-time MP from burst 1 and
        // stimulate dst enough to cross its threshold.
        let result2 = npu.process_burst().unwrap();
        assert!(
            result2.synaptic_injections > 0,
            "Expected synaptic propagation on burst 2"
        );
        assert!(
            result2.fired_neurons.contains(&neuron_dst),
            "Target neuron should fire when mp_driven_psp uses src firing-time MP"
        );
    }

    #[test]
    fn test_degeneration_reduces_source_psp_across_fires() {
        use feagi_npu_neural::{SynapseType, SynapticPsp, SynapticWeight};

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        let src_id = CoreCorticalType::Death.to_cortical_id();
        let dst_id = CoreCorticalType::Power.to_cortical_id();
        npu.register_cortical_area(10, src_id.as_base_64());
        npu.register_cortical_area(11, dst_id.as_base_64());

        let source = npu
            .add_neuron(
                1.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();
        let target = npu
            .add_neuron(
                0.8,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                11,
                0,
                0,
                0,
            )
            .unwrap();

        npu.add_synapse(
            source,
            target,
            SynapticWeight(1.0),
            SynapticPsp(1.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();
        npu.set_degeneration_flag(src_id, 0.6);

        // Fire #1 from source.
        npu.inject_sensory_with_potentials(&[(source, 2.0)]);
        let burst1 = npu.process_burst().unwrap();
        assert!(burst1.fired_neurons.contains(&source));

        // Burst 2 uses PSP=1.0 contribution (decay applies after fire), so target fires.
        let burst2 = npu.process_burst().unwrap();
        assert!(burst2.fired_neurons.contains(&target));

        // Fire #2 from source.
        npu.inject_sensory_with_potentials(&[(source, 2.0)]);
        let burst3 = npu.process_burst().unwrap();
        assert!(burst3.fired_neurons.contains(&source));

        // Burst 4 uses decayed PSP=0.4 (1.0 - 0.6), below threshold 0.8.
        let burst4 = npu.process_burst().unwrap();
        assert!(
            !burst4.fired_neurons.contains(&target),
            "Target should not fire after source PSP decays below threshold"
        );
    }

    #[test]
    fn test_empty_burst_no_power() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // Core power neuron is auto-created when registering area 1.
        npu.add_neuron(
            1.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            5,
            1.0,
            u16::MAX,
            0,
            true,
            2,
            0,
            0,
            0,
        )
        .unwrap();

        let result = npu.process_burst().unwrap();

        assert_eq!(result.power_injections, 1);
    }

    #[test]
    fn test_power_injection_zero_to_n_transition() {
        // Test the startup race condition: burst loop starts before genome load
        // This simulates what happens in production when burst engine starts before embryogenesis

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        // Register core areas in order so neuron ID 1 is the deterministic power neuron.
        npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.set_power_amount(0.5);

        // Burst 1: Core power neuron exists immediately (deterministic neuron ID 1)
        let result1 = npu.process_burst().unwrap();
        assert_eq!(
            result1.power_injections, 1,
            "Core power neuron should be injected deterministically"
        );

        // Simulate genome load: Add power neurons
        for i in 0..10 {
            npu.add_neuron(
                0.5,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                5,
                1.0,
                u16::MAX,
                0,
                true,
                1,
                i,
                0,
                0,
            )
            .unwrap();
        }

        // Burst 2: Additional power neurons do not change the deterministic injection count.
        let result2 = npu.process_burst().unwrap();
        assert_eq!(
            result2.power_injections, 1,
            "Power injection should remain deterministic (neuron ID 1)"
        );

        // Burst 3: Should still inject power neurons consistently
        let result3 = npu.process_burst().unwrap();
        assert_eq!(
            result3.power_injections, 1,
            "Power injection should remain deterministic (neuron ID 1)"
        );
    }

    // ═══════════════════════════════════════════════════════════
    // Sensory Input Injection
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_inject_sensory_input() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let neuron = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, 0, 0, 0)
            .unwrap();

        npu.inject_sensory_with_potentials(&[(neuron, 0.5)]);

        // Sensory input is staged until next burst
        let _result = npu.process_burst().unwrap();
    }

    #[test]
    fn test_inject_multiple_sensory_inputs() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, 0, 0, 0)
            .unwrap();
        let n2 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, 1, 0, 0)
            .unwrap();
        let n3 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, 2, 0, 0)
            .unwrap();

        npu.inject_sensory_with_potentials(&[(n1, 0.5), (n2, 0.3), (n3, 0.8)]);

        let _result = npu.process_burst().unwrap();
    }

    #[test]
    fn test_sensory_accumulation_on_same_neuron() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let neuron = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, 0, 0, 0)
            .unwrap();

        npu.inject_sensory_with_potentials(&[(neuron, 0.3)]);
        npu.inject_sensory_with_potentials(&[(neuron, 0.3)]);
        npu.inject_sensory_with_potentials(&[(neuron, 0.3)]);

        let _result = npu.process_burst().unwrap();
        // Should accumulate 0.9 potential
    }

    // ═══════════════════════════════════════════════════════════
    // Fire Ledger Tests
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_fire_ledger_recording() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.configure_fire_ledger_window(1, 10).unwrap();

        let _neuron = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();

        // Process burst
        npu.process_burst().unwrap();

        // Check fire ledger (dense, tracked)
        let window = npu.get_fire_ledger_dense_window_bitmaps(1, 1, 1).unwrap();
        assert_eq!(window.len(), 1);
    }

    #[test]
    fn test_fire_ledger_window_configuration() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        npu.configure_fire_ledger_window(1, 50).unwrap();

        let window_size = npu.get_fire_ledger_window_size(1).unwrap();
        assert_eq!(window_size, 50);
    }

    // ═══════════════════════════════════════════════════════════
    // FQ Sampler Tests
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_fq_sampler_rate_limiting() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        npu.add_neuron(
            1.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            5,
            1.0,
            u16::MAX,
            0,
            true,
            1,
            0,
            0,
            0,
        )
        .unwrap();

        npu.set_visualization_subscribers(true);

        npu.process_burst().unwrap();

        // Should be able to sample
        let _sample = npu.sample_fire_queue();
        // Rate limiting may prevent sampling
    }

    #[test]
    fn test_fq_sampler_motor_subscribers() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        assert!(!npu.has_motor_subscribers());

        npu.set_motor_subscribers(true);
        assert!(npu.has_motor_subscribers());

        npu.set_motor_subscribers(false);
        assert!(!npu.has_motor_subscribers());
    }

    #[test]
    fn test_fq_sampler_viz_subscribers() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        assert!(!npu.has_visualization_subscribers());

        npu.set_visualization_subscribers(true);
        assert!(npu.has_visualization_subscribers());

        npu.set_visualization_subscribers(false);
        assert!(!npu.has_visualization_subscribers());
    }

    #[test]
    fn test_get_latest_fire_queue_sample() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        npu.add_neuron(
            1.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            5,
            1.0,
            u16::MAX,
            0,
            true,
            1,
            0,
            0,
            0,
        )
        .unwrap();

        // Before any burst
        assert!(npu.get_latest_fire_queue_sample().is_none());

        npu.process_burst().unwrap();

        // After burst, may have sample
        let _sample = npu.get_latest_fire_queue_sample();
    }

    // ═══════════════════════════════════════════════════════════
    // Area Name Mapping
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_register_cortical_area_name() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        // Names are registered successfully
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn apply_connectome_snapshot_maps_neurons_using_saved_area_indexes() {
        use feagi_npu_neural::types::connectome::{
            ConnectomeMetadata, ConnectomeSnapshot, SerializableNeuronArray,
            SerializableSynapseArray,
        };

        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                32, 32, 8,
            );
        npu.register_cortical_area(3, CoreCorticalType::Death.to_cortical_id().as_base_64());

        let area_name = CoreCorticalType::Death.to_cortical_id().as_base_64();
        let mut cortical_area_names = ahash::AHashMap::new();
        cortical_area_names.insert(25, area_name.clone());

        let mut neurons = SerializableNeuronArray::new(1);
        neurons.count = 1;
        neurons.capacity = 1;
        neurons.cortical_areas[0] = 25;
        neurons.valid_mask[0] = true;
        neurons.thresholds[0] = 1.0;
        neurons.excitabilities[0] = 1.0;

        let snapshot = ConnectomeSnapshot {
            version: 1,
            neurons,
            synapses: SerializableSynapseArray::default(),
            cortical_area_names,
            burst_count: 4,
            power_amount: 1.0,
            fire_ledger_window: 8,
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

        npu.apply_connectome_snapshot(&snapshot)
            .expect("apply snapshot");
        assert_eq!(
            npu.get_cortical_area_name(25).as_deref(),
            Some(area_name.as_str())
        );
        let mapped = npu
            .propagation_engine
            .read()
            .unwrap()
            .neuron_to_area
            .get(&NeuronId(0))
            .cloned();
        assert_eq!(mapped.map(|id| id.as_base_64()), Some(area_name));
        assert_eq!(npu.get_burst_count(), 4);
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn apply_connectome_snapshot_restores_outgoing_synapses_for_queries() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                32, 32, 8,
            );
        let area_name = CoreCorticalType::Death.to_cortical_id().as_base_64();
        npu.register_cortical_area(1, area_name);

        let src = npu
            .add_neuron(
                1.0,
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
                1,
                0,
                0,
                0,
            )
            .unwrap();
        let dst = npu
            .add_neuron(
                1.0,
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
                1,
                1,
                0,
                0,
            )
            .unwrap();
        npu.add_synapse(
            src,
            dst,
            SynapticWeight(1.0),
            SynapticPsp(1.0),
            SynapseType::Excitatory,
            0,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();
        assert_eq!(npu.get_outgoing_synapses(src.0).len(), 1);

        let snapshot = npu.export_connectome();
        npu.apply_connectome_snapshot(&snapshot)
            .expect("apply snapshot");
        assert_eq!(
            npu.get_outgoing_synapses(src.0).len(),
            1,
            "imported synapses must be visible to outgoing queries"
        );
        assert_eq!(npu.get_incoming_synapses(dst.0).len(), 1);
    }

    #[cfg(feature = "connectome-io")]
    #[test]
    fn apply_connectome_snapshot_clears_replay_frames_until_restored() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                32, 32, 8,
            );
        let ltm_id = 50_000_001;
        let stm_id = 50_000_002;
        npu.register_memory_replay_frames(
            ltm_id,
            vec![MemoryReplayFrame {
                offset: 0,
                upstream_area_idx: 3,
                coords: vec![(1, 0, 0)],
                membrane_potentials: Some(vec![0.8]),
            }],
        );
        npu.register_memory_replay_frames(
            stm_id,
            vec![MemoryReplayFrame {
                offset: 1,
                upstream_area_idx: 3,
                coords: vec![(2, 0, 0)],
                membrane_potentials: None,
            }],
        );
        npu.register_memory_twin_mapping(10, 3, 11, 1.5);

        let exported = npu.export_memory_replay_frames();
        assert_eq!(exported.len(), 2);

        let snapshot = npu.export_connectome();
        npu.apply_connectome_snapshot(&snapshot)
            .expect("apply snapshot");
        assert!(npu.get_memory_replay_frames(ltm_id).is_none());
        assert!(npu.get_memory_twin_mapping(10, 3).is_none());

        let ltm_frames: Vec<(u32, Vec<MemoryReplayFrame>)> = exported
            .into_iter()
            .filter(|(neuron_id, _)| *neuron_id == ltm_id)
            .collect();
        npu.restore_memory_replay_frames(&ltm_frames);
        let restored = npu.get_memory_replay_frames(ltm_id).expect("LTM frames");
        assert_eq!(restored[0].coords, vec![(1, 0, 0)]);
        assert_eq!(restored[0].membrane_potentials.as_deref(), Some(&[0.8][..]));
        assert!(npu.get_memory_replay_frames(stm_id).is_none());
    }

    // ═══════════════════════════════════════════════════════════
    // Edge Cases & Error Handling
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_add_synapse_to_nonexistent_neuron() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let n1 = npu
            .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 1, 0, 0, 0)
            .unwrap();
        let nonexistent = NeuronId(999);

        // Note: add_synapse does NOT validate neuron existence for performance
        // Synapses to nonexistent neurons are silently ignored during propagation
        let result = npu.add_synapse(
            n1,
            nonexistent,
            SynapticWeight(128.0),
            SynapticPsp(255.0),
            SynapseType::Excitatory,
            0,
            1,
        );

        assert!(result.is_ok()); // No validation for performance
        assert_eq!(npu.get_synapse_count(), 1);
    }

    #[test]
    fn test_burst_with_empty_npu() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

        let result = npu.process_burst().unwrap();

        assert_eq!(result.burst, 1);
        assert_eq!(result.neuron_count, 1);
        assert_eq!(result.power_injections, 1);
    }

    #[test]
    fn test_large_sensory_batch() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                1000, 10000, 10,
            );
        npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
        npu.register_cortical_area(2, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // Add 100 neurons
        let mut neurons = Vec::new();
        for i in 0..100 {
            let neuron = npu
                .add_neuron(1.0, 0.0, 0.0, 0.0, 0.0, 0, 5, 1.0, 0, 0, true, 2, i, 0, 0)
                .unwrap();
            neurons.push((neuron, 0.5));
        }

        npu.inject_sensory_with_potentials(&neurons);

        let _result = npu.process_burst().unwrap();
    }

    #[test]
    fn test_update_threshold_limit_zero_means_unlimited() {
        let mut npu =
            <RustNPU<feagi_npu_runtime::StdRuntime, f32, crate::backend::CPUBackend>>::new_cpu_only(
                100, 1000, 10,
            );

        // Use area_id > 6 to avoid implicit core neuron creation (0..=6).
        npu.register_cortical_area(10, CoreCorticalType::Death.to_cortical_id().as_base_64());

        // Add a neuron with a bounded threshold limit first (so the update actually changes it).
        let neuron_id = npu
            .add_neuron(
                1.0,
                10.0,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                u16::MAX,
                0,
                true,
                10,
                0,
                0,
                0,
            )
            .unwrap();

        // Live-update: 0.0 must be encoded as "no upper bound".
        let updated = npu.update_cortical_area_threshold_limit(10, 0.0);
        assert_eq!(updated, 1);

        // Verify internal encoding.
        let neuron_storage = npu.neuron_storage.read().unwrap();
        let limit = neuron_storage.threshold_limits()[neuron_id.0 as usize].to_f32();
        assert_eq!(limit, f32::MAX);
    }
}

// ═══════════════════════════════════════════════════════════
// Type Aliases for Convenience
// ═══════════════════════════════════════════════════════════
//
// Type aliases removed - use RustNPU::new_std_cpu() constructor instead
// The full generic signature is complex:
// RustNPU<R: Runtime, T: NeuralValue, B: ComputeBackend<T, R::NeuronStorage<T>, R::SynapseStorage>>
//
// Example usage:
//   let npu = RustNPU::new_std_cpu(capacity, syn_capacity, burst_size);  // Returns RustNPU with all generics
//
// INT8 NPU - use RustNPU::new_std_cpu_int8() if we add that constructor
// Future: pub type RustNPUF16 = RustNPU<f16>;

// ═══════════════════════════════════════════════════════════
// Runtime Type Dispatch
// ═══════════════════════════════════════════════════════════

// Dynamic NPU that can hold either F32 or INT8 precision at runtime
//
// This enum enables runtime dispatch based on genome's quantization_precision.
// The system parses the genome, determines the precision, and creates the
// appropriate variant. All operations are then dispatched via pattern matching.
//
// # Architecture
// - **Compile-time generics**: Both RustNPU<f32> and RustNPU<INT8Value> are
//   monomorphized at compile time for maximum performance
// - **Zero-cost abstraction**: No vtables or dynamic dispatch overhead
// - **Type safety**: Impossible to mix precisions accidentally
//
// # Example
// ```rust,ignore
// let precision = parse_genome_precision(&genome)?;
// let npu = match precision {
//     Precision::FP32 => DynamicNPU::F32(RustNPU::<f32>::new(...)?),
//     Precision::INT8 => DynamicNPU::INT8(RustNPU::<INT8Value>::new(...)?),
//     _ => return Err("Unsupported precision"),
// };
// ```
// TODO: DynamicNPU and dispatch macros removed
// With new generic signature, use concrete type aliases instead:
//   type F32NPU = RustNPU<StdRuntime, f32, CPUBackend>;
//   type INT8NPU = RustNPU<StdRuntime, INT8Value, CPUBackend>;

/* COMMENTED OUT - DynamicNPU removed for generic architecture
macro_rules! dispatch {
//     // Immutable method
//     ($self:expr, $method:ident($($arg:expr),*)) => {
//         match $self {
//             DynamicNPU::F32(npu) => npu.$method($($arg),*),
//             DynamicNPU::INT8(npu) => npu.$method($($arg),*),
//         }
//     };
// }
//
// // Macros and impl removed with DynamicNPU
// macro_rules! dispatch_mut {
//     ($self:expr, $method:ident($($arg:expr),*)) => {
//         match $self {
//             DynamicNPU::F32(npu) => npu.$method($($arg),*),
//             DynamicNPU::INT8(npu) => npu.$method($($arg),*),
//         }
//     };
// }
//
// impl DynamicNPU {
//     /// Get the precision type as a string (for logging/debugging)
//     pub fn precision_name(&self) -> &'static str {
//         match self {
//             DynamicNPU::F32(_) => "FP32",
//             DynamicNPU::INT8(_) => "INT8",
//         }
//     }
//
//     /// Get direct access to F32 NPU (panics if not F32)
//     pub fn as_f32(&self) -> &RustNPU<f32> {
//         match self {
//             DynamicNPU::F32(npu) => npu,
//             _ => panic!("NPU is not F32 variant"),
//         }
//     }
//
//     /// Get direct mutable access to F32 NPU (panics if not F32)
//     pub fn as_f32_mut(&mut self) -> &mut RustNPU<f32> {
//         match self {
//             DynamicNPU::F32(npu) => npu,
//             _ => panic!("NPU is not F32 variant"),
//         }
//     }
//
//     /// Get direct access to INT8 NPU (panics if not INT8)
//     pub fn as_int8(&self) -> &RustNPU<INT8Value> {
//         match self {
//             DynamicNPU::INT8(npu) => npu,
//             _ => panic!("NPU is not INT8 variant"),
//         }
//     }
//
//     /// Get direct mutable access to INT8 NPU (panics if not INT8)
//     pub fn as_int8_mut(&mut self) -> &mut RustNPU<INT8Value> {
//         match self {
//             DynamicNPU::INT8(npu) => npu,
//             _ => panic!("NPU is not INT8 variant"),
//         }
//     }
//
//     // ========================================
//     // Core NPU Operations (Dispatched)
//     // ========================================
//
//     /// Get current neuron count
//     pub fn neuron_count(&self) -> usize {
//         match self {
//             DynamicNPU::F32(npu) => npu.neuron_storage.read().unwrap().count,
//             DynamicNPU::INT8(npu) => npu.neuron_storage.read().unwrap().count,
//         }
//     }
//
//     /// Get neuron capacity (MAXIMUM allocated capacity)
//     pub fn get_neuron_capacity(&self) -> usize {
//         match self {
//             DynamicNPU::F32(npu) => npu.neuron_storage.read().unwrap().capacity,
//             DynamicNPU::INT8(npu) => npu.neuron_storage.read().unwrap().capacity,
//         }
//     }
//
//     /// Get current synapse count
//     pub fn synapse_count(&self) -> usize {
//         match self {
//             DynamicNPU::F32(npu) => npu.synapse_storage.read().unwrap().count,
//             DynamicNPU::INT8(npu) => npu.synapse_storage.read().unwrap().count,
//         }
//     }
//
//     /// Get synapse capacity (MAXIMUM allocated capacity)
//     pub fn get_synapse_capacity(&self) -> usize {
//         match self {
//             DynamicNPU::F32(npu) => npu.synapse_storage.read().unwrap().capacity,
//             DynamicNPU::INT8(npu) => npu.synapse_storage.read().unwrap().capacity,
//         }
//     }
//
//     /// Get burst count
//     pub fn get_burst_count(&self) -> u64 {
//         dispatch!(self, get_burst_count())
//     }
//
//     /// Set power amount
//     pub fn set_power_amount(&self, amount: f32) {
//         dispatch!(self, set_power_amount(amount))
//     }
//
//     /// Get power amount
//     pub fn get_power_amount(&self) -> f32 {
//         dispatch!(self, get_power_amount())
//     }
//
//     /// Process burst
//     pub fn process_burst(&self) -> Result<BurstResult> {
//         dispatch!(self, process_burst())
//     }
//
//     /// Inject sensory batch
//     pub fn inject_sensory_batch(&mut self, neuron_ids: &[NeuronId], potential: f32) {
//         dispatch!(self, inject_sensory_batch(neuron_ids, potential))
//     }
//
//     /// Inject sensory with individual potentials
//     pub fn inject_sensory_with_potentials(&mut self, neurons: &[(NeuronId, f32)]) {
//         dispatch!(self, inject_sensory_with_potentials(neurons))
//     }
//
//     /// Register cortical area
//     pub fn register_cortical_area(&mut self, area_id: u32, cortical_name: String) {
//         dispatch!(self, register_cortical_area(area_id, cortical_name))
//     }
//
//     /// Get cortical area name
//     pub fn get_cortical_area_name(&self, area_id: u32) -> Option<String> {
//         dispatch!(self, get_cortical_area_name(area_id))
//     }
//
//     /// Check if genome is loaded
//     pub fn is_genome_loaded(&self) -> bool {
//         dispatch!(self, is_genome_loaded())
//     }
//
//     /// Get all cortical areas
//     pub fn get_all_cortical_areas(&self) -> Vec<(u32, String)> {
//         dispatch!(self, get_all_cortical_areas())
//     }
//
//     /// Get registered cortical area count
//     pub fn get_registered_cortical_area_count(&self) -> usize {
//         dispatch!(self, get_registered_cortical_area_count())
//     }
//
//     /// Rebuild indexes (synapses, etc.)
//     pub fn rebuild_indexes(&mut self) {
//         dispatch!(self, rebuild_indexes())
//     }
//
//     /// Get FCL clone
//     pub fn get_fcl_clone(&self) -> FireCandidateList {
//         dispatch!(self, get_fcl_clone())
//     }
//
//     /// Get last FCL snapshot
//     pub fn get_last_fcl_snapshot(&self) -> Vec<(NeuronId, f32)> {
//         dispatch!(self, get_last_fcl_snapshot())
//     }
//
//     /// Sample fire queue (for visualization)
//     pub fn sample_fire_queue(&mut self) -> Option<ahash::AHashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>> {
//         dispatch_mut!(self, sample_fire_queue())
//     }
//
//     /// Get batch neuron IDs from coordinates (for sensory injection)
//     pub fn batch_get_neuron_ids_from_coordinates(
//         &self,
//         area: u32,
//         coords: &[(u32, u32, u32)],
//     ) -> Vec<NeuronId> {
//         dispatch!(self, batch_get_neuron_ids_from_coordinates(area, coords))
//     }
//
//     /// Get all fire ledger configs
//     pub fn get_all_fire_ledger_configs(&self) -> Vec<(u32, usize)> {
//         dispatch!(self, get_all_fire_ledger_configs())
//     }
//
//     /// Configure fire ledger window
//     pub fn configure_fire_ledger_window(&mut self, cortical_idx: u32, window_size: usize) {
//         dispatch_mut!(self, configure_fire_ledger_window(cortical_idx, window_size))
//     }
//
//     /// Force sample fire queue (bypasses sampling logic)
//     pub fn force_sample_fire_queue(&mut self) -> Option<ahash::AHashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>> {
//         dispatch_mut!(self, force_sample_fire_queue())
//     }
//
//     /// Update cortical area threshold (returns count of neurons updated)
//     pub fn update_cortical_area_threshold(&mut self, cortical_idx: u32, threshold: f32) -> usize {
//         dispatch_mut!(self, update_cortical_area_threshold(cortical_idx, threshold))
//     }
//
//     /// Update cortical area refractory period (returns count of neurons updated)
//     pub fn update_cortical_area_refractory_period(&mut self, cortical_idx: u32, period: u16) -> usize {
//         dispatch_mut!(self, update_cortical_area_refractory_period(cortical_idx, period))
//     }
//
//     /// Update cortical area leak coefficient (returns count of neurons updated)
//     pub fn update_cortical_area_leak(&mut self, cortical_idx: u32, leak: f32) -> usize {
//         dispatch_mut!(self, update_cortical_area_leak(cortical_idx, leak))
//     }
//
//     /// Update cortical area consecutive fire limit (returns count of neurons updated)
//     pub fn update_cortical_area_consecutive_fire_limit(&mut self, cortical_idx: u32, limit: u16) -> usize {
//         dispatch_mut!(self, update_cortical_area_consecutive_fire_limit(cortical_idx, limit))
//     }
//
//     /// Update cortical area snooze period (returns count of neurons updated)
//     pub fn update_cortical_area_snooze_period(&mut self, cortical_idx: u32, snooze: u16) -> usize {
//         dispatch_mut!(self, update_cortical_area_snooze_period(cortical_idx, snooze))
//     }
//
//     /// Update cortical area excitability (returns count of neurons updated)
//     pub fn update_cortical_area_excitability(&mut self, cortical_idx: u32, excitability: f32) -> usize {
//         dispatch_mut!(self, update_cortical_area_excitability(cortical_idx, excitability))
//     }
//
//     /// Update cortical area MP charge accumulation (returns count of neurons updated)
//     pub fn update_cortical_area_mp_charge_accumulation(&mut self, cortical_idx: u32, accumulation: bool) -> usize {
//         dispatch_mut!(self, update_cortical_area_mp_charge_accumulation(cortical_idx, accumulation))
//     }
//
//     /// Rebuild synapse index
//     pub fn rebuild_synapse_index(&mut self) {
//         dispatch_mut!(self, rebuild_synapse_index())
//     }
//
//     /// Create cortical area neurons (3D grid with defaults)
//     pub fn create_cortical_area_neurons(
//         &mut self,
//         cortical_idx: u32,
//         width: u32,
//         height: u32,
//         depth: u32,
//         neurons_per_voxel: u32,
//         default_threshold: f32,
//         default_leak_coefficient: f32,
//         default_resting_potential: f32,
//         default_neuron_type: i32,
//         default_refractory_period: u16,
//         default_excitability: f32,
//         default_consecutive_fire_limit: u16,
//         default_snooze_period: u16,
//         default_mp_charge_accumulation: bool,
//     ) -> Result<u32> {
//         dispatch_mut!(self, create_cortical_area_neurons(
//             cortical_idx, width, height, depth, neurons_per_voxel,
//             default_threshold, default_leak_coefficient, default_resting_potential,
//             default_neuron_type, default_refractory_period, default_excitability,
//             default_consecutive_fire_limit, default_snooze_period, default_mp_charge_accumulation
//         ))
//     }
//
//     /// Add single neuron (accepts f32, converts internally)
//     pub fn add_neuron(
//         &mut self,
//         threshold: f32,
//         leak_coefficient: f32,
//         resting_potential: f32,
//         neuron_type: i32,
//         refractory_period: u16,
//         excitability: f32,
//         consecutive_fire_limit: u16,
//         snooze_period: u16,
//         mp_charge_accumulation: bool,
//         cortical_area: u32,
//         x: u32,
//         y: u32,
//         z: u32,
//     ) -> Result<NeuronId> {
//         match self {
//             DynamicNPU::F32(npu) => npu.add_neuron(//                 <f32 as feagi_types::NeuralValue>::from_f32(threshold),
//                 leak_coefficient,
//                 <f32 as feagi_types::NeuralValue>::from_f32(resting_potential),
//                 neuron_type,
//                 refractory_period,
//                 excitability,
//                 consecutive_fire_limit,
//                 snooze_period,
//                 mp_charge_accumulation,
//                 cortical_area,
//                 x, y, z,
//             ),
//             DynamicNPU::INT8(npu) => npu.add_neuron(//                 <feagi_types::INT8Value as feagi_types::NeuralValue>::from_f32(threshold),
//                 leak_coefficient,
//                 <feagi_types::INT8Value as feagi_types::NeuralValue>::from_f32(resting_potential),
//                 neuron_type,
//                 refractory_period,
//                 excitability,
//                 consecutive_fire_limit,
//                 snooze_period,
//                 mp_charge_accumulation,
//                 cortical_area,
//                 x, y, z,
//             ),
//         }
//     }
//
//     /// Delete neuron
//     pub fn delete_neuron(&mut self, neuron_id: u32) -> bool {
//         dispatch_mut!(self, delete_neuron(neuron_id))
//     }
//
//     /// Check if neuron is valid
//     pub fn is_neuron_valid(&self, neuron_id: u32) -> bool {
//         dispatch!(self, is_neuron_valid(neuron_id))
//     }
//
//     /// Get neuron count
//     pub fn get_neuron_count(&self) -> usize {
//         self.neuron_count()
//     }
//
//     /// Get synapse count
//     pub fn get_synapse_count(&self) -> usize {
//         self.synapse_count()
//     }
//
//     /// Get neuron coordinates (returns cortical_area, x, y, z)
//     pub fn get_neuron_coordinates(&self, neuron_id: u32) -> (u32, u32, u32) {
//         dispatch!(self, get_neuron_coordinates(neuron_id))
//     }
//
//     /// Add neurons batch (accepts f32, converts internally based on precision)
//     pub fn add_neurons_batch(
//         &mut self,
//         thresholds: Vec<f32>,
//         leak_coefficients: Vec<f32>,
//         resting_potentials: Vec<f32>,
//         neuron_types: Vec<i32>,
//         refractory_periods: Vec<u16>,
//         excitabilities: Vec<f32>,
//         consecutive_fire_limits: Vec<u16>,
//         snooze_periods: Vec<u16>,
//         mp_charge_accumulations: Vec<bool>,
//         cortical_areas: Vec<u32>,
//         x_coords: Vec<u32>,
//         y_coords: Vec<u32>,
//         z_coords: Vec<u32>,
//     ) -> (u32, Vec<usize>) {
//         match self {
//             DynamicNPU::F32(npu) => {
//                 let thresholds_t: Vec<f32> = thresholds;
//                 let resting_t: Vec<f32> = resting_potentials;
//                 npu.add_neurons_batch(thresholds_t, leak_coefficients, resting_t, neuron_types,
//                     refractory_periods, excitabilities, consecutive_fire_limits, snooze_periods,
//                     mp_charge_accumulations, cortical_areas, x_coords, y_coords, z_coords)
//             }
//             DynamicNPU::INT8(npu) => {
//                 let thresholds_t: Vec<feagi_types::INT8Value> = thresholds.into_iter()
//                     .map(feagi_types::NeuralValue::from_f32).collect();
//                 let resting_t: Vec<feagi_types::INT8Value> = resting_potentials.into_iter()
//                     .map(feagi_types::NeuralValue::from_f32).collect();
//                 npu.add_neurons_batch(thresholds_t, leak_coefficients, resting_t, neuron_types,
//                     refractory_periods, excitabilities, consecutive_fire_limits, snooze_periods,
//                     mp_charge_accumulations, cortical_areas, x_coords, y_coords, z_coords)
//             }
//         }
//     }
//
//     /// Add synapse (returns Result<usize> - synapse count after add)
//     pub fn add_synapse(
//         &mut self,
//         source: NeuronId,
//         target: NeuronId,
//         weight: feagi_types::SynapticWeight,
//         postsynaptic_potential: feagi_types::SynapticPsp,
//         synapse_type: feagi_types::SynapseType,
//     ) -> Result<usize> {
//         dispatch_mut!(self, add_synapse(source, target, weight, postsynaptic_potential, synapse_type))
//     }
//
//     /// Add synapses batch (returns count, errors)
//     pub fn add_synapses_batch(
//         &mut self,
//         source_neurons: Vec<NeuronId>,
//         target_neurons: Vec<NeuronId>,
//         weights: Vec<feagi_types::SynapticWeight>,
//         postsynaptic_potentials: Vec<feagi_types::SynapticPsp>,
//         synapse_types: Vec<feagi_types::SynapseType>,
//     ) -> (usize, Vec<usize>) {
//         dispatch_mut!(self, add_synapses_batch(source_neurons, target_neurons, weights, postsynaptic_potentials, synapse_types))
//     }
//
//     /// Set neuron mapping
//     pub fn set_neuron_mapping(&mut self, mapping: ahash::AHashMap<NeuronId, feagi_types::CorticalID>) {
//         dispatch_mut!(self, set_neuron_mapping(mapping))
//     }
//
//     /// Get neuron ID at coordinate
//     pub fn get_neuron_id_at_coordinate(&self, cortical_area: u32, x: u32, y: u32, z: u32) -> Option<u32> {
//         dispatch!(self, get_neuron_id_at_coordinate(cortical_area, x, y, z))
//     }
//
//     /// Update neuron threshold (accepts f32, converts internally)
//     pub fn update_neuron_threshold(&mut self, neuron_id: u32, threshold: f32) -> bool {
//         match self {
//             DynamicNPU::F32(npu) => npu.update_neuron_threshold(neuron_id, threshold),
//             DynamicNPU::INT8(npu) => {
//                 let threshold_int8 = <feagi_types::INT8Value as feagi_types::NeuralValue>::from_f32(threshold);
//                 npu.update_neuron_threshold(neuron_id, threshold_int8)
//             },
//         }
//     }
//
//     /// Update neuron resting potential (accepts f32, converts internally)
//     pub fn update_neuron_resting_potential(&mut self, neuron_id: u32, resting_potential: f32) -> bool {
//         match self {
//             DynamicNPU::F32(npu) => npu.update_neuron_resting_potential(neuron_id, resting_potential),
//             DynamicNPU::INT8(npu) => {
//                 let resting_int8 = <feagi_types::INT8Value as feagi_types::NeuralValue>::from_f32(resting_potential);
//                 npu.update_neuron_resting_potential(neuron_id, resting_int8)
//             },
//         }
//     }
//
//     /// Update neuron leak
//     pub fn update_neuron_leak(&mut self, neuron_id: u32, leak: f32) -> bool {
//         dispatch_mut!(self, update_neuron_leak(neuron_id, leak))
//     }
//
//     /// Update neuron excitability
//     pub fn update_neuron_excitability(&mut self, neuron_id: u32, excitability: f32) -> bool {
//         dispatch_mut!(self, update_neuron_excitability(neuron_id, excitability))
//     }
//
//     /// Remove synapse
//     pub fn remove_synapse(&mut self, source: NeuronId, target: NeuronId) -> bool {
//         dispatch_mut!(self, remove_synapse(source, target))
//     }
//
//     /// Update synapse weight
//     pub fn update_synapse_weight(&mut self, source: NeuronId, target: NeuronId, weight: feagi_types::SynapticWeight) -> bool {
//         dispatch_mut!(self, update_synapse_weight(source, target, weight))
//     }
//
//     /// Get incoming synapses
//     pub fn get_incoming_synapses(&self, target_neuron_id: u32) -> Vec<(u32, u8, u8, u8)> {
//         dispatch!(self, get_incoming_synapses(target_neuron_id))
//     }
//
//     /// Get outgoing synapses
//     pub fn get_outgoing_synapses(&self, source_neuron_id: u32) -> Vec<(u32, u8, u8, u8)> {
//         dispatch!(self, get_outgoing_synapses(source_neuron_id))
//     }
//
//     /// Get neurons in cortical area
//     pub fn get_neurons_in_cortical_area(&self, cortical_area_id: u32) -> Vec<u32> {
//         dispatch!(self, get_neurons_in_cortical_area(cortical_area_id))
//     }
//
//     /// Get neuron cortical area
//     pub fn get_neuron_cortical_area(&self, neuron_id: u32) -> u32 {
//         dispatch!(self, get_neuron_cortical_area(neuron_id))
//     }
//
//     /// Get neuron property by index
//     pub fn get_neuron_property_by_index(&self, idx: usize, property: &str) -> Option<f32> {
//         dispatch!(self, get_neuron_property_by_index(idx, property))
//     }
//
//     /// Get neuron property u16 by index
//     pub fn get_neuron_property_u16_by_index(&self, idx: usize, property: &str) -> Option<u16> {
//         dispatch!(self, get_neuron_property_u16_by_index(idx, property))
//     }
//
//     /// Get neuron state (for diagnostics)
//     pub fn get_neuron_state(&self, neuron_id: NeuronId) -> Option<(u16, u16, u16, f32, f32, u16)> {
//         dispatch!(self, get_neuron_state(neuron_id))
//     }
//
//     /// Inject sensory XYZP data by CorticalID (for PNS - hot path optimized)
//     pub fn inject_sensory_xyzp_by_id(
//         &mut self,
//         cortical_id: &CorticalID,
//         xyzp_data: &[(u32, u32, u32, f32)],
//     ) -> usize {
//         dispatch_mut!(self, inject_sensory_xyzp_by_id(cortical_id, xyzp_data))
//     }
//
//     /// Inject sensory XYZP data by name (for backward compatibility)
//     pub fn inject_sensory_xyzp(
//         &mut self,
//         cortical_area: &str,
//         xyzp_data: &[(u32, u32, u32, f32)],
//     ) -> usize {
//         dispatch_mut!(self, inject_sensory_xyzp(cortical_area, xyzp_data))
//     }
// }
*/
