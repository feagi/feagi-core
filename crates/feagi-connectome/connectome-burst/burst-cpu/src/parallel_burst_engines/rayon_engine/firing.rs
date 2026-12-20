//! The firing phase. Right after the neuron dynamics it works out, once for everyone, what the neurons did:
//! the visualization, and later the spike trains and the activity of whole areas. Amir, on 2026-12-20: "a
//! seperate phase, immediately following the neuron dynamics, to process those results for visualiztion, to
//! measure the activity for entire cortical areas (this is needed for some gating functionality), and to
//! compute spike trains". Design: `28-firing-phase-design.md`.
//!
//! Its loop goes over groups of 32 neurons of the same area. A group packs who fired into one word, which is
//! also its word of the visualization. No two groups write to the same place.

use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};

/// The neurons of a group. Their bits make one 32-bit word
pub const NEURONS_PER_GROUP: usize = u32::BITS as usize;

/// Below this, splitting up the groups takes longer than what is done for each
const MIN_GROUPS_PER_TASK: usize = 128;

create_wrapped_quantized_unsigned_integer!(
    /// Index of a group of neurons, over all areas
    pub NeuronGroupIndex
);

/// A group of up to 32 neurons, which never spans two areas
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeuronGroup<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Its first one. The others follow
    pub first_neuron: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
    /// 1 to 32
    pub number_neurons: u8,
}

/// What neurons did, by group of 32
pub struct RayonFiring<FIQ: FeagiIndexQuantization> {
    /// The loop of the phase. The groups of an area follow each other
    groups: QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, NeuronGroup<FIQ>>,
    /// Who fired in the burst that ran last, one word per group. Bit `i` is the group's neuron `i`. Bits past
    /// its last neuron are 0
    fired: QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, u32>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonFiring<FIQ> {
    fn default() -> Self {
        Self {
            groups: QuantIndexedVector::default(),
            fired: QuantIndexedVector::default(),
        }
    }
}

/// Where the firing phase writes the visualization of a group: the start of its four bytes. A raw pointer, as
/// groups write next to each other in parallel
#[derive(Clone, Copy)]
pub(super) struct VisualizationBytes(*mut u8, usize);

// SAFETY: every group writes its own bytes, and nothing reads them while the phase runs
unsafe impl Send for VisualizationBytes {}
unsafe impl Sync for VisualizationBytes {}

impl VisualizationBytes {
    pub(super) fn new(bytes: &mut [u8]) -> Self {
        Self(bytes.as_mut_ptr(), bytes.len())
    }

    /// The lowest byte first, so that neuron `i` is bit `i % 8` of byte `i / 8` on any platform.
    ///
    /// # Safety
    /// No two calls in parallel for the same `start`
    unsafe fn write(&self, start: usize, word: u32) {
        assert!(start + 4 <= self.1, "the visualization has room for every area");
        core::ptr::copy_nonoverlapping(word.to_le_bytes().as_ptr(), self.0.add(start), 4);
    }
}

impl<FIQ: FeagiIndexQuantization> RayonFiring<FIQ> {
    /// Adds the groups of an area, and gives the first. None if they can't be indexed, in which case nothing
    /// changed. Only between bursts
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn add_area(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: core::ops::Range<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
    ) -> Option<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>> {
        let (start, end) = (neurons.start.quant_to_usize(), neurons.end.quant_to_usize());
        let first_group = self.groups.len();
        let number_groups = (end - start).div_ceil(NEURONS_PER_GROUP);
        if first_group.checked_add(number_groups)? > NeuronGroupIndex::<FIQ::NeuronIndexCountQuant>::QUANT_MAX_USIZE {
            return None;
        }
        for group in 0..number_groups {
            let first_neuron = start + group * NEURONS_PER_GROUP;
            let number_neurons = (end - first_neuron).min(NEURONS_PER_GROUP) as u8;
            self.groups
                .push(NeuronGroup {
                    area,
                    first_neuron: EngineNeuronIndex::quant_from_usize_unchecked(first_neuron),
                    number_neurons,
                })
                .ok()?;
            self.fired.push(0).ok()?;
        }
        Some(NeuronGroupIndex::quant_from_usize_unchecked(first_group))
    }

    /// Cuts out the groups of an area, which has `number_neurons` neurons ending at `engine_end`. Those behind it
    /// move up, and so do their neurons. Only between bursts
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn remove_area(
        &mut self,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        number_groups: usize,
        engine_end: usize,
        number_neurons: usize,
    ) {
        let groups = first_group.quant_to_usize()..first_group.quant_to_usize() + number_groups;
        self.groups.store_mut().drain(groups.clone());
        self.fired.store_mut().drain(groups);
        for group in self.groups.store_mut().iter_mut() {
            if group.first_neuron.quant_to_usize() >= engine_end {
                group.first_neuron = EngineNeuronIndex::quant_from_usize_unchecked(group.first_neuron.quant_to_usize() - number_neurons);
            }
        }
    }

    /// Who fired in the burst that ran last, by group
    pub(super) fn fired(&self) -> &QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, u32> {
        &self.fired
    }

    /// The phase. `visualization_start` gives where an area's first group goes in the visualization, if its
    /// neurons are shown one by one and a visualization is due
    pub(super) fn record(
        &mut self,
        neuron_flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        visualization: Option<VisualizationBytes>,
        visualization_start: impl Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<(usize, NeuronGroupIndex<FIQ::NeuronIndexCountQuant>)>
            + Sync,
    ) {
        let neuron_flags = neuron_flags.store().as_slice();
        self.fired
            .rayon_iter_mut()
            .zip(self.groups.rayon_iter())
            .with_min_len(MIN_GROUPS_PER_TASK)
            .enumerate()
            .for_each(|(index, (fired, group))| {
                let first = group.first_neuron.quant_to_usize();
                let neurons = &neuron_flags[first..first + usize::from(group.number_neurons)];
                *fired = neurons
                    .iter()
                    .enumerate()
                    .fold(0, |bits, (bit, flags)| bits | (u32::from(flags.scratch_is_firing()) << bit));
                if let Some((bytes, (start, first_group))) = visualization.zip(visualization_start(&group.area)) {
                    let place = start + (index - first_group.quant_to_usize()) * 4;
                    // SAFETY: every group of an area has four bytes of its own there
                    unsafe { bytes.write(place, *fired) };
                }
            });
    }
}
