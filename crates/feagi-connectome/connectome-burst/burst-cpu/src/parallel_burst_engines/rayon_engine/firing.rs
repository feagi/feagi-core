//! The firing phase. Right after the neuron dynamics it works out, once for everyone, what the neurons did:
//! the visualization, and later the spike trains and the activity of whole areas. Amir, on 2026-12-20: "a
//! seperate phase, immediately following the neuron dynamics, to process those results for visualiztion, to
//! measure the activity for entire cortical areas (this is needed for some gating functionality), and to
//! compute spike trains". Design: `28-firing-phase-design.md`.
//!
//! Its loop goes over groups of 32 neurons of the same area. A group packs who fired into one word, which is
//! also its word of the visualization, and moves the spike train of each of its neurons on by one burst. No two
//! groups write to the same place.
//!
//! A spike train is kept only for areas something asked for, as far back as the one that asked furthest, in whole
//! words of 32 bursts.

use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::{SpikeTrain, BURSTS_PER_WORD};
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};
use rayon::slice::ParallelSlice;

/// The neurons of a group. Their bits make one 32-bit word
pub const NEURONS_PER_GROUP: usize = u32::BITS as usize;

/// Below this, splitting up the groups takes longer than what is done for each
const MIN_GROUPS_PER_TASK: usize = 128;

/// So many words of who fired are looked through at once, for 131,072 neurons. That takes about a microsecond, less than handing out tasks
const FIRED_WORDS_PER_TASK: usize = 4096;

create_wrapped_quantized_unsigned_integer!(
    /// Index of a group of neurons, over all areas
    pub NeuronGroupIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Index of a word of the spike trains of all areas
    pub SpikeTrainWordIndex
);

/// Where the spike trains of an area are, neuron after neuron
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpikeTrainPlace {
    first_word: usize,
    words_per_neuron: usize,
    neurons: usize,
}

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
#[derive(Clone)]
pub struct RayonFiring<FIQ: FeagiIndexQuantization> {
    /// The loop of the phase. The groups of an area follow each other
    groups: QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, NeuronGroup<FIQ>>,
    /// Who fired in the burst that ran last, one word per group. Bit `i` is the group's neuron `i`. Bits past
    /// its last neuron are 0
    fired: QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, u32>,
    /// By engine cortical index. None for areas without spike trains
    train_places: Vec<Option<SpikeTrainPlace>>,
    /// Area after area, without gaps
    train_words: QuantIndexedVector<SpikeTrainWordIndex<u64>, u32>,
    /// Since the genome was loaded, the current one included. Stops at the highest number
    bursts_recorded: u32,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonFiring<FIQ> {
    fn default() -> Self {
        Self {
            groups: QuantIndexedVector::default(),
            fired: QuantIndexedVector::default(),
            train_places: vec![],
            train_words: QuantIndexedVector::default(),
            bursts_recorded: 0,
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
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        number_groups: usize,
        engine_end: usize,
        number_neurons: usize,
    ) {
        if let Some(place) = self.train_places.get_mut(area.quant_to_usize()).filter(|place| place.is_some()) {
            *place = None;
            self.lay_out_trains(self.train_places.clone());
        }
        let groups = first_group.quant_to_usize()..first_group.quant_to_usize() + number_groups;
        self.groups.store_mut().drain(groups.clone());
        self.fired.store_mut().drain(groups);
        for group in self.groups.store_mut().iter_mut() {
            if group.first_neuron.quant_to_usize() >= engine_end {
                group.first_neuron = EngineNeuronIndex::quant_from_usize_unchecked(group.first_neuron.quant_to_usize() - number_neurons);
            }
        }
    }

    /// Keeps spike trains of an area that reach back at least `bursts`. What they hold already stays: a train
    /// that gets longer reads as silent where it reached no further before. Only between bursts
    pub(super) fn keep_spike_trains(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: usize,
        bursts: usize,
    ) {
        let words_per_neuron = bursts.div_ceil(BURSTS_PER_WORD);
        let index = area.quant_to_usize();
        if self.train_places.len() <= index {
            self.train_places.resize(index + 1, None);
        }
        if bursts > self.spike_train_bursts(&area) {
            let mut places = self.train_places.clone();
            places[index] = Some(SpikeTrainPlace { first_word: 0, words_per_neuron, neurons });
            self.lay_out_trains(places);
        }
    }

    /// Has the spike trains of an area say that none of its neurons ever fired. Does nothing for an area without. Only between bursts
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn silence_spike_trains(&mut self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) {
        if let Some(place) = self.train_places.get(area.quant_to_usize()).copied().flatten() {
            let words = place.first_word..place.first_word + place.neurons * place.words_per_neuron;
            self.train_words.store_mut()[words].fill(0);
        }
    }

    /// Puts the trains of all areas next to each other again, taking over what each neuron's train held
    fn lay_out_trains(&mut self, mut places: Vec<Option<SpikeTrainPlace>>) {
        let mut words = vec![];
        for (index, place) in places.iter_mut().enumerate() {
            let Some(place) = place else { continue };
            let old = self.train_places.get(index).copied().flatten();
            let first_word = words.len();
            for neuron in 0..place.neurons {
                let held = old.map_or(&[][..], |old| &self.train_words.store()[old.first_word + neuron * old.words_per_neuron..][..old.words_per_neuron]);
                words.extend(held.iter().copied().chain(core::iter::repeat(0)).take(place.words_per_neuron));
            }
            place.first_word = first_word;
        }
        self.train_places = places;
        self.train_words = QuantIndexedVector::from_vec(words);
    }

    /// The first neuron of an area that fired in the burst that ran last, by its index in the area. None if none did. Stops at the first,
    /// so an area that stays silent takes longest
    pub(super) fn first_fired(&self, first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, number_neurons: usize) -> Option<usize> {
        let first_group = first_group.quant_to_usize();
        let words = &self.fired.store()[first_group..first_group + number_neurons.div_ceil(NEURONS_PER_GROUP)];
        let first_in = |words: &[u32]| words.iter().position(|word| *word != 0);
        let group = if words.len() <= FIRED_WORDS_PER_TASK {
            first_in(words)
        } else {
            let tasks = words.par_chunks(FIRED_WORDS_PER_TASK).enumerate();
            tasks.find_map_first(|(task, words)| first_in(words).map(|word| task * FIRED_WORDS_PER_TASK + word))
        }?;
        Some(group * NEURONS_PER_GROUP + words[group].trailing_zeros() as usize)
    }

    /// What the phase holds, in bytes: groups, who fired in each, and the words of the spike trains
    pub(super) fn bytes_held(&self) -> usize {
        self.groups.len() * core::mem::size_of::<NeuronGroup<FIQ>>()
            + self.fired.len() * core::mem::size_of::<u32>()
            + self.train_words.len() * core::mem::size_of::<u32>()
    }

    /// What a new area of `neurons` neurons adds in groups and the words of who fired
    pub(super) fn bytes_of_groups(neurons: usize) -> usize {
        neurons.div_ceil(NEURONS_PER_GROUP) * (core::mem::size_of::<NeuronGroup<FIQ>>() + core::mem::size_of::<u32>())
    }

    /// The spike train of a neuron, by its index in its area. The area must have them
    pub(super) fn spike_train(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) -> SpikeTrain<'_> {
        let place = self.train_places[area.quant_to_usize()].expect("spike trains are kept for every area something reads them of");
        SpikeTrain::new(&self.train_words.store()[place.first_word + neuron * place.words_per_neuron..][..place.words_per_neuron])
    }

    /// The spike train of a neuron, by its index in its area, or an empty one if nothing asked for trains of its area.
    /// The neuron dynamics read their own through this
    pub(super) fn spike_train_or_empty(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) -> SpikeTrain<'_> {
        match self.train_places.get(area.quant_to_usize()).copied().flatten() {
            Some(place) => SpikeTrain::new(&self.train_words.store()[place.first_word + neuron * place.words_per_neuron..][..place.words_per_neuron]),
            None => SpikeTrain::new(&[]),
        }
    }

    /// Empties the spike train of one neuron, by its index in its area, so a neuron that takes its place doesn't read as having fired when
    /// the one before did. Does nothing for an area without trains. Only in phase 1, which writes no trains otherwise
    ///
    /// # Safety
    /// Nothing may read or write the train of this neuron at the same time. In phase 1 that holds for a memory area's own neurons: only the
    /// area itself reads the trains of its own neurons, its replay ran before in the same task, and a source with a twin is never a memory
    /// area (`memory_allocator.rs` refuses it), so no other area reads them. The firing phase, which writes them, doesn't run now
    pub(super) unsafe fn forget_spike_train(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) {
        let Some(place) = self.train_places.get(area.quant_to_usize()).copied().flatten() else {
            return;
        };
        if neuron >= place.neurons {
            return;
        }
        let first = place.first_word + neuron * place.words_per_neuron;
        for word in first..first + place.words_per_neuron {
            // SAFETY: the words of a neuron belong to it only, and the caller makes sure nothing else reads or writes them
            unsafe { *self.train_words.get_mut_par(SpikeTrainWordIndex::quant_from_usize_unchecked(word)) = 0 };
        }
    }

    /// Every group in the order of the loop, as its area, first neuron and number of neurons, and how many words of who fired there are
    #[cfg(test)]
    pub(super) fn groups_for_tests(&self) -> (Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, usize, usize)>, usize) {
        let groups = self.groups.iter().map(|group| (group.area, group.first_neuron.quant_to_usize(), usize::from(group.number_neurons))).collect();
        (groups, self.fired.len())
    }

    /// Every word of every spike train and the words in the places of the trains, counted
    #[cfg(test)]
    pub(super) fn words_for_tests(&self) -> usize {
        self.train_words.len()
    }

    /// The neurons of an area that fired `age` bursts before the newest one, by index in the area, lowest first. Only the first `neurons`
    /// are looked at. The newest burst comes from who fired, older ones from the spike trains. Without trains that reach so far back, the
    /// area counts as silent then
    pub(super) fn fired_neurons(
        &self,
        area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        neurons: usize,
        age: usize,
    ) -> FiredNeurons<'_> {
        if age == 0 {
            let first = first_group.quant_to_usize();
            let words = &self.fired.store()[first..first + neurons.div_ceil(NEURONS_PER_GROUP)];
            return FiredNeurons::InWords { words, neurons, word: 0, bits: words.first().copied().unwrap_or(0) };
        }
        match self.train_places.get(area.quant_to_usize()).copied().flatten() {
            Some(place) if age < place.words_per_neuron * BURSTS_PER_WORD => FiredNeurons::InTrains {
                words: &self.train_words.store()[place.first_word..place.first_word + place.neurons * place.words_per_neuron],
                words_per_neuron: place.words_per_neuron,
                neurons: neurons.min(place.neurons),
                age,
                next: 0,
            },
            _ => FiredNeurons::None,
        }
    }

    /// If spike trains are kept for any area
    pub(super) fn keeps_any_spike_trains(&self) -> bool {
        !self.train_words.is_empty()
    }

    /// If spike trains are kept for an area
    #[cfg(test)]
    pub(super) fn has_spike_trains(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> bool {
        self.train_places.get(area.quant_to_usize()).is_some_and(Option::is_some)
    }

    /// How many bursts back the spike trains of an area reach. 0 for an area without them
    pub(super) fn spike_train_bursts(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> usize {
        self.train_places
            .get(area.quant_to_usize())
            .copied()
            .flatten()
            .map_or(0, |place| place.words_per_neuron * BURSTS_PER_WORD)
    }

    /// How many bursts this phase ran since the genome was loaded, the current one included. A spike train
    /// holds no fire from before it was kept, so nothing older than this is in any of them
    pub(super) fn bursts_recorded(&self) -> u32 {
        self.bursts_recorded
    }

    /// Who fired in the burst that ran last, by group
    pub(super) fn fired(&self) -> &QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, u32> {
        &self.fired
    }

    /// The phase. `places` gives an area's first group, and where that goes in the visualization if its neurons
    /// are shown one by one. The visualization is written if one is due
    pub(super) fn record(
        &mut self,
        neuron_flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        visualization: Option<VisualizationBytes>,
        places: impl Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> (NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, Option<usize>) + Sync,
    ) {
        self.bursts_recorded = self.bursts_recorded.saturating_add(1);
        let neuron_flags = neuron_flags.store().as_slice();
        let (train_places, train_words) = (&self.train_places, &self.train_words);
        self.fired.rayon_iter_mut().zip(self.groups.rayon_iter()).with_min_len(MIN_GROUPS_PER_TASK).enumerate().for_each(
            |(index, (fired, group))| {
                let first = group.first_neuron.quant_to_usize();
                let neurons = &neuron_flags[first..first + usize::from(group.number_neurons)];
                *fired = neurons.iter().enumerate().fold(0, |bits, (bit, flags)| bits | (u32::from(flags.scratch_is_firing()) << bit));
                let (first_group, visualization_start) = places(&group.area);
                let place_in_area = index - first_group.quant_to_usize();
                if let Some((bytes, start)) = visualization.zip(visualization_start) {
                    // SAFETY: every group of an area has four bytes of its own there
                    unsafe { bytes.write(start + place_in_area * 4, *fired) };
                }
                if let Some(place) = train_places.get(group.area.quant_to_usize()).copied().flatten() {
                    let first_neuron = place_in_area * NEURONS_PER_GROUP;
                    for neuron in 0..usize::from(group.number_neurons) {
                        let start = place.first_word + (first_neuron + neuron) * place.words_per_neuron;
                        let mut carry = *fired >> neuron & 1;
                        for word in start..start + place.words_per_neuron {
                            // SAFETY: the words of a neuron belong to its group only
                            let word = unsafe { train_words.get_mut_par(SpikeTrainWordIndex::quant_from_usize_unchecked(word)) };
                            let next_carry = *word >> (BURSTS_PER_WORD - 1);
                            *word = (*word << 1) | carry;
                            carry = next_carry;
                        }
                    }
                }
            },
        );
    }
}

/// What [`RayonFiring::fired_neurons`] gives: indexes in the area, lowest first
pub(super) enum FiredNeurons<'a> {
    /// From who fired in the newest burst, one bit per neuron
    InWords {
        words: &'a [u32],
        neurons: usize,
        word: usize,
        /// What is left of the current word
        bits: u32,
    },
    /// From the spike trains, one bit of each neuron's train
    InTrains {
        words: &'a [u32],
        words_per_neuron: usize,
        neurons: usize,
        age: usize,
        next: usize,
    },
    None,
}

impl Iterator for FiredNeurons<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        match self {
            Self::InWords { words, neurons, word, bits } => loop {
                if *bits != 0 {
                    let neuron = *word * NEURONS_PER_GROUP + bits.trailing_zeros() as usize;
                    *bits &= *bits - 1;
                    // Bits past the last neuron of an area are never set, but fewer may be asked for
                    return (neuron < *neurons).then_some(neuron as u32);
                }
                *word += 1;
                *bits = *words.get(*word)?;
            },
            Self::InTrains { words, words_per_neuron, neurons, age, next } => {
                while *next < *neurons {
                    let neuron = *next;
                    *next += 1;
                    let train = SpikeTrain::new(&words[neuron * *words_per_neuron..][..*words_per_neuron]);
                    if train.fired_ago(*age) {
                        return Some(neuron as u32);
                    }
                }
                None
            }
            Self::None => None,
        }
    }
}
