//! Phase 1 of a burst: the memory areas look at what their sources fired in the burst before. One
//! fingerprint per watched source, then one task per memory area that finds or makes the neuron of the pattern and schedules its fire.
//! Everything an area does is on data it owns, or on the neurons and counters of its own slots, so no order of areas or threads changes
//! a result
//!
//! A memory area with replay twins also plays its windows back. In phase 1 there are three loops, each finished
//! for all areas before the next starts: the fingerprints, the replay (twins get what the memory neurons that fired saw), and the steps
//! (which store the window of a new neuron). A twin can be the source of another memory area: the steps read its fire flags, the replay
//! writes other bits of the same bytes, so the two can't run together

use crate::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, RayonDataCorticalModelElement, RayonDataNeuronMembranePotentialsCollection, RayonDataNeuronModelElement, RayonNeuronModel,
    RayonTableCorticalCollection, RayonTableCorticalElement,
};
use crate::parallel_burst_engines::rayon_engine::neuron_history::{FiringFramesIndex, RayonNeuronHistory};
use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{
    EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{
    MemoryArea, MemoryCounters, MemoryGate, MemoryNeuron, MemoryNeuronRemoved, MemoryNeuronSlots, MemoryStepOutcome, MEMORY_FIRE_DELAY_BURSTS,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{
    BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition, SourceKey,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::replay::{ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::num::NonZeroU16;
use core::ops::Range;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use rayon::iter::{IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, IntoParallelRefMutIterator, ParallelIterator};

/// The neuron model memory areas have in this engine
pub(super) type MemoryModel = NMMemoryFireHashingQuantStandard32Bit;

/// Neurons of a source one task fingerprints. Below this, splitting the work takes longer than doing it
const SOURCE_NEURONS_PER_TASK: usize = 4096;

pub(super) type MemoryNeuronData<FIQ> =
    QuantIndexedVector<NeuronModelNeuronQuantIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>, RayonDataNeuronModelElement<MemoryModel>>;
pub(super) type MemoryPotentialData<FIQ> =
    QuantIndexedVector<NeuronModelNeuronQuantIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<f32>>;
pub(super) type MemoryCorticalData<FIQ> = QuantIndexedVector<
    NeuronModelCorticalQuantIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>,
    RayonDataCorticalModelElement<MemoryModel>,
>;

/// An area some memory area watches. Stored once, whoever watches it
pub struct RayonMemorySource<FIQ: FeagiIndexQuantization> {
    pub(super) cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The engine neurons of the area
    pub(super) engine_neurons: Range<usize>,
    /// Where the neurons of the area start among the neurons of the memory model, if it is a memory area itself. Its neurons are then
    /// told apart by birth number, not by place, so a neuron in a reused slot is a new one
    pub(super) memory_neuron_start: Option<usize>,
    /// Which neurons of the area fired in the last bursts, kept for as many bursts as the deepest memory area with a twin of it needs. Only
    /// for sources that have a twin, and only when a window is deeper than one burst: with a depth of 1 the fire flags still hold the
    /// burst before in phase 1
    pub(super) frames: Option<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

/// A source of a memory area
pub struct RayonMemoryInput {
    /// Place in `RayonMemoryAreas::sources`
    pub(super) source: usize,
    /// Tells the source apart from others in the stored patterns
    pub(super) key: SourceKey,
}

/// A memory area, besides its neurons
pub struct RayonMemoryArea<FIQ: FeagiIndexQuantization> {
    pub(super) cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) cortical_quant_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) engine_neuron_start: usize,
    pub(super) model_neuron_start: usize,
    /// How many neurons the area can hold
    pub(super) slots: usize,
    pub(super) inputs: Vec<RayonMemoryInput>,
    /// The last bursts, as many as the temporal depth
    pub(super) window: Vec<u64>,
    pub(super) window_position: PatternWindowPosition,
    /// The pattern index, `PatternIndex::table_length(slots)` entries
    pub(super) index: Vec<u32>,
    /// The slots of the short-term neurons, `slots` entries
    pub(super) short_term: Vec<u32>,
    /// Neurons that went in the last step. Cleared before every step, never freed
    pub(super) removed: Vec<MemoryNeuronRemoved>,
    /// Only in memory areas with a twin
    pub(super) replay: Option<RayonMemoryReplay<FIQ>>,
}

/// A twin of a source: an area with the same layout that plays back what the memory area saw there. Only this memory area writes to it
pub struct RayonMemoryTwin<FIQ: FeagiIndexQuantization> {
    /// Place in `RayonMemoryArea::inputs`
    pub(super) input: usize,
    /// The twin. Its neurons are found through the table of cortical areas, once per burst
    pub(super) twin: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// Only in memory areas with a twin
pub struct RayonMemoryReplay<FIQ: FeagiIndexQuantization> {
    /// At most `MOST_REPLAY_TWINS`, as `ReplayBlock::source` is a `u8`. A block holds the place in here
    pub(super) twins: Vec<RayonMemoryTwin<FIQ>>,
    pub(super) blocks: Vec<ReplayBlock>,
    pub(super) first_free: u32,
    pub(super) first_of_slot: Vec<u32>,
    /// Which neurons of the memory area fired in the last bursts. Only with a depth above 1
    pub(super) own_frames: Option<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

/// Blocks a pool gets when it is full for the first time, at the least
const FIRST_POOL_BLOCKS: usize = 64;

impl<FIQ: FeagiIndexQuantization> RayonMemoryReplay<FIQ> {
    pub(super) fn new(slots: usize) -> Self {
        Self {
            twins: Vec::new(),
            blocks: Vec::new(),
            first_free: NO_REPLAY_BLOCK,
            first_of_slot: vec![NO_REPLAY_BLOCK; slots],
            own_frames: None,
        }
    }
}

/// Everything the engine keeps for memory areas, besides the neurons themselves
pub struct RayonMemoryAreas<FIQ: FeagiIndexQuantization> {
    pub(super) areas: Vec<RayonMemoryArea<FIQ>>,
    /// Each watched area once, whoever watches it
    pub(super) sources: Vec<RayonMemorySource<FIQ>>,
    /// One per source, of the burst before. Always as long as `sources`
    pub(super) fingerprints: Vec<FiringFingerprint>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonMemoryAreas<FIQ> {
    fn default() -> Self {
        Self {
            areas: Vec::new(),
            sources: Vec::new(),
            fingerprints: Vec::new(),
        }
    }
}

//region Shared neurons

/// The neurons of one memory area, inside the data of the memory model. One task gets one of these, and the neurons of an area are
/// written by its task only
struct SharedMemoryNeurons<'a, FIQ: FeagiIndexQuantization> {
    neurons: &'a MemoryNeuronData<FIQ>,
    /// Where the area starts among the neurons of the model
    start: usize,
    slots: usize,
}

impl<FIQ: FeagiIndexQuantization> SharedMemoryNeurons<'_, FIQ> {
    fn model_index(&self, slot: u32) -> NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant> {
        NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(self.start + slot as usize)
    }
}

impl<FIQ: FeagiIndexQuantization> MemoryNeuronSlots for SharedMemoryNeurons<'_, FIQ> {
    fn len(&self) -> usize {
        self.slots
    }

    fn neuron(&self, slot: u32) -> &MemoryNeuron {
        debug_assert!((slot as usize) < self.slots);
        // SAFETY: the slot is one of this area's (slots are below `len`). Only the task of this area writes the neurons of its slots,
        // and it is the one holding `self`, so nothing writes this element while the reference lives
        unsafe { &self.neurons.get_par(self.model_index(slot)).internal.memory }
    }

    fn neuron_mut(&mut self, slot: u32) -> &mut MemoryNeuron {
        debug_assert!((slot as usize) < self.slots);
        // SAFETY: the slot is one of this area's. Areas have slots of their own (the allocator gives every area its own range of the
        // model's neurons), phase 2 does not run during phase 1, and `&mut self` means this task holds no other reference to the element
        unsafe { &mut self.neurons.get_mut_par(self.model_index(slot)).internal.memory }
    }
}

//endregion

impl<FIQ: FeagiIndexQuantization> RayonMemorySource<FIQ> {
    /// Which neurons of the source fired in the burst before, as one number, from parts of `SOURCE_NEURONS_PER_TASK` neurons that are
    /// merged. Any split gives the same number
    fn fingerprint(&self, flags: &[PerNeuronUbiquitousFlags], neurons: &[RayonDataNeuronModelElement<MemoryModel>]) -> FiringFingerprint {
        let count = self.engine_neurons.len();
        let first_engine_neuron = self.engine_neurons.start;
        (0..count.div_ceil(SOURCE_NEURONS_PER_TASK))
            .into_par_iter()
            .map(|part| {
                let first = part * SOURCE_NEURONS_PER_TASK;
                let last = (first + SOURCE_NEURONS_PER_TASK).min(count);
                let mut fingerprint = FiringFingerprint::default();
                for local in first..last {
                    if flags[first_engine_neuron + local].scratch_is_firing() {
                        let token = match self.memory_neuron_start {
                            Some(start) => neurons[start + local].internal.memory.birth_number(),
                            None => u32::try_from(local).unwrap_or(u32::MAX),
                        };
                        fingerprint.add(token);
                    }
                }
                fingerprint
            })
            .reduce(FiringFingerprint::default, FiringFingerprint::merge)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryArea<FIQ> {
    /// Sets the neuron's slot back to nothing it collected: recall state, and the input waiting for it
    fn clear_slot(&self, neurons: &MemoryNeuronData<FIQ>, potentials: &MemoryPotentialData<FIQ>, slot: u32) {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(self.model_neuron_start + slot as usize);
        // SAFETY: the slot is one of this area's. Only this area's task touches its neurons and potentials in phase 1, and phase 2, 5
        // and 6 don't run now
        unsafe {
            neurons.get_mut_par(index).internal.reset_recall();
            *potentials.get_mut_par(index) = CorticalAreaNeuronPotential::QUANT_ZERO;
        }
    }

    /// The neuron fires in `MEMORY_FIRE_DELAY_BURSTS` bursts after the burst of its pattern. This runs at the start of the burst after
    /// the pattern, so one burst is already gone
    fn schedule_fire(&self, neurons: &MemoryNeuronData<FIQ>, slot: u32) {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(self.model_neuron_start + slot as usize);
        // SAFETY: as in `clear_slot`
        unsafe { neurons.get_mut_par(index).internal.memory.schedule_fire(MEMORY_FIRE_DELAY_BURSTS - 1) };
    }

    /// One burst of this area: the pattern of the burst before, found or made, and its fire scheduled
    #[allow(clippy::too_many_arguments)]
    fn step<G>(
        &mut self,
        fingerprints: &[FiringFingerprint],
        neurons: &MemoryNeuronData<FIQ>,
        potentials: &MemoryPotentialData<FIQ>,
        cortical: &MemoryCorticalData<FIQ>,
        gate_of: &G,
        sources: &[RayonMemorySource<FIQ>],
        flags: &[PerNeuronUbiquitousFlags],
        history: &RayonNeuronHistory<FIQ>,
    ) where
        G: Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> MemoryGate,
    {
        let mut burst = BurstFingerprint::default();
        for input in &self.inputs {
            burst.add_source(input.key, fingerprints[input.source]);
        }
        let pattern = PatternWindow::new(&mut self.window, &mut self.window_position).push(burst);

        // SAFETY: every area has its own cortical element of the memory model (the allocator gives each its own index), and only this
        // area's task touches it in phase 1. Phase 2 reads it, but it doesn't run now
        let element = unsafe { cortical.get_mut_par(self.cortical_quant_index) };
        let RayonDataCorticalModelElement { properties, internal, .. } = element;
        let settings = properties.lifecycle_settings();
        let mut gate = gate_of(&self.cortical_index);
        // The learning switch of the area, saved with the brain
        gate.is_frozen |= internal.is_learning_frozen;

        self.removed.clear();
        let outcome = {
            let removed = &mut self.removed;
            let mut slots: SharedMemoryNeurons<'_, FIQ> = SharedMemoryNeurons {
                neurons,
                start: self.model_neuron_start,
                slots: self.slots,
            };
            let Some(index) = PatternIndex::new(&mut self.index) else {
                debug_assert!(false, "the pattern index of a memory area is a power of two long");
                return;
            };
            let Some(mut memory) = MemoryArea::new(&mut slots, index, &mut self.short_term, &mut internal.counters) else {
                debug_assert!(false, "the parts of a memory area fit its slots");
                return;
            };
            memory.step(pattern, &settings, gate, |gone| removed.push(gone))
        };

        // A neuron that went takes what was meant for it, and what it collected, with it
        for gone in &self.removed {
            self.clear_slot(neurons, potentials, gone.slot);
        }
        // Its replay goes too. The removed are forgotten before the new one is stored, as it may take the same slot
        if let Some(replay) = self.replay.as_mut() {
            let mut pool = ReplayPool::new(&mut replay.blocks, &mut replay.first_free, &mut replay.first_of_slot);
            for gone in &self.removed {
                pool.forget(gone.slot);
            }
        }
        match outcome {
            MemoryStepOutcome::Created(slot) => {
                // A reused slot must not recall with the charge of the neuron before
                self.clear_slot(neurons, potentials, slot);
                self.schedule_fire(neurons, slot);
                self.store_window(slot, sources, flags, history);
            }
            MemoryStepOutcome::Matched(slot) => self.schedule_fire(neurons, slot),
            MemoryStepOutcome::NoPattern | MemoryStepOutcome::Blocked | MemoryStepOutcome::NoRoom => {}
        }
    }

    /// Plays back, in every twin, what the neurons of this area that fired in the last `depth` bursts saw: a neuron that fired `k` bursts
    /// before the last one plays position `k` of its window. `clock` is the area's own clock before this burst's step, so a fire `k`
    /// bursts back counts for a neuron only if it was made before the clock of that burst: a reused slot must not play the fires of the
    /// neuron before
    fn replay(&mut self, ctx: &ReplayReads<'_, FIQ>) {
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let Some(element) = ctx.cortical.get(self.cortical_quant_index) else {
            return;
        };
        let counters = &element.internal.counters;
        let high_water = (counters.slots_high_water() as usize).min(self.slots);
        if high_water == 0 {
            return;
        }
        let clock = counters.clock();
        let depth = self.window.len();
        let slots: SharedMemoryNeurons<'_, FIQ> = SharedMemoryNeurons {
            neurons: ctx.neurons,
            start: self.model_neuron_start,
            slots: self.slots,
        };
        let RayonMemoryReplay {
            twins,
            blocks,
            first_free,
            first_of_slot,
            own_frames,
        } = replay;
        let pool = ReplayPool::new(blocks, first_free, first_of_slot);
        let own = OwnFires {
            engine_start: self.engine_neuron_start,
            high_water,
            frames: *own_frames,
        };
        for (place, twin) in twins.iter().enumerate() {
            let Some(target) = ctx.table.cortical_lookups.get(twin.twin) else {
                continue;
            };
            // Once per twin and burst, not per neuron
            with_neuron_model!(
                target.neuron_model_quant_identifier,
                NM => play_into_twin::<FIQ, NM>(&pool, place as u8, &slots, &own, depth, clock, target, ctx),
                _ => ()
            );
        }
    }

    /// Stores the window of the neuron just made in `slot`: for each twin and each position `p` of the window (0 is the oldest), the neurons
    /// of the source that fired `depth - 1 - p` bursts before the last one. If the pool is full it doubles, here, in the task of this area
    /// alone. If it can't grow, the neuron stays without a replay
    fn store_window(&mut self, slot: u32, sources: &[RayonMemorySource<FIQ>], flags: &[PerNeuronUbiquitousFlags], history: &RayonNeuronHistory<FIQ>) {
        let depth = self.window.len();
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let fired = |twin: &RayonMemoryTwin<FIQ>, position: usize| -> FiredNeurons<'_> {
            let source = &sources[self.inputs[twin.input].source];
            FiredNeurons::of(source, depth - 1 - position, flags, history)
        };
        loop {
            let RayonMemoryReplay {
                twins,
                blocks,
                first_free,
                first_of_slot,
                ..
            } = &mut *replay;
            let mut pool = ReplayPool::new(blocks, first_free, first_of_slot);
            let is_stored = twins.iter().enumerate().all(|(place, twin)| {
                (0..depth).all(|position| pool.store(slot, position as u16, place as u8, fired(twin, position)).is_ok())
            });
            if is_stored {
                return;
            }
            // `store` left the slot without any block. Grow, and store it all again
            let old_length = replay.blocks.len();
            let new_length = if old_length == 0 {
                let needed: usize = replay
                    .twins
                    .iter()
                    .map(|twin| (0..depth).map(|position| ReplayPool::blocks_for(fired(twin, position).count())).sum::<usize>())
                    .sum();
                needed.max(FIRST_POOL_BLOCKS)
            } else {
                old_length.saturating_mul(2)
            }
            .min(NO_REPLAY_BLOCK as usize);
            if new_length <= old_length {
                return;
            }
            replay.blocks.resize(new_length, ReplayBlock::EMPTY);
            ReplayPool::new(&mut replay.blocks, &mut replay.first_free, &mut replay.first_of_slot).link_new_blocks(old_length);
        }
    }

    /// After a load or an add: the index, the list and the counts from the neurons alone
    pub(super) fn rebuild(&mut self, neurons: &MemoryNeuronData<FIQ>, counters: &mut MemoryCounters) {
        let mut slots: SharedMemoryNeurons<'_, FIQ> = SharedMemoryNeurons {
            neurons,
            start: self.model_neuron_start,
            slots: self.slots,
        };
        let Some(index) = PatternIndex::new(&mut self.index) else {
            debug_assert!(false, "the pattern index of a memory area is a power of two long");
            return;
        };
        if let Some(mut memory) = MemoryArea::new(&mut slots, index, &mut self.short_term, counters) {
            memory.rebuild();
        } else {
            debug_assert!(false, "the parts of a memory area fit its slots");
        }
    }
}

/// What the replay of a memory area reads, and the twins it writes
struct ReplayReads<'a, FIQ: FeagiIndexQuantization> {
    flags: &'a QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
    history: &'a RayonNeuronHistory<FIQ>,
    table: &'a RayonTableCorticalCollection<FIQ>,
    all_potentials: &'a RayonDataNeuronMembranePotentialsCollection<FIQ>,
    neurons: &'a MemoryNeuronData<FIQ>,
    cortical: &'a MemoryCorticalData<FIQ>,
}

/// Where to find which neurons of a memory area fired in the bursts before
struct OwnFires<FIQ: FeagiIndexQuantization> {
    engine_start: usize,
    high_water: usize,
    frames: Option<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

/// Plays the windows of the neurons of one memory area that fired, into one twin of neuron model `NM`
#[allow(clippy::too_many_arguments)]
fn play_into_twin<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    pool: &ReplayPool<'_>,
    place: u8,
    slots: &SharedMemoryNeurons<'_, FIQ>,
    own: &OwnFires<FIQ>,
    depth: usize,
    clock: u32,
    target: &RayonTableCorticalElement<FIQ>,
    ctx: &ReplayReads<'_, FIQ>,
) {
    let potentials = NM::potentials(ctx.all_potentials);
    let force = |local: u32| {
        let engine = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(target.engine_neuron_start.quant_to_usize() + local as usize);
        let model = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(target.model_neuron_quant_start.quant_to_usize() + local as usize);
        // SAFETY: a twin is written by one memory area only (the reshape step refuses a second one), and this area's task is the only one
        // that runs its replay, so nobody else writes this neuron's flags or potential. The steps, which read fire flags of twins, run
        // after all replays have finished, and phases 2 to 6 don't run now
        unsafe {
            let flags = ctx.flags.get_mut_par(engine);
            // The first one wins (as in the previous engine): playing twice must not add 2
            if flags.scratch_is_forced_to_fire() {
                return;
            }
            *potentials.get_mut_par(model) += CorticalAreaNeuronPotential::QUANT_ONE;
            flags.set_scratch_is_forced_to_fire(true);
        }
    };
    for k in (0..depth).rev() {
        let age_clock = clock.wrapping_sub(k as u32);
        let on_fired = |slot: u32| {
            let neuron = slots.neuron(slot);
            if neuron.is_in_use() && neuron.was_created_before(age_clock) {
                pool.play(slot, k as u16, |source, local| {
                    if source == place {
                        force(local);
                    }
                });
            }
        };
        if k == 0 {
            for slot in 0..own.high_water {
                let index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(own.engine_start + slot);
                // SAFETY: only reads one element, which no replay writes (twins are never memory areas)
                if unsafe { ctx.flags.get_par(index) }.scratch_is_firing() {
                    on_fired(slot as u32);
                }
            }
        } else if let Some(words) = own.frames.and_then(|frames| ctx.history.frame(frames, k as u16)) {
            for (word_place, word) in words.iter().enumerate() {
                let mut bits = *word;
                while bits != 0 {
                    let slot = word_place * u64::BITS as usize + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if slot < own.high_water {
                        on_fired(slot as u32);
                    }
                }
            }
        }
    }
}

/// The neurons of a source that fired a number of bursts before the last one, by local index
enum FiredNeurons<'a> {
    Nothing,
    /// Age 0, from the fire flags
    Flags { flags: &'a [PerNeuronUbiquitousFlags], next: usize },
    /// An older burst, from a frame of the history
    Bits { words: &'a [u64], word: usize, bits: u64 },
}

impl<'a> FiredNeurons<'a> {
    fn of<FIQ: FeagiIndexQuantization>(
        source: &RayonMemorySource<FIQ>,
        age: usize,
        flags: &'a [PerNeuronUbiquitousFlags],
        history: &'a RayonNeuronHistory<FIQ>,
    ) -> Self {
        if age == 0 {
            return Self::Flags {
                flags: &flags[source.engine_neurons.clone()],
                next: 0,
            };
        }
        // None: nobody fired, as far as anyone knows
        match source.frames.and_then(|frames| history.frame(frames, age as u16)) {
            Some(words) => Self::Bits {
                words,
                word: 0,
                bits: words.first().copied().unwrap_or(0),
            },
            None => Self::Nothing,
        }
    }
}

impl Iterator for FiredNeurons<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        match self {
            Self::Nothing => None,
            Self::Flags { flags, next } => {
                while *next < flags.len() {
                    let local = *next;
                    *next += 1;
                    if flags[local].scratch_is_firing() {
                        return Some(local as u32);
                    }
                }
                None
            }
            Self::Bits { words, word, bits } => loop {
                if *bits != 0 {
                    let local = *word * u64::BITS as usize + bits.trailing_zeros() as usize;
                    *bits &= *bits - 1;
                    return Some(local as u32);
                }
                *word += 1;
                *bits = *words.get(*word)?;
            },
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryAreas<FIQ> {
    /// Phase 1 of a burst, for the burst before. Takes the collections it reads and writes instead of the whole connectome, and the gate as
    /// a function of the area, as the modulation types come with the shared foundation. The learning switch of each area is added to the
    /// gate inside
    ///
    /// Three loops, each finished for all areas before the next starts: the fingerprints (only read), the replay (writes the twins) and
    /// the steps (change birth numbers and store windows)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_phase_1<G>(
        &mut self,
        flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        history: &RayonNeuronHistory<FIQ>,
        table: &RayonTableCorticalCollection<FIQ>,
        all_potentials: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
        neurons: &MemoryNeuronData<FIQ>,
        potentials: &MemoryPotentialData<FIQ>,
        cortical: &MemoryCorticalData<FIQ>,
        gate_of: G,
    ) where
        G: Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> MemoryGate + Sync,
    {
        let Self { areas, sources, fingerprints } = self;
        if areas.is_empty() {
            return;
        }

        // Loop 1: only reads neurons and flags
        let flags_of = flags.store().as_slice();
        let memory_neurons = neurons.store().as_slice();
        sources
            .par_iter()
            .zip(fingerprints.par_iter_mut())
            .for_each(|(source, fingerprint)| *fingerprint = source.fingerprint(flags_of, memory_neurons));

        // Loop 2: one task per area with a replay, each writing only the twins it owns
        let reads = ReplayReads {
            flags,
            history,
            table,
            all_potentials,
            neurons,
            cortical,
        };
        areas.par_iter_mut().filter(|area| area.replay.is_some()).for_each(|area| area.replay(&reads));

        // Loop 3: one task per area, each writing only what it owns. Takes the flags anew, as loop 2 wrote to those of the twins
        let flags_of = flags.store().as_slice();
        let fingerprints = fingerprints.as_slice();
        let sources = sources.as_slice();
        areas
            .par_iter_mut()
            .for_each(|area| area.step(fingerprints, neurons, potentials, cortical, &gate_of, sources, flags_of, history));
    }

    /// For checks: how many replay blocks a memory area holds, and how many of them are free. None if the area has no replay
    pub fn replay_blocks(&mut self, memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<(usize, usize)> {
        let replay = self.areas.iter_mut().find(|area| area.cortical_index == memory)?.replay.as_mut()?;
        let total = replay.blocks.len();
        let pool = ReplayPool::new(&mut replay.blocks, &mut replay.first_free, &mut replay.first_of_slot);
        Some((total, pool.free_blocks()))
    }

    /// After the properties of a memory area were replaced. A new temporal depth gives the window the new length, and it starts empty,
    /// as the bursts it held were seen with another depth. If the depth grew, the history keeps longer frames of the area and of its
    /// sources that have a twin. Everything else is read from the properties in every step.
    // TODO remove the neurons whose patterns have another depth
    pub(super) fn after_property_edit(
        &mut self,
        history: &mut RayonNeuronHistory<FIQ>,
        cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        temporal_depth: NonZeroU16,
    ) {
        let Self { areas, sources, .. } = self;
        let Some(area) = areas.iter_mut().find(|area| area.cortical_index == cortical_index) else {
            return;
        };
        let depth = temporal_depth.get() as usize;
        if area.window.len() != depth {
            area.window = vec![0; depth];
            area.window_position = PatternWindowPosition::default();
        }
        if depth > 1 {
            area.keep_frames(sources, history, temporal_depth);
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryArea<FIQ> {
    /// Asks the history for frames as long as the window: of this area, and of each source that has a twin. Only between bursts
    pub(super) fn keep_frames(&mut self, sources: &mut [RayonMemorySource<FIQ>], history: &mut RayonNeuronHistory<FIQ>, depth: NonZeroU16) {
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let own = EngineNeuronIndex::quant_from_usize_unchecked(self.engine_neuron_start)
            ..EngineNeuronIndex::quant_from_usize_unchecked(self.engine_neuron_start + self.slots);
        replay.own_frames = Some(history.keep_frames(self.cortical_index, own, depth));
        for twin in &replay.twins {
            let source = &mut sources[self.inputs[twin.input].source];
            let neurons = EngineNeuronIndex::quant_from_usize_unchecked(source.engine_neurons.start)
                ..EngineNeuronIndex::quant_from_usize_unchecked(source.engine_neurons.end);
            source.frames = Some(history.keep_frames(source.cortical_index, neurons, depth));
        }
    }
}
