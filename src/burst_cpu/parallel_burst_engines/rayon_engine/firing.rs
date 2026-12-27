//! The firing phase, right after neuron dynamics: visualization, spike trains and area activity, in groups of 32 neurons of one area.
//! Spike trains are kept only for areas that asked, in whole words of 32 bursts, as far back as the longest ask.

use crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::{SpikeTrain, BURSTS_PER_WORD as WORD_BURSTS};
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::create_wrapped_quantized_unsigned_integer;
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use rayon::slice::{ParallelSlice, ParallelSliceMut};

const BURSTS_PER_WORD: usize = WORD_BURSTS as usize;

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
    /// By engine cortical index: how many neurons of the area fired. Counted only in a burst that has a visualization
    /// due or modulators, which are all that read it. After another burst it is still that of the last one counted
    activity: Vec<FIQ::NeuronIndexCountQuant>,
    /// By engine cortical index. None for areas without spike trains
    train_places: Vec<Option<SpikeTrainPlace>>,
    /// Area after area, without gaps
    train_words: QuantIndexedVector<SpikeTrainWordIndex<u64>, u32>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonFiring<FIQ> {
    fn default() -> Self {
        Self {
            groups: QuantIndexedVector::default(),
            fired: QuantIndexedVector::default(),
            activity: vec![],
            train_places: vec![],
            train_words: QuantIndexedVector::default(),
        }
    }
}

/// Counts who fired in an area that shows every neuron and writes it, four bytes per group. The lowest byte first, so
/// that neuron `i` is bit `i % 8` of byte `i / 8` on any platform
fn write_and_count_fired_words(bytes: &mut [u8], words: &[u32]) -> usize {
    let write = |(bytes, word): (&mut [u8], &u32)| {
        bytes.copy_from_slice(&word.to_le_bytes());
        word.count_ones() as usize
    };
    if words.len() <= MIN_GROUPS_PER_TASK {
        bytes.chunks_mut(4).zip(words).map(write).sum()
    } else {
        bytes
            .par_chunks_mut(4)
            .zip(words.par_iter())
            .with_min_len(MIN_GROUPS_PER_TASK)
            .map(write)
            .sum()
    }
}

/// Counts who fired in words of which nothing is written. In one thread, as counting a million neurons takes less than
/// handing out tasks
fn count_fired_words(words: &[u32]) -> usize {
    words.iter().map(|word| word.count_ones() as usize).sum()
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
        let index = area.quant_to_usize();
        if self.activity.len() <= index {
            self.activity.resize(index + 1, FIQ::NeuronIndexCountQuant::QUANT_ZERO);
        }
        self.activity[index] = FIQ::NeuronIndexCountQuant::QUANT_ZERO;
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
        if let Some(activity) = self.activity.get_mut(area.quant_to_usize()) {
            *activity = FIQ::NeuronIndexCountQuant::QUANT_ZERO;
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

    /// What the phase holds, in bytes: groups, who fired in each, the activity of each area and the words of the spike trains
    pub(super) fn bytes_held(&self) -> usize {
        self.groups.len() * core::mem::size_of::<NeuronGroup<FIQ>>()
            + self.fired.len() * core::mem::size_of::<u32>()
            + self.activity.len() * core::mem::size_of::<FIQ::NeuronIndexCountQuant>()
            + self.train_words.len() * core::mem::size_of::<u32>()
    }

    /// What a new area of `neurons` neurons adds in groups and the words of who fired
    pub(super) fn bytes_of_groups(neurons: usize) -> usize {
        neurons.div_ceil(NEURONS_PER_GROUP) * (core::mem::size_of::<NeuronGroup<FIQ>>() + core::mem::size_of::<u32>())
    }

    /// The spike train of a neuron, by its index in its area. The area must have them
    pub(super) fn spike_train(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) -> SpikeTrain<'_> {
        let (words, width) = self.area_spike_trains(area);
        SpikeTrain::new(&words[neuron * width..][..width])
    }

    /// The words of the spike trains of an area, from its first neuron on, and how many each neuron has. The area must
    /// have them
    pub(super) fn area_spike_trains(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> (&[u32], usize) {
        let place = self.train_places[area.quant_to_usize()].expect("spike trains are kept for every area something reads them of");
        (&self.train_words.store()[place.first_word..], place.words_per_neuron)
    }

    /// The spike train of a neuron, by its index in its area, or an empty one if nothing asked for trains of its area.
    /// The neuron dynamics read their own through this
    pub(super) fn spike_train_or_empty(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) -> SpikeTrain<'_> {
        match self.train_places.get(area.quant_to_usize()).copied().flatten() {
            Some(place) => SpikeTrain::new(&self.train_words.store()[place.first_word + neuron * place.words_per_neuron..][..place.words_per_neuron]),
            None => SpikeTrain::new(&[]),
        }
    }

    /// Empties one neuron's spike train so a successor doesn't read as fired; no-op without trains.
    /// # Safety
    /// Only in phase 1, when nothing else reads or writes this neuron's train (true for a memory area's own neurons).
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

    /// What the first `neurons` neurons of an area did: who fired last, and their spike trains if it has any
    pub(super) fn area_fires(
        &self,
        area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        neurons: usize,
    ) -> AreaFires<'_> {
        let first = first_group.quant_to_usize();
        let newest = &self.fired.store()[first..first + neurons.div_ceil(NEURONS_PER_GROUP)];
        let (trains, words_per_neuron) = match self.train_places.get(area.quant_to_usize()).copied().flatten() {
            Some(place) => {
                let words = neurons.min(place.neurons) * place.words_per_neuron;
                (&self.train_words.store()[place.first_word..place.first_word + words], place.words_per_neuron)
            }
            None => (&[][..], 0),
        };
        AreaFires { newest, trains, words_per_neuron }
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

    /// Who fired in the burst that ran last, by group
    #[cfg(test)]
    pub(super) fn fired(&self) -> &QuantIndexedVector<NeuronGroupIndex<FIQ::NeuronIndexCountQuant>, u32> {
        &self.fired
    }

    /// How many neurons of an area fired in the burst that ran last
    pub(super) fn activity<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, area: EngineCorticalIndex<Q>) -> FIQ::NeuronIndexCountQuant {
        self.activity.get(area.quant_to_usize()).copied().unwrap_or(FIQ::NeuronIndexCountQuant::QUANT_ZERO)
    }

    /// One area of the phase's walk over the areas: counts who fired in it and, given `bytes`, writes who did into them.
    /// The walk takes every area in every burst, once who fired is recorded
    pub(super) fn count_area(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        number_neurons: usize,
        bytes: Option<&mut [u8]>,
    ) {
        let first = first_group.quant_to_usize();
        let words = &self.fired.store()[first..first + number_neurons.div_ceil(NEURONS_PER_GROUP)];
        let count = match bytes {
            Some(bytes) => write_and_count_fired_words(bytes, words),
            None => count_fired_words(words),
        };
        // At most the neurons of the area, which this type counts
        self.activity[area.quant_to_usize()] = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(count);
    }

    /// The phase. `first_group_of` gives an area's first group
    pub(super) fn record(
        &mut self,
        neuron_flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
        first_group_of: impl Fn(&EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> NeuronGroupIndex<FIQ::NeuronIndexCountQuant> + Sync,
    ) {
        let neuron_flags = neuron_flags.store().as_slice();
        let (train_places, train_words) = (&self.train_places, &self.train_words);
        self.fired.rayon_iter_mut().zip(self.groups.rayon_iter()).with_min_len(MIN_GROUPS_PER_TASK).enumerate().for_each(
            |(index, (fired, group))| {
                let first = group.first_neuron.quant_to_usize();
                let neurons = &neuron_flags[first..first + usize::from(group.number_neurons)];
                *fired = neurons.iter().enumerate().fold(0, |bits, (bit, flags)| bits | (u32::from(flags.scratch_is_firing()) << bit));
                let place_in_area = index - first_group_of(&group.area).quant_to_usize();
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

/// What [`RayonFiring::area_fires`] gives
#[derive(Clone, Copy)]
pub(super) struct AreaFires<'a> {
    /// Who fired in the newest burst, one bit per neuron, 32 neurons to a word
    pub(super) newest: &'a [u32],
    /// Neuron after neuron. Empty for an area without spike trains
    trains: &'a [u32],
    pub(super) words_per_neuron: usize,
}

impl<'a> AreaFires<'a> {
    pub(super) fn fired_newest(&self, neuron: usize) -> bool {
        self.newest[neuron / NEURONS_PER_GROUP] >> (neuron % NEURONS_PER_GROUP) & 1 == 1
    }

    /// The words of one neuron's spike train, none for a neuron without
    pub(super) fn train(&self, neuron: usize) -> &'a [u32] {
        self.trains.get(neuron * self.words_per_neuron..(neuron + 1) * self.words_per_neuron).unwrap_or(&[])
    }

    /// The trains of the 32 neurons of one word of `newest`, or of as many of them as have one
    pub(super) fn trains_of_word(&self, word: usize) -> &'a [u32] {
        let words = NEURONS_PER_GROUP * self.words_per_neuron;
        let end = ((word + 1) * words).min(self.trains.len());
        &self.trains[(word * words).min(end)..end]
    }
}

//region Tests

#[cfg(all(test, feature = "allow-reshape-edits"))]
mod tests {
    use super::*;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type FIQ = FeagiIndexQuantizationLegacy;

    fn area(index: usize) -> EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant> {
        EngineCorticalIndex::quant_from_usize_unchecked(index)
    }

    fn neuron(index: usize) -> EngineNeuronIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant> {
        EngineNeuronIndex::quant_from_usize_unchecked(index)
    }

    #[test]
    fn activity_is_the_number_of_neurons_of_an_area_that_fired() {
        let mut firing = RayonFiring::<FIQ>::default();
        // 70 neurons in three words, then 10 in one
        let first = firing.add_area(area(1), neuron(0)..neuron(70)).unwrap();
        let second = firing.add_area(area(0), neuron(70)..neuron(80)).unwrap();
        let mut flags = vec![PerNeuronUbiquitousFlags::default(); 80];
        for fired in [0, 31, 32, 69, 70] {
            flags[fired].set_scratch_is_firing(true);
        }
        firing.record(&QuantIndexedVector::from_vec(flags), |of| if *of == area(1) { first } else { second });
        firing.count_area(area(1), first, 70, None);
        firing.count_area(area(0), second, 10, None);
        assert_eq!((firing.activity(area(1)), firing.activity(area(0)), firing.activity(area(2))), (4, 1, 0));

        firing.remove_area(area(1), first, 3, 70, 70);
        assert_eq!((firing.activity(area(1)), firing.activity(area(0))), (0, 1));
    }

    /// Areas below and above each size from which the walk splits its work, over bursts that fire different neurons
    #[test]
    fn the_walk_counts_and_writes_the_same_with_any_number_of_threads() {
        const SIZES: [usize; 7] = [20_000, 1, 33, 9_000, 64, 5, 300_000];
        let neurons: usize = SIZES.iter().sum();
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let mut firing = RayonFiring::<FIQ>::default();
            let mut areas = vec![];
            let mut start = 0;
            for (index, size) in SIZES.into_iter().enumerate() {
                areas.push((firing.add_area(area(index), neuron(start)..neuron(start + size)).unwrap(), start, size));
                start += size;
            }
            // Every second, third and seventh neuron, then none, then all
            for step in [2, 3, 7, neurons + 1, 1] {
                let mut flags = vec![PerNeuronUbiquitousFlags::default(); neurons];
                (step - 1..neurons).step_by(step).for_each(|fired| flags[fired].set_scratch_is_firing(true));
                let flags = QuantIndexedVector::from_vec(flags);
                pool.install(|| firing.record(&flags, |of| areas[of.quant_to_usize()].0));
                for is_written in [false, true] {
                    for (index, (first_group, start, size)) in areas.iter().copied().enumerate() {
                        let mut bytes = vec![0xAA; size.div_ceil(NEURONS_PER_GROUP) * 4];
                        pool.install(|| firing.count_area(area(index), first_group, size, is_written.then_some(&mut bytes[..])));
                        let fired = |neuron: usize| (start + neuron + 1) % step == 0;
                        let expected = (0..size).filter(|neuron| fired(*neuron)).count();
                        assert_eq!(firing.activity(area(index)).quant_to_usize(), expected, "{threads} threads, step {step}, area {index}");
                        if is_written {
                            let is_set = |neuron: usize| bytes[neuron / 8] >> (neuron % 8) & 1 == 1;
                            assert!((0..size).all(|neuron| is_set(neuron) == fired(neuron)), "{threads} threads, step {step}, area {index}");
                        }
                    }
                }
            }
        }
    }
}

//endregion
