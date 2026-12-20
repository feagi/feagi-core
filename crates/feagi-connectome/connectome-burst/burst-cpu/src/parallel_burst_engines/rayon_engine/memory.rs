//! Phase 1 of a burst: the memory areas look at what their sources fired in the burst before. One
//! fingerprint per watched source, then one task per memory area that finds or makes the neuron of the pattern and schedules its fire.
//! Everything an area does is on data it owns, or on the neurons and counters of its own slots, so no order of areas or threads changes
//! a result

use crate::parallel_burst_engines::rayon_engine::connectome::{RayonDataCorticalModelElement, RayonDataNeuronModelElement};
use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{
    MemoryArea, MemoryCounters, MemoryGate, MemoryNeuron, MemoryNeuronRemoved, MemoryNeuronSlots, MemoryStepOutcome, MEMORY_FIRE_DELAY_BURSTS,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{
    BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition, SourceKey,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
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
}

/// Everything the engine keeps for memory areas, besides the neurons themselves
pub struct RayonMemoryAreas<FIQ: FeagiIndexQuantization> {
    pub(super) areas: Vec<RayonMemoryArea<FIQ>>,
    /// Each watched area once, whoever watches it
    pub(super) sources: Vec<RayonMemorySource<FIQ>>,
    /// One per source, of the burst before. Always as long as `sources`
    pub(super) fingerprints: Vec<FiringFingerprint>,
    /// Before the first burst there is nothing to remember
    pub(super) has_run_burst: bool,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonMemoryAreas<FIQ> {
    fn default() -> Self {
        Self {
            areas: Vec::new(),
            sources: Vec::new(),
            fingerprints: Vec::new(),
            has_run_burst: false,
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
    fn step<G>(
        &mut self,
        fingerprints: &[FiringFingerprint],
        neurons: &MemoryNeuronData<FIQ>,
        potentials: &MemoryPotentialData<FIQ>,
        cortical: &MemoryCorticalData<FIQ>,
        gate_of: &G,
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
        match outcome {
            MemoryStepOutcome::Created(slot) => {
                // A reused slot must not recall with the charge of the neuron before
                self.clear_slot(neurons, potentials, slot);
                self.schedule_fire(neurons, slot);
            }
            MemoryStepOutcome::Matched(slot) => self.schedule_fire(neurons, slot),
            MemoryStepOutcome::NoPattern | MemoryStepOutcome::Blocked | MemoryStepOutcome::NoRoom => {}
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

impl<FIQ: FeagiIndexQuantization> RayonMemoryAreas<FIQ> {
    /// Phase 1 of a burst, for the burst before. Takes the collections it reads and writes instead of the whole connectome, and the gate as
    /// a function of the area, as the modulation types come with the shared foundation. The learning switch of each area is added to the
    /// gate inside
    ///
    /// Two steps, the first finished for all sources before the second starts: the second changes the birth numbers the first reads
    pub(super) fn run_phase_1<G>(
        &mut self,
        flags: &QuantIndexedVector<connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        neurons: &MemoryNeuronData<FIQ>,
        potentials: &MemoryPotentialData<FIQ>,
        cortical: &MemoryCorticalData<FIQ>,
        gate_of: G,
    ) where
        G: Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> MemoryGate + Sync,
    {
        let Self {
            areas,
            sources,
            fingerprints,
            has_run_burst,
        } = self;
        if !*has_run_burst || areas.is_empty() {
            return;
        }

        // Step 1: only reads neurons and flags
        let flags = flags.store().as_slice();
        let memory_neurons = neurons.store().as_slice();
        sources
            .par_iter()
            .zip(fingerprints.par_iter_mut())
            .for_each(|(source, fingerprint)| *fingerprint = source.fingerprint(flags, memory_neurons));

        // Step 2: one task per area, each writing only what it owns
        let fingerprints = fingerprints.as_slice();
        areas
            .par_iter_mut()
            .for_each(|area| area.step(fingerprints, neurons, potentials, cortical, &gate_of));
    }

    /// Called after phase 2 of every burst: from now on there is a burst to remember
    pub(super) fn note_burst_ran(&mut self) {
        self.has_run_burst = true;
    }

    /// After the properties of a memory area were replaced. A new temporal depth gives the window the new length, and it starts empty,
    /// as the bursts it held were seen with another depth. Everything else is read from the properties in every step.
    // TODO remove the neurons whose patterns have another depth
    pub(super) fn after_property_edit(&mut self, cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, temporal_depth: NonZeroU16) {
        let Some(area) = self.areas.iter_mut().find(|area| area.cortical_index == cortical_index) else {
            return;
        };
        let depth = temporal_depth.get() as usize;
        if area.window.len() != depth {
            area.window = vec![0; depth];
            area.window_position = PatternWindowPosition::default();
        }
    }
}
