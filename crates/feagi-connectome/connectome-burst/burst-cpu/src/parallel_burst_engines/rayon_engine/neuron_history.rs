//! What neurons did in recent bursts, for the areas something asked it for. Nothing is stored or done for
//! the others, as not every neuron needs a history.
//!
//! This belongs to the engine. Memory reads it, but never keeps any of it itself.
//!
//! It keeps frames, which hold one bit per neuron for each of the last bursts. Memory areas find patterns in
//! them. What learning reads is in the spike trains of the firing phase now
// TODO memory reads the fire words and spike trains of the firing phase instead, and this goes away

use crate::shared_structs::PerNeuronUbiquitousFlags;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::num::NonZeroU16;
use core::ops::Range;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::create_wrapped_quantized_unsigned_integer;
use rayon::iter::{IndexedParallelIterator, IntoParallelRefMutIterator, ParallelIterator};

/// Below this, splitting up the neurons of an area takes longer than recording them
const MIN_NEURONS_PER_TASK: usize = 4096;

create_wrapped_quantized_unsigned_integer!(
    /// Index of an area within those whose frames are kept
    pub FiringFramesIndex
);

/// What neurons did in recent bursts. Written once per burst, right after the neuron dynamics. Until the
/// next burst everything only reads it
pub struct RayonNeuronHistory<FIQ: FeagiIndexQuantization> {
    bursts_recorded: u32,
    areas_with_frames: QuantIndexedVector<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>, AreaWithFrames<FIQ>>,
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
            bursts_recorded: 0,
            areas_with_frames: QuantIndexedVector::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonNeuronHistory<FIQ> {
    /// What the history holds, in bytes: the words of the frames
    pub(super) fn bytes_held(&self) -> usize {
        self.areas_with_frames.iter().map(|area| area.words.len() * core::mem::size_of::<u64>()).sum()
    }

    //region Asking for history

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
        self.bursts_recorded = self.bursts_recorded.saturating_add(1);
        // Every area has frames of its own
        self.areas_with_frames.rayon_iter_mut().for_each(|area| area.record(neuron_flags));
    }

    //region Reading

    /// How many bursts were recorded so far, the current one included. Stops at the highest number
    pub(super) fn bursts_recorded(&self) -> u32 {
        self.bursts_recorded
    }

    /// Which neurons of an area fired `age` bursts before the one recorded last, as one bit per neuron by
    /// local index, the least significant bit of a word first. None if nothing was recorded yet for that
    /// burst, or not kept for so long
    pub(super) fn frame(&self, area: FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>, age: u16) -> Option<&[u64]> {
        self.areas_with_frames.get(area)?.frame(age)
    }

    //endregion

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
    /// Which place the frames of the area had. The frames of areas behind it are one place down now
    pub(super) frames: Option<FiringFramesIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonNeuronHistory<FIQ> {
    /// Takes an area out: its frames are cut out, and the places behind them move up. The engine neurons of the
    /// areas behind it start earlier. Only between bursts
    pub(super) fn remove_area(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neurons: Range<usize>) -> RemovedFromHistory<FIQ> {
        let moved = neurons.len();
        let frames = self.areas_with_frames.iter().position(|known| known.area == area).map(|place| {
            self.areas_with_frames.store_mut().remove(place);
            FiringFramesIndex::quant_from_usize_unchecked(place)
        });
        for known in self.areas_with_frames.iter_mut() {
            if known.neurons.start >= neurons.end {
                known.neurons = known.neurons.start - moved..known.neurons.end - moved;
            }
        }
        RemovedFromHistory { frames }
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

    #[test]
    fn only_areas_that_were_asked_for_are_stored_and_each_once() {
        let mut history = History::default();
        history.record(&flags(100, |_| true));
        assert!(history.areas_with_frames.is_empty());
        assert_eq!(history.bursts_recorded(), 1);

        let frames = history.keep_frames(area(2), neurons(50..53), kept(2));
        assert_eq!(history.keep_frames(area(2), neurons(50..53), kept(1)), frames);
        assert_eq!(history.areas_with_frames.len(), 1);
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

    /// Areas of very different sizes, so that every way of splitting the work is used, against what fired
    /// worked out again from scratch
    #[test]
    fn any_number_of_threads_records_what_fired() {
        let sizes = [
            1usize,
            64,
            3 * 4096 + 5,
            0,
            7,
            4096,
            100,
            2 * 4096 + 1,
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
                    let frames = history.keep_frames(area(index as u32), range, kept(5));
                    areas.push((first..first + size, frames));
                    first += size;
                }
                for burst in 0..BURSTS {
                    history.record(&flags(number, |neuron| fires(burst, neuron)));
                }
                for (range, frames) in areas {
                    for (local, neuron) in range.enumerate() {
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
