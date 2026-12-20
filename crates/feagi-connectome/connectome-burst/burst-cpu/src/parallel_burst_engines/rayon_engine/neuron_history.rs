//! What neurons did in recent bursts, for the areas something asked it for. Nothing is stored or done for
//! the others, as not every neuron needs a history.
//!
//! This belongs to the engine. Neuron models, learning and memory read it, but never keep any of it
//! themselves, and only ever get durations: how many bursts ago something was. Burst indexes start over
//! from time to time. The history has its own, and nothing outside of it has to know when that happens.
//!
//! Two kinds are kept, as neither can stand in for the other at a fair price:
//!
//! - The last burst in which something happened to each neuron, 2 bytes per neuron however far back it
//!   goes. So far that is its last fire, which synapses learn from
//! - Frames, which hold one bit per neuron for each of the last bursts. Memory areas find patterns in them
// TODO the last input of each neuron, as another `LastBurstOfNeurons` next to the one for fires. Its flag is
//  `scratch_is_getting_incoming_fire`. With it, a neuron that got no input can be skipped, and work out
//  everything it missed from the number of bursts since then, such as its leak

use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::num::NonZeroU16;
use core::ops::Range;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::{create_wrapped_quantized_unsigned_integer, BurstDelta, BurstIndex};
use rayon::iter::{IndexedParallelIterator, IntoParallelRefMutIterator, ParallelIterator};

/// Below this, splitting up the neurons of an area takes longer than recording them
const MIN_NEURONS_PER_TASK: usize = 4096;

create_wrapped_quantized_unsigned_integer!(
    /// Index of a neuron within those that one kind of history is kept of. The neurons of an area follow
    /// each other, in the order of their local index
    pub NeuronHistoryIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Index of an area within those whose frames are kept
    pub FiringFramesIndex
);

/// What neurons did in recent bursts. Written once per burst, right after the neuron dynamics. Until the
/// next burst everything only reads it
pub struct RayonNeuronHistory<FIQ: FeagiIndexQuantization> {
    /// The burst recorded last. Only means something to what is stored in here
    now: BurstIndex,
    bursts_recorded: u32,
    last_fire: LastBurstOfNeurons<FIQ>,
    areas_with_frames: QuantIndexedVector<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>, AreaWithFrames<FIQ>>,
}

/// The last burst in which one kind of thing happened to each neuron of some areas
struct LastBurstOfNeurons<FIQ: FeagiIndexQuantization> {
    /// In the order of `bursts`, without gaps between them
    areas: Vec<AreaWithLastBurst<FIQ>>,
    bursts: QuantIndexedVector<NeuronHistoryIndex<FIQ::NeuronIndexCountQuant>, BurstIndex>,
}

struct AreaWithLastBurst<FIQ: FeagiIndexQuantization> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Engine indexes
    neurons: Range<usize>,
    start: NeuronHistoryIndex<FIQ::NeuronIndexCountQuant>,
}

struct AreaWithFrames<FIQ: FeagiIndexQuantization> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Engine indexes
    neurons: Range<usize>,
    /// How many frames there is room for
    capacity: NonZeroU16,
    /// How many frames hold a burst by now
    recorded: u16,
    /// Which frame holds the burst recorded last. Means nothing while none is
    newest: u16,
    /// Frame after frame. The neuron with local index `i` is bit `i % 64` (least significant first) of
    /// word `i / 64` of a frame. Bits past the last neuron are 0
    words: Vec<u64>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonNeuronHistory<FIQ> {
    fn default() -> Self {
        Self {
            now: BurstIndex::default(),
            bursts_recorded: 0,
            last_fire: LastBurstOfNeurons {
                areas: vec![],
                bursts: QuantIndexedVector::default(),
            },
            areas_with_frames: QuantIndexedVector::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonNeuronHistory<FIQ> {
    //region Asking for history

    /// Keeps from now on when the neurons of an area last fired, and gives where its first neuron is. Until
    /// a neuron fires again, it counts as never having fired. Does nothing new if this is kept for the area
    /// already. Only between bursts
    pub(super) fn keep_last_fire(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: Range<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
    ) -> NeuronHistoryIndex<FIQ::NeuronIndexCountQuant> {
        self.last_fire.keep(area, neurons)
    }

    /// Keeps from now on which neurons of an area fired in each of the last `frames` bursts. If frames of
    /// the area are kept already, there will be as many as the longest request asked for, and what was
    /// recorded stays. Only between bursts
    pub(super) fn keep_frames(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: Range<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
        frames: NonZeroU16,
    ) -> FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant> {
        let position = self.areas_with_frames.iter().position(|known| known.area == area);
        if let Some(position) = position {
            let index = FiringFramesIndex::quant_from_usize_unchecked(position);
            self.areas_with_frames[index].make_room_for(frames);
            return index;
        }
        let neurons = neurons.start.quant_to_usize()..neurons.end.quant_to_usize();
        self.areas_with_frames
            .push(AreaWithFrames::new(area, neurons, frames))
            .expect("there is at most one of these per area, and every area has an index")
    }

    //endregion

    /// Takes over what the neurons did in this burst. Must run exactly once per burst, after the neuron
    /// dynamics and before anything that reads the history
    pub(super) fn record(&mut self, neuron_flags: &QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>) {
        let neuron_flags = neuron_flags.store().as_slice();
        if self.now.increment_with_rollover() {
            self.last_fire.shift_back_after_rollover();
        }
        self.bursts_recorded = self.bursts_recorded.saturating_add(1);
        self.last_fire
            .record(neuron_flags, &self.now, &PerNeuronUbiquitousFlags::scratch_is_firing);
        // Every area has frames of its own
        self.areas_with_frames.rayon_iter_mut().for_each(|area| area.record(neuron_flags));
    }

    //region Reading

    /// How many bursts were recorded so far, the current one included. Stops at the highest number
    pub(super) fn bursts_recorded(&self) -> u32 {
        self.bursts_recorded
    }

    /// How many bursts ago a neuron last fired, 0 being the current one. At least 32,767 if it never did or
    /// that is too long ago to tell
    #[inline]
    pub(super) fn since_last_fire(&self, neuron: NeuronHistoryIndex<FIQ::NeuronIndexCountQuant>) -> BurstDelta {
        BurstDelta::from_burst_indexes(&self.now, &self.last_fire.bursts[neuron])
    }

    /// Which neurons of an area fired `age` bursts before the one recorded last, as one bit per neuron by
    /// local index, the least significant bit of a word first. None if nothing was recorded yet for that
    /// burst, or not kept for so long
    pub(super) fn frame(&self, area: FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>, age: u16) -> Option<&[u64]> {
        self.areas_with_frames.get(area)?.frame(age)
    }

    //endregion

    //region Forgetting

    /// Neurons count as never having fired again, such as when another neuron takes their place. Leaves
    /// the frames as they are, as what happened then did happen
    pub(super) fn forget_last_fire(&mut self, neurons: Range<NeuronHistoryIndex<FIQ::NeuronIndexCountQuant>>) {
        let neurons = neurons.start.quant_to_usize()..neurons.end.quant_to_usize();
        self.last_fire.bursts.store_mut()[neurons].fill(BurstIndex::NEVER);
    }

    /// An area counts as silent in every burst so far, such as after resetting it. Its history is still kept
    pub(super) fn forget_area(&mut self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) {
        self.last_fire.forget_area(area);
        if let Some(known) = self.areas_with_frames.iter_mut().find(|known| known.area == *area) {
            known.words.fill(0);
        }
    }

    //endregion
}

impl<FIQ: FeagiIndexQuantization> LastBurstOfNeurons<FIQ> {
    fn keep(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        neurons: Range<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
    ) -> NeuronHistoryIndex<FIQ::NeuronIndexCountQuant> {
        if let Some(known) = self.areas.iter().find(|known| known.area == area) {
            return known.start;
        }
        // An area is in here at most once, so there never are more of these than neurons, which can be
        // indexed
        let start = NeuronHistoryIndex::quant_from_usize_unchecked(self.bursts.len());
        let neurons = neurons.start.quant_to_usize()..neurons.end.quant_to_usize();
        self.bursts
            .append(NeuronHistoryIndex::quant_from_usize_unchecked(neurons.len()), BurstIndex::NEVER);
        self.areas.push(AreaWithLastBurst { area, neurons, start });
        start
    }

    /// `happened` tells from the flags of a neuron if it happened in this burst
    fn record(
        &mut self,
        neuron_flags: &[PerNeuronUbiquitousFlags],
        now: &BurstIndex,
        happened: &(impl Fn(&PerNeuronUbiquitousFlags) -> bool + Sync),
    ) {
        record_last_burst(&self.areas, self.bursts.store_mut().as_mut_slice(), neuron_flags, now, happened);
    }

    fn shift_back_after_rollover(&mut self) {
        self.bursts
            .rayon_iter_mut()
            .with_min_len(MIN_NEURONS_PER_TASK)
            .for_each(BurstIndex::shift_back_after_rollover);
    }

    fn forget_area(&mut self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) {
        if let Some(known) = self.areas.iter().find(|known| known.area == *area) {
            let start = known.start.quant_to_usize();
            self.bursts.store_mut()[start..start + known.neurons.len()].fill(BurstIndex::NEVER);
        }
    }
}

/// `last_burst` must hold exactly the neurons of `areas`, in their order. Splits both until a thread has
/// little enough to do, so that no two threads are given the same values
fn record_last_burst<FIQ: FeagiIndexQuantization>(
    areas: &[AreaWithLastBurst<FIQ>],
    last_burst: &mut [BurstIndex],
    neuron_flags: &[PerNeuronUbiquitousFlags],
    now: &BurstIndex,
    happened: &(impl Fn(&PerNeuronUbiquitousFlags) -> bool + Sync),
) {
    let record = |last_burst: &mut BurstIndex, flags: &PerNeuronUbiquitousFlags| {
        if happened(flags) {
            *last_burst = *now;
        }
    };
    match areas {
        [] => {}
        [area] if last_burst.len() > MIN_NEURONS_PER_TASK => last_burst
            .par_iter_mut()
            .with_min_len(MIN_NEURONS_PER_TASK)
            .zip(&neuron_flags[area.neurons.clone()])
            .for_each(|(last_burst, flags)| record(last_burst, flags)),
        _ if last_burst.len() <= MIN_NEURONS_PER_TASK => {
            let mut remaining = last_burst;
            for area in areas {
                let (of_area, rest) = remaining.split_at_mut(area.neurons.len());
                remaining = rest;
                of_area
                    .iter_mut()
                    .zip(&neuron_flags[area.neurons.clone()])
                    .for_each(|(last_burst, flags)| record(last_burst, flags));
            }
        }
        _ => {
            let (first, second) = areas.split_at(areas.len() / 2);
            let neurons_in_first = first.iter().map(|area| area.neurons.len()).sum();
            let (last_burst_first, last_burst_second) = last_burst.split_at_mut(neurons_in_first);
            rayon::join(
                || record_last_burst(first, last_burst_first, neuron_flags, now, happened),
                || record_last_burst(second, last_burst_second, neuron_flags, now, happened),
            );
        }
    }
}

impl<FIQ: FeagiIndexQuantization> AreaWithFrames<FIQ> {
    fn new(area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neurons: Range<usize>, capacity: NonZeroU16) -> Self {
        let words = vec![0; words_per_frame(&neurons) * usize::from(capacity.get())];
        Self {
            area,
            neurons,
            capacity,
            recorded: 0,
            newest: 0,
            words,
        }
    }

    fn make_room_for(&mut self, frames: NonZeroU16) {
        if frames <= self.capacity {
            return;
        }
        let mut larger = Self::new(self.area, self.neurons.clone(), frames);
        for age in (0..self.recorded).rev() {
            if let Some(frame) = self.frame(age) {
                larger.next_frame().copy_from_slice(frame);
            }
        }
        *self = larger;
    }

    /// Where the next burst goes, which then is the newest one. Still holds the one it replaces
    fn next_frame(&mut self) -> &mut [u64] {
        if self.recorded > 0 {
            self.newest = if self.newest + 1 == self.capacity.get() { 0 } else { self.newest + 1 };
        }
        self.recorded = self.capacity.get().min(self.recorded.saturating_add(1));
        let range = self.range_of(self.newest);
        &mut self.words[range]
    }

    fn record(&mut self, neuron_flags: &[PerNeuronUbiquitousFlags]) {
        const NEURONS_PER_WORD: usize = u64::BITS as usize;
        let neuron_flags = &neuron_flags[self.neurons.clone()];
        self.next_frame()
            .par_iter_mut()
            .with_min_len(MIN_NEURONS_PER_TASK / NEURONS_PER_WORD)
            .enumerate()
            .for_each(|(index, word)| {
                // Past the neurons of the area there is only padding, which stays off
                let neurons = neuron_flags.iter().skip(index * NEURONS_PER_WORD).take(NEURONS_PER_WORD);
                *word = neurons
                    .enumerate()
                    .fold(0, |bits, (bit, flags)| bits | (u64::from(flags.scratch_is_firing()) << bit));
            });
    }

    fn frame(&self, age: u16) -> Option<&[u64]> {
        if age >= self.recorded {
            return None;
        }
        let position = if age <= self.newest {
            self.newest - age
        } else {
            self.capacity.get() - (age - self.newest)
        };
        Some(&self.words[self.range_of(position)])
    }

    fn range_of(&self, frame: u16) -> Range<usize> {
        let words = words_per_frame(&self.neurons);
        let start = usize::from(frame) * words;
        start..start + words
    }
}

fn words_per_frame(neurons: &Range<usize>) -> usize {
    neurons.len().div_ceil(u64::BITS as usize)
}

/// What removing an area took out of the history, so that others can follow
#[cfg(feature = "allow-reshape-edits")]
pub(super) struct RemovedFromHistory<FIQ: FeagiIndexQuantization> {
    /// Where the last fires of the area started, and how many there were. None if they were not kept
    pub(super) last_fire: Option<(usize, usize)>,
    /// Which place the frames of the area had. The frames of areas behind it are one place down now
    pub(super) frames: Option<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonNeuronHistory<FIQ> {
    /// Takes an area out: its last fires and its frames are cut out, and the places behind them move up. The engine neurons of the
    /// areas behind it start earlier. Only between bursts
    pub(super) fn remove_area(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neurons: Range<usize>) -> RemovedFromHistory<FIQ> {
        let moved = neurons.len();
        let last_fire = self.last_fire.remove_area(area, &neurons);
        let frames = self.areas_with_frames.iter().position(|known| known.area == area).map(|place| {
            self.areas_with_frames.store_mut().remove(place);
            FiringFramesIndex::quant_from_usize_unchecked(place)
        });
        for known in self.areas_with_frames.iter_mut() {
            if known.neurons.start >= neurons.end {
                known.neurons = known.neurons.start - moved..known.neurons.end - moved;
            }
        }
        RemovedFromHistory { last_fire, frames }
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> LastBurstOfNeurons<FIQ> {
    fn remove_area(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neurons: &Range<usize>) -> Option<(usize, usize)> {
        let removed = self
            .areas
            .iter()
            .position(|known| known.area == area)
            .map(|place| self.areas.remove(place));
        let cut = removed.map(|removed| (removed.start.quant_to_usize(), removed.neurons.len()));
        if let Some((start, length)) = cut {
            self.bursts.store_mut().drain(start..start + length);
        }
        for known in &mut self.areas {
            if let Some((start, length)) = cut {
                if known.start.quant_to_usize() >= start + length {
                    known.start = NeuronHistoryIndex::quant_from_usize_unchecked(known.start.quant_to_usize() - length);
                }
            }
            if known.neurons.start >= neurons.end {
                known.neurons = known.neurons.start - neurons.len()..known.neurons.end - neurons.len();
            }
        }
        cut
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type History = RayonNeuronHistory<FeagiIndexQuantizationLegacy>;
    type Flags = QuantIndexedVector<EngineNeuronIndex<u32>, PerNeuronUbiquitousFlags>;

    fn area(index: u32) -> EngineCorticalIndex<u32> {
        EngineCorticalIndex::new(index)
    }

    fn neurons(range: Range<u32>) -> Range<EngineNeuronIndex<u32>> {
        EngineNeuronIndex::new(range.start)..EngineNeuronIndex::new(range.end)
    }

    fn kept(frames: u16) -> NonZeroU16 {
        NonZeroU16::new(frames).unwrap()
    }

    /// The flags of an engine in which exactly these neurons fire
    fn flags(number: usize, fires: impl Fn(usize) -> bool) -> Flags {
        QuantIndexedVector::from_vec(
            (0..number)
                .map(|neuron| {
                    let mut flags = PerNeuronUbiquitousFlags::default();
                    flags.set_scratch_is_firing(fires(neuron));
                    flags
                })
                .collect(),
        )
    }

    /// If a neuron fires in a burst, the same every run. About one in four does
    fn fires(burst: u32, neuron: usize) -> bool {
        let mixed = ((u64::from(burst) << 32) | neuron as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 62 == 0
    }

    /// None if it is as long ago as something that never happened
    fn bursts_ago(history: &History, start: NeuronHistoryIndex<u32>, local: u32) -> Option<u16> {
        let since = *history.since_last_fire(NeuronHistoryIndex::new(start.deref() + local)).get_u16();
        (since < *BurstIndex::HALF_WAY.get_u16()).then_some(since)
    }

    #[test]
    fn only_areas_that_were_asked_for_are_stored_and_each_once() {
        let mut history = History::default();
        history.record(&flags(100, |_| true));
        assert!(history.last_fire.bursts.is_empty() && history.areas_with_frames.is_empty());
        assert_eq!(history.bursts_recorded(), 1);

        let first = history.keep_last_fire(area(4), neurons(10..20));
        let second = history.keep_last_fire(area(2), neurons(50..53));
        assert_eq!((first.deref(), second.deref()), (0, 10));
        assert_eq!(history.keep_last_fire(area(4), neurons(10..20)), first);
        assert_eq!(history.last_fire.bursts.len(), 13);

        let frames = history.keep_frames(area(2), neurons(50..53), kept(2));
        assert_eq!(history.keep_frames(area(2), neurons(50..53), kept(1)), frames);
        assert_eq!(history.areas_with_frames.len(), 1);
    }

    #[test]
    fn the_last_fire_is_found_by_area_and_neuron() {
        let mut history = History::default();
        let late = history.keep_last_fire(area(1), neurons(5..8));
        let early = history.keep_last_fire(area(0), neurons(0..3));
        // Neuron 6 in the first burst, neuron 2 in the second
        history.record(&flags(8, |neuron| neuron == 6));
        history.record(&flags(8, |neuron| neuron == 2));
        assert_eq!([0, 1, 2].map(|local| bursts_ago(&history, late, local)), [None, Some(1), None]);
        assert_eq!([0, 1, 2].map(|local| bursts_ago(&history, early, local)), [None, None, Some(0)]);
    }

    /// Over two rounds of the burst index, with a neuron that fires rarely and one that never does
    #[test]
    fn nothing_outside_notices_that_burst_indexes_start_over() {
        const BETWEEN_FIRES: u32 = 10_007;
        let mut history = History::default();
        let start = history.keep_last_fire(area(0), neurons(0..2));
        let (silent, firing) = (flags(2, |_| false), flags(2, |neuron| neuron == 0));
        for burst in 0..70_000 {
            let since = burst % BETWEEN_FIRES;
            history.record(if since == 0 { &firing } else { &silent });
            assert_eq!(bursts_ago(&history, start, 0), Some(since as u16), "burst {burst}");
            assert_eq!(bursts_ago(&history, start, 1), None, "burst {burst}");
        }
        assert_eq!(history.bursts_recorded(), 70_000);
    }

    #[test]
    fn frames_are_found_by_age_and_stay_when_more_are_kept() {
        let mut history = History::default();
        // 70 neurons, so a frame takes 2 words
        let index = history.keep_frames(area(0), neurons(3..73), kept(3));
        assert_eq!(history.frame(index, 0), None);

        let expected = |burst: usize| -> Vec<u64> {
            let mut words = vec![0, 0];
            words[burst / 64] |= 1 << (burst % 64);
            words
        };
        // In burst `b` only the neuron with local index `b` fires
        let record = |history: &mut History, burst: usize| history.record(&flags(73, |neuron| neuron == burst + 3));
        for burst in 0..66 {
            record(&mut history, burst);
            for age in 0..4 {
                let is_kept = age < 3 && age <= burst;
                assert_eq!(
                    history.frame(index, age as u16),
                    is_kept.then(|| expected(burst - age)).as_deref(),
                    "burst {burst}, age {age}"
                );
            }
        }

        assert_eq!(history.keep_frames(area(0), neurons(3..73), kept(5)), index);
        for age in 0..3 {
            assert_eq!(history.frame(index, age as u16), Some(expected(65 - age).as_slice()));
        }
        assert_eq!(history.frame(index, 3), None);
        for burst in 66..70 {
            record(&mut history, burst);
        }
        for age in 0..5 {
            assert_eq!(history.frame(index, age as u16), Some(expected(69 - age).as_slice()));
        }
        assert_eq!(history.frame(index, 5), None);
    }

    #[test]
    fn forgetting_neurons_keeps_frames_and_forgetting_an_area_does_not() {
        let mut history = History::default();
        let start = history.keep_last_fire(area(0), neurons(0..4));
        let frames = history.keep_frames(area(0), neurons(0..4), kept(2));
        history.record(&flags(4, |_| true));

        history.forget_last_fire(NeuronHistoryIndex::new(1)..NeuronHistoryIndex::new(3));
        assert_eq!(
            [0, 1, 2, 3].map(|local| bursts_ago(&history, start, local)),
            [Some(0), None, None, Some(0)]
        );
        assert_eq!(history.frame(frames, 0), Some([0b1111].as_slice()));

        history.forget_area(&area(0));
        assert_eq!([0, 1, 2, 3].map(|local| bursts_ago(&history, start, local)), [None; 4]);
        assert_eq!(history.frame(frames, 0), Some([0].as_slice()));
    }

    /// Areas of very different sizes, so that every way of splitting the work is used, against what fired
    /// worked out again from scratch
    #[test]
    fn any_number_of_threads_records_what_fired() {
        let sizes = [
            1usize,
            64,
            3 * MIN_NEURONS_PER_TASK + 5,
            0,
            7,
            MIN_NEURONS_PER_TASK,
            100,
            2 * MIN_NEURONS_PER_TASK + 1,
        ];
        let number: usize = sizes.iter().sum();
        const BURSTS: u32 = 12;
        for threads in [1, 2, 8] {
            rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
                let mut history = History::default();
                let mut areas = vec![];
                let mut first = 0;
                for (index, size) in sizes.iter().enumerate() {
                    let range = neurons(first as u32..(first + size) as u32);
                    let start = history.keep_last_fire(area(index as u32), range.clone());
                    let frames = history.keep_frames(area(index as u32), range, kept(5));
                    areas.push((first..first + size, start, frames));
                    first += size;
                }
                for burst in 0..BURSTS {
                    history.record(&flags(number, |neuron| fires(burst, neuron)));
                }
                for (range, start, frames) in areas {
                    for (local, neuron) in range.enumerate() {
                        let last = (0..BURSTS).rev().find(|burst| fires(*burst, neuron));
                        let expected = last.map(|last| (BURSTS - 1 - last) as u16);
                        assert_eq!(bursts_ago(&history, start, local as u32), expected, "neuron {neuron}, {threads} threads");
                        for age in 0..5 {
                            let is_on = history.frame(frames, age).unwrap()[local / 64] & (1 << (local % 64)) != 0;
                            assert_eq!(
                                is_on,
                                fires(BURSTS - 1 - u32::from(age), neuron),
                                "neuron {neuron}, age {age}, {threads} threads"
                            );
                        }
                    }
                }
            });
        }
    }
}
