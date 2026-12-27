//! Memory areas in the burst: phase 2c fingerprints what fired in watched areas, phase 1 of the next burst replays and matches patterns.
//! An area writes only data it owns, so area and thread order never change a result.

use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, RayonConnectome, RayonInputSlotQuant, RayonDataCorticalModelCollection, RayonDataCorticalModelElement, RayonDataNeuronMembranePotentialsCollection,
    RayonDataNeuronModelCollection, RayonDataNeuronModelElement, RayonNeuronModel, RayonTableCorticalCollection, RayonTableCorticalElement,
};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::delayed_inputs::RayonDelayedInputs;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::firing::{AreaFires, RayonFiring, NEURONS_PER_GROUP};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_links::RayonLearnedMappings;
use crate::burst_cpu::shared_structs::InverseOutgoingConnectionCount;
use crate::burst_cpu::modulator_dynamics::ModulationLevels;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::{
    first_to_go, keep_in_front, longest_unmatched, outlives_burst, shortest_lived, stays_short_term, MemoryArea, MemoryGate, MemoryNeuronDynamics,
    MemoryNeuronRemoved, MemoryNeuronSlots, MemoryRecallDynamics, MemoryStepOutcome, MemoryVictim, MEMORY_FIRE_DELAY_BURSTS,
};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::replay::{pack_fired, ReplayBlock, ReplayPool, NO_REPLAY_BLOCK};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::MemoryModulation;
use crate::burst_cpu::neuron_model_dynamics::NeuronCPUAreaState;
use crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{
    EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{MemoryCounters, MemoryNeuron};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{wrapped, NMFeagiLegacyMemoryTrait};
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use crate::connectome_basis::spike_train::SpikeTrain;
use core::num::NonZeroU16;
use core::marker::PhantomData;
use core::ops::Range;
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use rayon::iter::{IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, IntoParallelRefMutIterator, ParallelIterator};
use rayon::slice::{ParallelSlice, ParallelSliceMut};

/// What [`keep_in_front`] does, in parts that several threads share. Each entry is still asked about once
fn keep_in_front_in_parts<T: Copy + Send>(listed: &mut [T], stays: &(impl Fn(T) -> bool + Sync)) -> usize {
    if listed.len() <= MEMORIES_PER_TASK {
        return keep_in_front(listed, stays);
    }
    let middle = (listed.len() / 2).next_multiple_of(MEMORIES_PER_TASK);
    let (left, right) = listed.split_at_mut(middle);
    let (kept_left, kept_right) = rayon::join(|| keep_in_front_in_parts(left, stays), || keep_in_front_in_parts(right, stays));
    // The last that stay on the right change places with the first that go on the left
    let moved = (middle - kept_left).min(kept_right);
    let gone = left[kept_left..kept_left + moved].par_chunks_mut(MEMORIES_PER_TASK);
    let kept = right[kept_right - moved..kept_right].par_chunks_mut(MEMORIES_PER_TASK);
    gone.zip(kept).for_each(|(gone, kept)| gone.swap_with_slice(kept));
    kept_left + kept_right
}

/// Writes the numbers from `first` on that `is_wanted` to the front of `out`, lowest first, in parts that several threads share. Asks for
/// one number per entry of `out`, and gives how many it wrote. Allocates nothing
fn write_wanted_in_parts<N: QuantizedUnsignedIntegerTrait>(out: &mut [N], first: usize, is_wanted: &(impl Fn(N) -> bool + Sync)) -> usize {
    if out.len() <= MEMORIES_PER_TASK {
        let mut written = 0;
        for number in (first..first + out.len())
            .map(N::quant_from_usize_unchecked)
            .filter(|number| is_wanted(*number))
        {
            out[written] = number;
            written += 1;
        }
        return written;
    }
    let middle = (out.len() / 2).next_multiple_of(MEMORIES_PER_TASK);
    let (left, right) = out.split_at_mut(middle);
    let (on_left, on_right) = rayon::join(
        || write_wanted_in_parts(left, first, is_wanted),
        || write_wanted_in_parts(right, first + middle, is_wanted),
    );
    out.copy_within(middle..middle + on_right, on_left);
    on_left + on_right
}

/// Runs `$body` with `$NM` as the memory model of a quantization. A new quantization has to be added here
macro_rules! with_memory_model {
    ($kind:expr, $NM:ident => $body:expr) => {
        match $kind {
            crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => {
                type $NM = crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
                $body
            }
        }
    };
}
pub(super) use with_memory_model;

/// Neurons of a source one task fingerprints, at the least. Below this, splitting the work takes longer than doing it
const SOURCE_NEURONS_PER_TASK: usize = 4096;

/// Memories one task goes over, at the most
const MEMORIES_PER_TASK: usize = 4096;

/// Words of 32 neurons of a source one task packs for a new window, at the least
const PACKED_WORDS_PER_TASK: usize = 128;

pub(super) type MemoryNeuronData<FIQ, NM> =
    QuantIndexedVector<NeuronModelNeuronQuantIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NM>>;
pub(super) type MemoryPotentialData<FIQ, NM> = QuantIndexedVector<
    NeuronModelNeuronQuantIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>,
    CorticalAreaNeuronPotential<<NM as MembranePotentialQuantization>::MembranePotentialQuant>,
>;
pub(super) type MemoryCorticalData<FIQ, NM> = QuantIndexedVector<
    NeuronModelCorticalQuantIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>,
    RayonDataCorticalModelElement<NM>,
>;

/// A memory model this engine keeps areas of: where its areas and its neurons are
pub(super) trait RayonMemoryModel: RayonNeuronModel + NMFeagiLegacyMemoryTrait {
    fn areas_mut<FIQ: FeagiIndexQuantization>(areas: &mut RayonMemoryAreas<FIQ>) -> &mut RayonMemoryVector<FIQ, Self>;
    fn neurons<FIQ: FeagiIndexQuantization>(data: &RayonDataNeuronModelCollection<FIQ>) -> &MemoryNeuronData<FIQ, Self>;
    fn neurons_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonDataNeuronModelCollection<FIQ>) -> &mut MemoryNeuronData<FIQ, Self>;
    fn potentials_mut<FIQ: FeagiIndexQuantization>(
        data: &mut RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) -> &mut MemoryPotentialData<FIQ, Self>;
    fn cortical<FIQ: FeagiIndexQuantization>(data: &RayonDataCorticalModelCollection<FIQ>) -> &MemoryCorticalData<FIQ, Self>;
    fn cortical_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonDataCorticalModelCollection<FIQ>) -> &mut MemoryCorticalData<FIQ, Self>;
}

impl RayonMemoryModel for NMFeagiLegacyMemoryQuantStandard32Bit {
    fn areas_mut<FIQ: FeagiIndexQuantization>(areas: &mut RayonMemoryAreas<FIQ>) -> &mut RayonMemoryVector<FIQ, Self> {
        &mut areas.standard_32_bit
    }

    fn neurons<FIQ: FeagiIndexQuantization>(data: &RayonDataNeuronModelCollection<FIQ>) -> &MemoryNeuronData<FIQ, Self> {
        &data.feagi_legacy_memory_32_bit
    }

    fn neurons_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonDataNeuronModelCollection<FIQ>) -> &mut MemoryNeuronData<FIQ, Self> {
        &mut data.feagi_legacy_memory_32_bit
    }

    fn potentials_mut<FIQ: FeagiIndexQuantization>(
        data: &mut RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) -> &mut MemoryPotentialData<FIQ, Self> {
        &mut data.feagi_legacy_memory_32_bit
    }

    fn cortical<FIQ: FeagiIndexQuantization>(data: &RayonDataCorticalModelCollection<FIQ>) -> &MemoryCorticalData<FIQ, Self> {
        &data.feagi_legacy_memory_32_bit
    }

    fn cortical_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonDataCorticalModelCollection<FIQ>) -> &mut MemoryCorticalData<FIQ, Self> {
        &mut data.feagi_legacy_memory_32_bit
    }
}

/// The token a fired neuron of a source has in a fingerprint. Which of the two a source uses is settled once per source
pub(super) trait SourceTokens: Sync {
    fn token(&self, local: usize) -> u64;
}

/// The token of a neuron of any area but a memory area: its place
pub(super) struct ByPlace;

impl SourceTokens for ByPlace {
    fn token(&self, local: usize) -> u64 {
        local as u64
    }
}

/// The token of a memory neuron: its birth number, so that a neuron in a reused slot is a new one
pub(super) struct ByBirth<'a, NM: NMFeagiLegacyMemoryTrait> {
    /// The neurons of the source
    pub(super) neurons: &'a [RayonDataNeuronModelElement<NM>],
}

impl<NM: NMFeagiLegacyMemoryTrait> SourceTokens for ByBirth<'_, NM>
where
    RayonDataNeuronModelElement<NM>: Sync,
{
    fn token(&self, local: usize) -> u64 {
        u64::from(self.neurons[local].internal.memory.birth_number)
    }
}

/// An area some memory area watches. Stored once, whoever watches it
pub struct RayonMemorySource<FIQ: FeagiIndexQuantization> {
    pub(super) cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The engine neurons of the area
    pub(super) engine_neurons: Range<usize>,
    /// If it is a memory area itself: its quantization, and where its neurons start among those of that quantization. Its neurons are
    /// then told apart by birth number, not by place
    pub(super) memory: Option<(NMFeagiLegacyMemoryQuantKind, usize)>,
}

/// If the learning of a memory area is stopped: by the switch saved with the brain, or by a modulator through the list of the area. Phase 1
/// (the area itself) and phase 5b (the step of learned mappings at either end, which 5c and 5d then follow) both ask this
pub(super) fn is_learning_frozen<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait + NeuronCPUAreaState>(
    area: &RayonTableCorticalElement<FIQ>,
    saved: &MemoryCorticalData<FIQ, NM>,
    levels: &ModulationLevels<'_>,
) -> bool {
    saved.get(area.model_cortical_quant_start).is_some_and(|element| element.internal.is_learning_frozen)
        || MemoryModulation::of(levels.list(area.modulation).signals()).is_frozen()
}

/// A memory that a pattern made fire, for the burst the fire happens in. Learned mappings read these only for an end whose window is not longer
/// than the temporal depth of its area; for a longer window every fire counts, recalled ones too (`learned_links.rs`, `counts_recalled_fires`)
#[derive(Clone, Copy, Debug)]
pub(super) struct PatternFire {
    /// The clock of the area in the burst of the fire
    pub(super) clock: u32,
    pub(super) slot: u32,
    pub(super) birth: u32,
}

impl PatternFire {
    pub(super) const NONE: Self = Self { clock: 0, slot: u32::MAX, birth: 0 };

    /// If it holds a fire, and that of the burst with this clock
    pub(super) fn is_at(&self, clock: u32) -> bool {
        self.slot != u32::MAX && self.clock == clock
    }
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
    pub(super) index: Vec<FIQ::NeuronIndexCountQuant>,
    /// The slots of the short-term neurons, `slots` entries
    pub(super) short_term: Vec<FIQ::NeuronIndexCountQuant>,
    /// Neurons that went in the last step. Cleared before every step, never freed
    pub(super) removed: Vec<MemoryNeuronRemoved<FIQ>>,
    /// Only in memory areas with a twin
    pub(super) replay: Option<RayonMemoryReplay<FIQ>>,
    /// Which memory a pattern makes fire, by clock modulo its length. One longer than the longest window of the learned mappings at either
    /// end, as a fire is scheduled one burst ahead. Empty without learned mappings, and it only gets longer
    pub(super) pattern_fires: Vec<PatternFire>,
    /// Set between bursts when every number of links must be worked out again. Read and cleared in phase 1
    pub(super) count_again: bool,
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
    pub(super) blocks: Vec<ReplayBlock<FIQ>>,
    pub(super) first_free: u32,
    pub(super) first_of_slot: Vec<u32>,
    /// Scratch of `store_window`: who fired, twin after twin, one word per 32 neurons of its source and position of the window
    pub(super) fired_words: Vec<u32>,
    /// Scratch of `replay`, as long as the area has slots: those whose memory can have something to play come first
    pub(super) fired_slots: Vec<FIQ::NeuronIndexCountQuant>,
}

/// A slot or neuron number as the learned mappings and the firing phase give it, in the neuron index type
fn slot_index<FIQ: FeagiIndexQuantization>(number: u32) -> FIQ::NeuronIndexCountQuant {
    FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(number as usize)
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
            fired_words: Vec::new(),
            fired_slots: vec![FIQ::NeuronIndexCountQuant::QUANT_ZERO; slots],
        }
    }
}

/// The memory areas of one quantization, so that they only ever run on the neurons of their own
pub struct RayonMemoryVector<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> {
    pub(super) areas: Vec<RayonMemoryArea<FIQ>>,
    model: PhantomData<NM>,
}

impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> Default for RayonMemoryVector<FIQ, NM> {
    fn default() -> Self {
        Self {
            areas: Vec::new(),
            model: PhantomData,
        }
    }
}

/// Everything the engine keeps for memory areas, besides the neurons themselves
pub struct RayonMemoryAreas<FIQ: FeagiIndexQuantization> {
    pub(super) standard_32_bit: RayonMemoryVector<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>,
    /// Each watched area once, whoever watches it
    pub(super) sources: Vec<RayonMemorySource<FIQ>>,
    /// One per source, of the burst before. Always as long as `sources`
    pub(super) fingerprints: Vec<FiringFingerprint>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonMemoryAreas<FIQ> {
    fn default() -> Self {
        Self {
            standard_32_bit: Default::default(),
            sources: Vec::new(),
            fingerprints: Vec::new(),
        }
    }
}

//region Saved with the brain

/// A count of an area as the reports carry it, which stops at the highest `u32`
pub(super) fn count_as_reported(count: impl QuantizedUnsignedIntegerTrait) -> u32 {
    u32::try_from(count.quant_to_u64_unchecked()).unwrap_or(u32::MAX)
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// A memory area with its counters and learning switch. None if there is no such memory area. The area must be of the quantization
    /// `NM`, as `kind_of` says
    #[allow(clippy::type_complexity)]
    pub(super) fn memory_saved<NM: RayonMemoryModel>(
        &self,
        memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Option<(&RayonMemoryArea<FIQ>, &MemoryCounters<NM::NeuronCount>, bool)> {
        let area = self.memory_areas.find(memory)?;
        let saved = &NM::cortical(&self.cortical_model_data).get(area.cortical_quant_index)?.internal;
        Some((area, &saved.counters, saved.is_learning_frozen))
    }
}

/// The learning switch saved with a memory area
pub(super) fn memory_switch_mut<FIQ: FeagiIndexQuantization>(
    data: &mut RayonDataCorticalModelCollection<FIQ>,
    kind: NMFeagiLegacyMemoryQuantKind,
    cortical_quant_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
) -> Option<&mut bool> {
    match kind {
        NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => {
            Some(&mut data.feagi_legacy_memory_32_bit.get_mut(cortical_quant_index)?.internal.is_learning_frozen)
        }
    }
}

//endregion

//region Shared neurons

/// The neurons of one memory area, inside the data of the memory model. The task of the area has one. While it goes over the short-term
/// neurons in parts, each part has one of its own and touches only the slots it was given
struct SharedMemoryNeurons<'a, FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> {
    neurons: &'a MemoryNeuronData<FIQ, NM>,
    /// Where the area starts among the neurons of the model
    start: usize,
    slots: usize,
}

impl<'a, FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> SharedMemoryNeurons<'a, FIQ, NM> {
    /// For a part of the area. No two parts may get the same slot
    fn part(&self) -> Self {
        Self { ..*self }
    }

    fn model_index(&self, slot: FIQ::NeuronIndexCountQuant) -> NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant> {
        NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(self.start + slot.quant_to_usize())
    }
}

impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> MemoryNeuronSlots<FIQ, NM> for SharedMemoryNeurons<'_, FIQ, NM>
where
    RayonDataNeuronModelElement<NM>: Sync,
{
    fn len(&self) -> usize {
        self.slots
    }

    fn neuron(&self, slot: FIQ::NeuronIndexCountQuant) -> &MemoryNeuron<NM> {
        debug_assert!(slot.quant_to_usize() < self.slots);
        // SAFETY: the slot is one of this area's (slots are below `len`). Only the task of this area writes the neurons of its slots,
        // and while its parts age them it waits, and each part reads and writes only its own slots
        unsafe { &self.neurons.get_par(self.model_index(slot)).internal.memory }
    }

    fn neuron_mut(&mut self, slot: FIQ::NeuronIndexCountQuant) -> &mut MemoryNeuron<NM> {
        debug_assert!(slot.quant_to_usize() < self.slots);
        // SAFETY: the slot is one of this area's. Areas have slots of their own (the allocator gives every area its own range of the
        // model's neurons), phase 2 does not run during phase 1, and no two parts of an area have the same slot. `&mut self` means that
        // the task or part holds no other reference to the element
        unsafe { &mut self.neurons.get_mut_par(self.model_index(slot)).internal.memory }
    }

    // In these, no two parts touch the same neuron, as every slot is listed once

    fn keep_short_term(&mut self, listed: &mut [FIQ::NeuronIndexCountQuant], threshold: wrapped::Period<NM::Period>) -> usize {
        keep_in_front_in_parts(listed, &|slot| stays_short_term(&mut self.part(), slot, threshold))
    }

    fn age(&mut self, listed: &mut [FIQ::NeuronIndexCountQuant], now: u32) -> usize {
        let kept = keep_in_front_in_parts(listed, &|slot| outlives_burst(&mut self.part(), slot, now));
        listed[kept..].par_sort_unstable_by_key(|&slot| self.neuron(slot).birth_number);
        kept
    }

    fn pick_victim(&self, listed: &[FIQ::NeuronIndexCountQuant], end: usize, now: u32) -> Option<MemoryVictim<FIQ>> {
        let parts = listed.par_chunks(MEMORIES_PER_TASK).enumerate();
        let short_term = parts
            .map(|(part, listed)| shortest_lived(self, listed, part * MEMORIES_PER_TASK, now))
            .reduce(|| None, first_to_go);
        MemoryVictim::of(short_term, || {
            (0..end.div_ceil(MEMORIES_PER_TASK))
                .into_par_iter()
                .map(|part| part * MEMORIES_PER_TASK..end.min((part + 1) * MEMORIES_PER_TASK))
                .map(|slots| longest_unmatched(self, slots, now))
                .reduce(|| None, first_to_go)
        })
    }
}

//endregion

impl<FIQ: FeagiIndexQuantization> RayonMemorySource<FIQ> {
    /// Which neurons of the source fired in this burst, as one number, from parts of at least `SOURCE_NEURONS_PER_TASK` neurons that are
    /// merged. Any split gives the same number, as a fingerprint adds up in any order
    pub(super) fn fingerprint<T: SourceTokens>(&self, flags: &[PerNeuronUbiquitousFlags], tokens: &T) -> FiringFingerprint {
        flags[self.engine_neurons.clone()]
            .par_chunks(SOURCE_NEURONS_PER_TASK)
            .enumerate()
            .map(|(part, chunk)| {
                let first = part * SOURCE_NEURONS_PER_TASK;
                let mut fingerprint = FiringFingerprint::default();
                for (offset, flags) in chunk.iter().enumerate() {
                    if flags.scratch_is_firing() {
                        fingerprint.add(tokens.token(first + offset));
                    }
                }
                fingerprint
            })
            .reduce(FiringFingerprint::default, FiringFingerprint::merge)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryArea<FIQ> {
    /// An area without inputs, twins and memories. Its index and short-term list are filled by `rebuild`
    pub(super) fn new(
        cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        cortical_quant_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
        engine_neuron_start: usize,
        model_neuron_start: usize,
        slots: usize,
        temporal_depth: usize,
    ) -> Self {
        Self {
            cortical_index,
            cortical_quant_index,
            engine_neuron_start,
            model_neuron_start,
            slots,
            inputs: Vec::new(),
            window: vec![0; temporal_depth],
            window_position: PatternWindowPosition::default(),
            index: vec![PatternIndex::<FIQ>::EMPTY; PatternIndex::<FIQ>::table_length(slots)],
            short_term: vec![FIQ::NeuronIndexCountQuant::QUANT_ZERO; slots],
            removed: Vec::new(),
            replay: None,
            pattern_fires: Vec::new(),
            count_again: false,
        }
    }

    /// Makes room in the ring of pattern fires for a window of `bursts`. Between bursts only
    pub(super) fn keep_pattern_fires(&mut self, bursts: usize) {
        let length = bursts + 1;
        if self.pattern_fires.len() >= length {
            return;
        }
        let mut ring = vec![PatternFire::NONE; length];
        for fire in self.pattern_fires.iter().filter(|fire| fire.slot != u32::MAX) {
            let place = &mut ring[fire.clock as usize % length];
            if place.slot == u32::MAX || place.clock.wrapping_sub(fire.clock) > u32::MAX / 2 {
                *place = *fire;
            }
        }
        self.pattern_fires = ring;
    }

    /// The inverse of the number of links that leave a neuron, for the neurons of this area
    fn write_inverse_count<NM: NMFeagiLegacyMemoryTrait>(&self, neurons: &MemoryNeuronData<FIQ, NM>, slot: FIQ::NeuronIndexCountQuant, count: u32) {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(self.model_neuron_start + slot.quant_to_usize());
        let inverse = InverseOutgoingConnectionCount::<NM::MembranePotentialQuant>::new_from_count::<FIQ>(FIQ::SynapseIndexCountQuant::quant_from_usize_unchecked(count as usize));
        // SAFETY: as in `clear_slot`: the slot is one of this area's, and only this area's task touches its neurons in phase 1
        unsafe { neurons.get_mut_par(index).inversed_outgoing_connection_count = inverse };
    }

    /// Sets the neuron's slot back to nothing it collected: recall state, and the input waiting for it
    fn clear_slot<NM: NMFeagiLegacyMemoryTrait>(&self, neurons: &MemoryNeuronData<FIQ, NM>, potentials: &MemoryPotentialData<FIQ, NM>, slot: FIQ::NeuronIndexCountQuant) {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(self.model_neuron_start + slot.quant_to_usize());
        // SAFETY: the slot is one of this area's. Only this area's task touches its neurons and potentials in phase 1, and phase 2, 5
        // and 6 don't run now
        unsafe {
            neurons.get_mut_par(index).internal.reset_recall();
            *potentials.get_mut_par(index) = CorticalAreaNeuronPotential::QUANT_ZERO;
        }
    }

    /// Empties what the slot's neuron before it left in the places that look back: its spike train, and the ring of delayed input on its
    /// way. A slot that is reused must not count as having fired, or receive, what the neuron before it did
    fn forget_history<NM: NMFeagiLegacyMemoryTrait>(
        &self,
        fires: &PastFires<'_, FIQ>,
        delayed: &RayonDelayedInputs<FIQ>,
        slot: FIQ::NeuronIndexCountQuant,
    ) where
        NM::MembranePotentialQuant: RayonInputSlotQuant,
    {
        let neuron = slot.quant_to_usize();
        // SAFETY: the neuron is one of this area's. In phase 1 only the area itself reads its own spike trains (its replay ran before, in
        // this task), and no other area reads them: a source with a twin is never a memory area (`memory_allocator.rs` refuses it). The
        // firing phase, which writes them, doesn't run now
        unsafe { fires.firing.forget_spike_train(&self.cortical_index, neuron) };
        if let Some(rings) = fires.table.cortical_lookups.get(self.cortical_index).and_then(|area| area.delayed_inputs) {
            // SAFETY: only phase 6 reads or writes a ring (`take_arriving`), and it doesn't run now. Rings are per neuron, the neuron is
            // one of this area's, and only this area's task touches its neurons in phase 1. Nothing else writes rings in phase 1:
            // phase 5 writes the input slots, not the rings, and layout changes happen between bursts
            unsafe { delayed.forget_neuron::<NM::MembranePotentialQuant>(rings, neuron) };
        }
    }

    /// The neuron fires in `MEMORY_FIRE_DELAY_BURSTS` bursts after the burst of its pattern. This runs at the start of the burst after
    /// the pattern, so one burst is already gone
    fn schedule_fire<NM: NMFeagiLegacyMemoryTrait>(&self, neurons: &MemoryNeuronData<FIQ, NM>, slot: FIQ::NeuronIndexCountQuant) {
        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(self.model_neuron_start + slot.quant_to_usize());
        // SAFETY: as in `clear_slot`
        unsafe { neurons.get_mut_par(index).internal.memory.schedule_fire(MEMORY_FIRE_DELAY_BURSTS - 1) };
    }

    /// One burst of this area: the pattern of the burst before, found or made, and its fire scheduled
    #[allow(clippy::too_many_arguments)]
    fn step<NM: NMFeagiLegacyMemoryTrait + NeuronCPUAreaState>(
        &mut self,
        fingerprints: &[FiringFingerprint],
        neurons: &MemoryNeuronData<FIQ, NM>,
        potentials: &MemoryPotentialData<FIQ, NM>,
        cortical: &MemoryCorticalData<FIQ, NM>,
        levels: &ModulationLevels<'_>,
        sources: &[RayonMemorySource<FIQ>],
        fires: &PastFires<'_, FIQ>,
        delayed: &RayonDelayedInputs<FIQ>,
        learned: &RayonLearnedMappings<FIQ>,
    ) where
        NM::MembranePotentialQuant: RayonInputSlotQuant,
    {
        let mut burst = BurstFingerprint::default();
        for input in &self.inputs {
            burst.add_source(input.key, fingerprints[input.source]);
        }
        let pattern = PatternWindow::new(&mut self.window, &mut self.window_position).push(burst);

        // Asked before the element is borrowed, as it reads the same element
        let table = &fires.table.cortical_lookups[self.cortical_index];
        let gate = MemoryGate {
            is_frozen: is_learning_frozen(table, cortical, levels),
            is_formation_blocked: MemoryModulation::of(levels.list(table.modulation).signals()).formation().is_closed(),
        };
        // SAFETY: every area has its own cortical element of the memory model (the allocator gives each its own index), and only this
        // area's task touches it in phase 1. Phase 2 reads it, but it doesn't run now
        let element = unsafe { cortical.get_mut_par(self.cortical_quant_index) };
        let RayonDataCorticalModelElement { properties, internal, .. } = element;
        let settings = properties.lifecycle_settings();

        // What the learned mappings noted in the burst before: the number of links of the sources, then the memories to keep
        if self.pattern_fires.is_empty() {
            self.count_again = false;
        } else {
            let high_water = internal.counters.slots_high_water as usize;
            let everything = core::mem::take(&mut self.count_again);
            learned.for_each_count(self.cortical_index, high_water, everything, |slot, count| self.write_inverse_count(neurons, slot_index::<FIQ>(slot), count));
        }

        self.removed.clear();
        let outcome = {
            let removed = &mut self.removed;
            let mut slots: SharedMemoryNeurons<'_, FIQ, NM> = SharedMemoryNeurons {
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
            if !gate.is_frozen {
                learned.for_each_long_term_note(self.cortical_index, |slot| {
                    memory.promote(slot_index::<FIQ>(slot));
                });
            }
            memory.step(pattern, &settings, gate, |gone| removed.push(gone))
        };
        let clock = internal.counters.clock;

        // A neuron that went takes what was meant for it, and what it collected, with it
        let area = &*self;
        area.removed.par_chunks(MEMORIES_PER_TASK).flatten_iter().for_each(|gone| {
            area.clear_slot(neurons, potentials, gone.slot);
            area.forget_history::<NM>(fires, delayed, gone.slot);
        });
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
                self.forget_history::<NM>(fires, delayed, slot);
                self.schedule_fire(neurons, slot);
                self.store_window(slot, sources, fires);
                if !self.pattern_fires.is_empty() {
                    // A new memory has no links, whatever the one before it in the slot had
                    self.write_inverse_count(neurons, slot, 0);
                    self.note_pattern_fire(neurons, clock, slot);
                }
            }
            MemoryStepOutcome::Matched(slot) => {
                self.schedule_fire(neurons, slot);
                if !self.pattern_fires.is_empty() {
                    self.note_pattern_fire(neurons, clock, slot);
                }
            }
            MemoryStepOutcome::NoPattern | MemoryStepOutcome::Blocked | MemoryStepOutcome::NoRoom => {}
        }
    }

    /// Notes that the memory in `slot` fires by its pattern in the next burst, whose clock is one more than `clock`
    fn note_pattern_fire<NM: NMFeagiLegacyMemoryTrait>(&mut self, neurons: &MemoryNeuronData<FIQ, NM>, clock: u32, slot: FIQ::NeuronIndexCountQuant) {
        let slots: SharedMemoryNeurons<'_, FIQ, NM> = SharedMemoryNeurons {
            neurons,
            start: self.model_neuron_start,
            slots: self.slots,
        };
        let birth = slots.neuron(slot).birth_number;
        let at = clock.wrapping_add(1);
        let length = self.pattern_fires.len();
        self.pattern_fires[at as usize % length] = PatternFire { clock: at, slot: slot.quant_to_usize() as u32, birth };
    }

    /// Plays what recently fired memory neurons saw into every twin: a neuron that fired `k` bursts before the last plays window position `k`.
    /// `clock` is the area clock before this burst; a reused slot must not play the previous neuron's fires.
    fn replay<Memory: NMFeagiLegacyMemoryTrait + NeuronCPUAreaState>(
        &mut self,
        ctx: &PhaseOneReads<'_, FIQ>,
        neurons: &MemoryNeuronData<FIQ, Memory>,
        cortical: &MemoryCorticalData<FIQ, Memory>,
    ) where
        RayonDataNeuronModelElement<Memory>: Sync,
    {
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let Some(element) = cortical.get(self.cortical_quant_index) else {
            return;
        };
        let counters = &element.internal.counters;
        let high_water = (counters.slots_high_water as usize).min(self.slots);
        if high_water == 0 {
            return;
        }
        let Some(fires) = ctx.fires.of(&self.cortical_index, high_water) else {
            return;
        };
        let clock = counters.clock;
        let slots: SharedMemoryNeurons<'_, FIQ, Memory> = SharedMemoryNeurons {
            neurons,
            start: self.model_neuron_start,
            slots: self.slots,
        };
        let RayonMemoryReplay {
            twins,
            blocks,
            first_free,
            first_of_slot,
            fired_slots,
            ..
        } = replay;
        let fired = write_wanted_in_parts(&mut fired_slots[..high_water], 0, &|slot: FIQ::NeuronIndexCountQuant| {
            let number = slot.quant_to_usize();
            let has_fired = fires.fired_newest(number) || fires.train(number).iter().any(|word| *word != 0);
            has_fired && slots.neuron(slot).is_in_use()
        });
        if fired == 0 {
            return;
        }
        let pool = ReplayPool::new(blocks, first_free, first_of_slot);
        let own = OwnFires { fires, slots: &fired_slots[..fired], depth: self.window.len() };
        twins.par_iter().enumerate().with_min_len((MEMORIES_PER_TASK / own.slots.len()).max(1)).for_each(|(place, twin)| {
            let Some(target) = ctx.fires.table.cortical_lookups.get(twin.twin) else {
                return;
            };
            // Once per twin and burst, not per neuron
            with_neuron_model!(
                target.neuron_model_quant_identifier,
                NM => play_into_twin::<FIQ, Memory, NM>(&pool, place as u8, &slots, &own, clock, target, ctx),
                _ => ()
            );
        });
    }

    /// Stores the new neuron's window in `slot` per twin and position (0 is oldest). The pool doubles when full.
    /// If it can't grow, the neuron stays without a replay.
    fn store_window(&mut self, slot: FIQ::NeuronIndexCountQuant, sources: &[RayonMemorySource<FIQ>], fires: &PastFires<'_, FIQ>) {
        let depth = self.window.len();
        let inputs = &self.inputs;
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let source_of = |twin: &RayonMemoryTwin<FIQ>| &sources[inputs[twin.input].source];
        let words_of = |twin: &RayonMemoryTwin<FIQ>| source_of(twin).engine_neurons.len().div_ceil(NEURONS_PER_GROUP) * depth;
        let mut rest = replay.fired_words.as_mut_slice();
        for twin in &replay.twins {
            let (packed, behind) = rest.split_at_mut(words_of(twin));
            rest = behind;
            let source = source_of(twin);
            let Some(fired) = fires.of(&source.cortical_index, source.engine_neurons.len()) else {
                packed.fill(0);
                continue;
            };
            packed.par_chunks_mut(depth).with_min_len(PACKED_WORDS_PER_TASK).enumerate().for_each(|(word, out)| {
                pack_fired(fired.newest[word], fired.trains_of_word(word), fired.words_per_neuron, out);
            });
        }
        loop {
            let RayonMemoryReplay {
                twins,
                blocks,
                first_free,
                first_of_slot,
                fired_words,
                fired_slots: _,
            } = &mut *replay;
            let mut pool = ReplayPool::new(blocks, first_free, first_of_slot);
            let mut rest = fired_words.as_slice();
            let is_stored = twins.iter().enumerate().all(|(place, twin)| {
                let (packed, behind) = rest.split_at(words_of(twin));
                rest = behind;
                (0..depth).all(|position| pool.store(slot, position as u16, place as u8, set_neurons(packed, position, depth)).is_ok())
            });
            if is_stored {
                return;
            }
            // `store` left the slot without any block. Grow, and store it all again
            let old_length = replay.blocks.len();
            let new_length = if old_length == 0 {
                let mut rest = replay.fired_words.as_slice();
                let mut needed = 0;
                for twin in &replay.twins {
                    let (packed, behind) = rest.split_at(words_of(twin));
                    rest = behind;
                    needed += (0..depth)
                        .map(|position| ReplayPool::<FIQ>::blocks_for(set_neurons::<FIQ::NeuronIndexCountQuant>(packed, position, depth).count()))
                        .sum::<usize>();
                }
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

    /// Makes room for what `store_window` packs: after a twin was added, the window got longer or a source got larger. Only between bursts
    pub(super) fn keep_fired_words(&mut self, sources: &[RayonMemorySource<FIQ>]) {
        let depth = self.window.len();
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let inputs = &self.inputs;
        let words = replay
            .twins
            .iter()
            .map(|twin| sources[inputs[twin.input].source].engine_neurons.len().div_ceil(NEURONS_PER_GROUP) * depth)
            .sum();
        if replay.fired_words.len() < words {
            replay.fired_words.resize(words, 0);
        }
    }

    /// After a load or an add: the index, the list and the counts from the neurons alone
    pub(super) fn rebuild<NM: NMFeagiLegacyMemoryTrait>(
        &mut self,
        neurons: &MemoryNeuronData<FIQ, NM>,
        counters: &mut MemoryCounters<NM::NeuronCount>,
    ) {
        let mut slots: SharedMemoryNeurons<'_, FIQ, NM> = SharedMemoryNeurons {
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

/// What phase 1 reads for the memory areas of every quantization, and the twins the replay writes
pub(super) struct PhaseOneReads<'a, FIQ: FeagiIndexQuantization> {
    pub(super) flags: &'a QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
    pub(super) fires: PastFires<'a, FIQ>,
    pub(super) all_potentials: &'a RayonDataNeuronMembranePotentialsCollection<FIQ>,
    pub(super) delayed: &'a RayonDelayedInputs<FIQ>,
    pub(super) learned: &'a RayonLearnedMappings<FIQ>,
    pub(super) levels: ModulationLevels<'a>,
}

/// The neurons a new window stores for one position, lowest first: the set bits of the packed words of one twin
fn set_neurons<N: QuantizedUnsignedIntegerTrait>(packed: &[u32], position: usize, depth: usize) -> impl Iterator<Item = N> + '_ {
    packed.chunks_exact(depth).enumerate().flat_map(move |(word, positions)| {
        let bits = positions[position];
        core::iter::successors((bits != 0).then_some(bits), |bits| Some(bits & (bits - 1)).filter(|rest| *rest != 0))
            .map(move |bits| N::quant_from_usize_unchecked(word * NEURONS_PER_GROUP + bits.trailing_zeros() as usize))
    })
}

/// What the neurons of a memory area did: the slots of those that can have fired within the window, and how far back it reaches
struct OwnFires<'a, N> {
    fires: AreaFires<'a>,
    slots: &'a [N],
    depth: usize,
}

/// Who fired in the bursts before, as the firing phase keeps it. Nobody writes it in phase 1. The fire flags of a source could be those of a
/// twin that another area writes to now
pub(super) struct PastFires<'a, FIQ: FeagiIndexQuantization> {
    pub(super) firing: &'a RayonFiring<FIQ>,
    pub(super) table: &'a RayonTableCorticalCollection<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> PastFires<'_, FIQ> {
    /// What the first `neurons` neurons of an area did
    fn of(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neurons: usize) -> Option<AreaFires<'_>> {
        let first_group = self.table.cortical_lookups.get(*area)?.first_group;
        Some(self.firing.area_fires(area, first_group, neurons))
    }
}

/// Plays the windows of the neurons of one memory area that fired, into one twin of neuron model `NM`
fn play_into_twin<FIQ: FeagiIndexQuantization, Memory: NMFeagiLegacyMemoryTrait, NM: RayonNeuronModel>(
    pool: &ReplayPool<'_, FIQ>,
    place: u8,
    slots: &SharedMemoryNeurons<'_, FIQ, Memory>,
    own: &OwnFires<'_, FIQ::NeuronIndexCountQuant>,
    clock: u32,
    target: &RayonTableCorticalElement<FIQ>,
    ctx: &PhaseOneReads<'_, FIQ>,
) {
    let potentials = NM::potentials(ctx.all_potentials);
    let force = |local: FIQ::NeuronIndexCountQuant| {
        let engine = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(target.engine_neuron_start.quant_to_usize() + local.quant_to_usize());
        let model = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(target.model_neuron_quant_start.quant_to_usize() + local.quant_to_usize());
        // SAFETY: a twin is written by one memory area only (the reshape step refuses a second one), which lists it once, and each twin of
        // an area is played by one task, so nobody else writes this neuron's flags or potential. Nobody reads them either: in phase 1 an
        // area reads fire flags only of its own neurons, and twins are never memory areas. Phases 2 to 6 don't run now
        unsafe {
            let flags = ctx.flags.get_mut_par(engine);
            // It fires with 1 whatever charge it holds, as in the previous engine
            if flags.force_to_fire() {
                *potentials.get_mut_par(model) = CorticalAreaNeuronPotential::QUANT_ONE;
            }
        }
    };
    // One after another, as two memories can have seen the same neuron, and only one task may write it
    for &slot in own.slots {
        let number = slot.quant_to_usize();
        let newest = own.fires.fired_newest(number);
        let train = SpikeTrain::new(own.fires.train(number));
        let neuron = slots.neuron(slot);
        pool.for_each_stored(slot, |burst, source, local| {
            let k = usize::from(burst);
            // The newest burst is in who fired, not in every area's trains
            let has_fired = if k == 0 { newest } else { k < own.depth && train.fired_ago(k as u32) };
            if source == place && has_fired && neuron.was_created_before(clock.wrapping_sub(k as u32)) {
                force(local);
            }
        });
    }
}

impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait + NeuronCPUAreaState> RayonMemoryVector<FIQ, NM>
where
    NM::MembranePotentialQuant: RayonInputSlotQuant,
    RayonDataNeuronModelElement<NM>: Send + Sync,
    RayonDataCorticalModelElement<NM>: Send + Sync,
{
    /// Phase 1 for the areas of this quantization
    pub(super) fn run_phase_1(
        &mut self,
        reads: &PhaseOneReads<'_, FIQ>,
        neurons: &MemoryNeuronData<FIQ, NM>,
        potentials: &MemoryPotentialData<FIQ, NM>,
        cortical: &MemoryCorticalData<FIQ, NM>,
        fingerprints: &[FiringFingerprint],
        sources: &[RayonMemorySource<FIQ>],
    ) {
        self.areas.par_iter_mut().for_each(|area| {
            // First, as the step can remove a neuron that fired in the burst before
            area.replay(reads, neurons, cortical);
            area.step(
                fingerprints,
                neurons,
                potentials,
                cortical,
                &reads.levels,
                sources,
                &reads.fires,
                reads.delayed,
                reads.learned,
            );
        });
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryAreas<FIQ> {
    /// Every memory area, of every quantization
    pub(super) fn all(&self) -> impl Iterator<Item = &RayonMemoryArea<FIQ>> {
        // Without `..`, so that the vector of another quantization has to be added here
        let Self {
            standard_32_bit,
            sources: _,
            fingerprints: _,
        } = self;
        standard_32_bit.areas.iter()
    }

    pub(super) fn all_mut(&mut self) -> impl Iterator<Item = &mut RayonMemoryArea<FIQ>> {
        let Self {
            standard_32_bit,
            sources: _,
            fingerprints: _,
        } = self;
        standard_32_bit.areas.iter_mut()
    }

    pub(super) fn find(&self, memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&RayonMemoryArea<FIQ>> {
        self.all().find(|area| area.cortical_index == memory)
    }

    pub(super) fn find_mut(&mut self, memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&mut RayonMemoryArea<FIQ>> {
        self.all_mut().find(|area| area.cortical_index == memory)
    }

    /// A memory area, with the sources all of them share
    pub(super) fn find_with_sources_mut(
        &mut self,
        memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Option<(&mut RayonMemoryArea<FIQ>, &[RayonMemorySource<FIQ>])> {
        let Self {
            standard_32_bit,
            sources,
            fingerprints: _,
        } = self;
        let area = standard_32_bit.areas.iter_mut().find(|area| area.cortical_index == memory)?;
        Some((area, sources))
    }

    /// The quantization of a memory area, which says where its neurons are
    pub(super) fn kind_of(&self, memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<NMFeagiLegacyMemoryQuantKind> {
        let Self {
            standard_32_bit,
            sources: _,
            fingerprints: _,
        } = self;
        let is_standard_32_bit = standard_32_bit.areas.iter().any(|area| area.cortical_index == memory);
        is_standard_32_bit.then_some(NMFeagiLegacyMemoryQuantKind::Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit))
    }

    /// Phase 2c: what fired in this burst, as one number per watched area. Phase 1 of the next burst reads it
    pub(super) fn run_phase_2c(
        &mut self,
        flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        neurons: &RayonDataNeuronModelCollection<FIQ>,
    ) {
        let Self { sources, fingerprints, .. } = self;
        let flags = flags.store().as_slice();
        let standard_32_bit = NMFeagiLegacyMemoryQuantStandard32Bit::neurons(neurons).store().as_slice();
        sources.par_iter().zip(fingerprints.par_iter_mut()).for_each(|(source, fingerprint)| {
            *fingerprint = match source.memory {
                None => source.fingerprint(flags, &ByPlace),
                Some((NMFeagiLegacyMemoryQuantKind::Standard32Bit(_), start)) => source.fingerprint(
                    flags,
                    &ByBirth::<NMFeagiLegacyMemoryQuantStandard32Bit> {
                        neurons: &standard_32_bit[start..],
                    },
                ),
            };
        });
    }

    /// Phase 1 of a burst, for the burst before. Takes the collections it reads and writes instead of the whole connectome. The learning
    /// switch of each area and what its modulators say make its gate
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_phase_1(
        &mut self,
        flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        firing: &RayonFiring<FIQ>,
        table: &RayonTableCorticalCollection<FIQ>,
        all_potentials: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
        neurons: &RayonDataNeuronModelCollection<FIQ>,
        cortical: &RayonDataCorticalModelCollection<FIQ>,
        delayed: &RayonDelayedInputs<FIQ>,
        learned: &RayonLearnedMappings<FIQ>,
        levels: ModulationLevels<'_>,
    ) {
        let Self {
            standard_32_bit,
            sources,
            fingerprints,
        } = self;
        let reads = PhaseOneReads {
            flags,
            fires: PastFires { firing, table },
            all_potentials,
            delayed,
            learned,
            levels,
        };
        if !standard_32_bit.areas.is_empty() {
            standard_32_bit.run_phase_1(
                &reads,
                NMFeagiLegacyMemoryQuantStandard32Bit::neurons(neurons),
                NMFeagiLegacyMemoryQuantStandard32Bit::potentials(all_potentials),
                NMFeagiLegacyMemoryQuantStandard32Bit::cortical_data(cortical),
                fingerprints,
                sources,
            );
        }
    }

    /// For checks: how many replay blocks a memory area holds, and how many of them are free. None if the area has no replay
    pub fn replay_blocks(&mut self, memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<(usize, usize)> {
        let replay = self.find_mut(memory)?.replay.as_mut()?;
        let total = replay.blocks.len();
        let pool = ReplayPool::new(&mut replay.blocks, &mut replay.first_free, &mut replay.first_of_slot);
        Some((total, pool.free_blocks() as usize))
    }

    /// After a memory area's properties changed: a new depth empties the window and lengthens spike trains if it grew.
    /// Memories of another depth stay but are never recognised; `memory_depth.rs` has the area forget them.
    pub(super) fn after_property_edit(
        &mut self,
        firing: &mut RayonFiring<FIQ>,
        cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        temporal_depth: NonZeroU16,
    ) {
        let Some((area, sources)) = self.find_with_sources_mut(cortical_index) else {
            return;
        };
        let depth = temporal_depth.get() as usize;
        if area.window.len() != depth {
            area.empty_window(depth);
        }
        area.keep_spike_trains(sources, firing, temporal_depth);
    }
}

impl<FIQ: FeagiIndexQuantization> RayonMemoryArea<FIQ> {
    /// Starts the window again, with this many bursts. What it held was seen with another depth or with other inputs, and a memory of both
    /// would be one of something that never happened
    pub(super) fn empty_window(&mut self, depth: usize) {
        self.window = vec![0; depth];
        self.window_position = PatternWindowPosition::default();
    }

    /// Has the firing phase keep spike trains as long as the window: of this area, and of each source that has a twin. With a window of one
    /// burst, who fired in the last burst is all it needs. Only between bursts
    pub(super) fn keep_spike_trains(&mut self, sources: &[RayonMemorySource<FIQ>], firing: &mut RayonFiring<FIQ>, depth: NonZeroU16) {
        self.keep_fired_words(sources);
        let Some(replay) = self.replay.as_ref() else {
            return;
        };
        let depth = usize::from(depth.get());
        if depth == 1 {
            return;
        }
        firing.keep_spike_trains(self.cortical_index, self.slots, depth);
        for twin in &replay.twins {
            let source = &sources[self.inputs[twin.input].source];
            firing.keep_spike_trains(source.cortical_index, source.engine_neurons.len(), depth);
        }
    }
}

//region Removing an area

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonMemoryAreas<FIQ> {
    /// If the area is the twin of a memory area
    pub(super) fn is_twin(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> bool {
        self.all().any(|memory| {
            memory
                .replay
                .as_ref()
                .is_some_and(|replay| replay.twins.iter().any(|twin| twin.twin == area))
        })
    }

    /// If a memory area watches the area
    pub(super) fn is_source(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> bool {
        self.sources.iter().any(|source| source.cortical_index == area)
    }

    /// Takes one input from a memory area, with the twins made for it. False if there is no such input, and then nothing changed. Only
    /// between bursts
    pub(super) fn remove_input(
        &mut self,
        memory: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> bool {
        let Some((area, sources)) = self.find_with_sources_mut(memory) else {
            return false;
        };
        let Some(input) = area.inputs.iter().position(|input| sources[input.source].cortical_index == source) else {
            return false;
        };
        area.remove_input(input);
        self.drop_unwatched_sources();
        true
    }

    /// A source nobody watches any more goes: from the last, so the places before it stay. `fingerprints` has the same place
    fn drop_unwatched_sources(&mut self) {
        for source in (0..self.sources.len()).rev() {
            if self.all().any(|memory| memory.inputs.iter().any(|input| input.source == source)) {
                continue;
            }
            self.sources.remove(source);
            self.fingerprints.remove(source);
            for memory in self.all_mut() {
                for input in memory.inputs.iter_mut().filter(|input| input.source > source) {
                    input.source -= 1;
                }
            }
        }
    }

    /// Takes an area out of everything memory keeps. A memory area goes with its inputs. A source goes from the inputs of the memory areas
    /// that watch it, with the twin made for each, and from `sources`. Only between bursts
    pub(super) fn remove_area(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) {
        let Self {
            standard_32_bit,
            sources: _,
            fingerprints: _,
        } = self;
        standard_32_bit.areas.retain(|memory| memory.cortical_index != area);
        if let Some(source) = self.sources.iter().position(|watched| watched.cortical_index == area) {
            for memory in self.all_mut() {
                if let Some(input) = memory.inputs.iter().position(|input| input.source == source) {
                    memory.remove_input(input);
                }
            }
        }
        self.drop_unwatched_sources();
    }

    /// After neurons were cut out: those of the areas behind them are `neurons.len()` earlier now. `model` is where they were among those
    /// of their quantization, if they were of a memory area. Only between bursts
    pub(super) fn move_places(&mut self, neurons: Range<usize>, model: Option<(NMFeagiLegacyMemoryQuantKind, Range<usize>)>) {
        let moved = neurons.len();
        let Self {
            standard_32_bit, sources, ..
        } = self;
        let kind = NMFeagiLegacyMemoryQuantKind::Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit);
        let cut_of_standard_32_bit = model.as_ref().filter(|(cut, _)| *cut == kind).map(|(_, range)| range);
        standard_32_bit.move_places(&neurons, cut_of_standard_32_bit);
        for source in sources.iter_mut() {
            if source.engine_neurons.start >= neurons.end {
                source.engine_neurons = source.engine_neurons.start - moved..source.engine_neurons.end - moved;
            }
            if let (Some((cut, range)), Some((kind, start))) = (&model, &mut source.memory) {
                if cut == kind && *start >= range.end {
                    *start -= range.len();
                }
            }
        }
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> RayonMemoryVector<FIQ, NM> {
    /// `cut` is what went among the neurons of this quantization
    fn move_places(&mut self, neurons: &Range<usize>, cut: Option<&Range<usize>>) {
        for memory in self.areas.iter_mut() {
            if memory.engine_neuron_start >= neurons.end {
                memory.engine_neuron_start -= neurons.len();
            }
            if let Some(cut) = cut {
                if memory.model_neuron_start >= cut.end {
                    memory.model_neuron_start -= cut.len();
                }
            }
        }
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonMemoryArea<FIQ> {
    /// Takes an input out, with the twins made for it. The blocks of a twin go back to the pool, and the twins behind it are one place
    /// down, in the list and in the blocks. Inputs behind it stay in the list, one place down. The window starts again
    fn remove_input(&mut self, place: usize) {
        self.inputs.remove(place);
        self.empty_window(self.window.len());
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let mut twin = 0;
        while twin < replay.twins.len() {
            if replay.twins[twin].input == place {
                replay.twins.remove(twin);
                ReplayPool::new(&mut replay.blocks, &mut replay.first_free, &mut replay.first_of_slot).remove_twin(twin as u8);
            } else {
                if replay.twins[twin].input > place {
                    replay.twins[twin].input -= 1;
                }
                twin += 1;
            }
        }
        if replay.twins.is_empty() {
            self.replay = None;
        }
    }
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn numbers_written_in_parts_are_the_wanted_ones_in_order() {
        for length in [0, 1, MEMORIES_PER_TASK, MEMORIES_PER_TASK + 1, 5 * MEMORIES_PER_TASK + 77] {
            for is_wanted in [|_| true, |_| false, |number| number % 3 == 0, |number| number > 9_000] {
                let is_wanted: fn(u32) -> bool = is_wanted;
                let mut out = vec![0; length];
                let written = write_wanted_in_parts(&mut out, 7, &is_wanted);
                assert!(out[..written]
                    .iter()
                    .copied()
                    .eq((7..7 + length as u32).filter(|number| is_wanted(*number))));
            }
        }
    }

    #[test]
    fn a_list_split_in_parts_keeps_the_same_entries_and_asks_once_for_each() {
        for length in [0, 1, MEMORIES_PER_TASK, MEMORIES_PER_TASK + 1, 5 * MEMORIES_PER_TASK + 77] {
            for stays in [
                |_| true,
                |_| false,
                |entry| entry % 3 == 0,
                |entry| entry % 3 != 0,
                |entry| entry < 9_000,
                |entry| entry > 9_000,
            ] {
                let stays: fn(usize) -> bool = stays;
                let asked: Vec<AtomicU32> = (0..length).map(|_| AtomicU32::new(0)).collect();
                let mut listed: Vec<usize> = (0..length).collect();
                let kept = keep_in_front_in_parts(&mut listed, &|entry| {
                    asked[entry].fetch_add(1, Ordering::Relaxed);
                    stays(entry)
                });
                assert!(asked.iter().all(|times| times.load(Ordering::Relaxed) == 1));
                assert!(listed[..kept].iter().all(|entry| stays(*entry)) && !listed[kept..].iter().any(|entry| stays(*entry)));
                listed.sort_unstable();
                assert!(listed.into_iter().eq(0..length), "every entry is still there once");
            }
        }
    }
}
