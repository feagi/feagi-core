//! Who fired in the past bursts of the areas tools asked for. The firing phase copies the words of who fired of each such area into a ring of
//! its own, so a burst without a record costs one look at an empty list. A ring keeps no burst index: the newest frame is that of the burst
//! that ran last. Never saved. Removing or resizing an area drops its record
//!
//! Frames are read from a copy, made between two bursts: a reply takes several queries and bursts run between them, so the ring moves on

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{RayonConnectome, RayonTableCorticalCollection};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::firing::{RayonFiring, NEURONS_PER_GROUP};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory_inspection::births_then;
use crate::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditStep};
use crate::burst_basis::fire_record::{
    ConnectomeEditHoldFireRecords, ConnectomeEditQueryFireRecord, ConnectomeEditResultantHoldFireRecords, ConnectomeEditResultantQueryFireRecord,
    ConnectomeEditResultantSetFireRecording, ConnectomeEditSetFireRecording, FireRecordExtent, FireRecordingChange, FiredInBursts,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::basis::{BurstDelta, BurstIndex};

/// So many words of who fired one answer looks through, which takes well under a millisecond. The walk goes on in the next request
const WORDS_PER_ANSWER: usize = 1 << 18;
/// A copy gets no further ages once it takes this much, 4 MiB. It always gets one age of every area, however much that takes
const MOST_COPY_WORDS: usize = 1 << 20;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// The record of one area: a ring of frames, each the words of who fired of the area in one burst
#[derive(Clone, Debug)]
struct AreaRecord<FIQ: FeagiIndexQuantization> {
    area: Area<FIQ>,
    neurons: usize,
    /// The words of one frame
    words: usize,
    /// The frames the ring has room for, at least 1
    window: u32,
    /// The frame the next burst is written to
    next: u32,
    /// The frames written, up to `window`
    held: u32,
    ring: Vec<u32>,
}

impl<FIQ: FeagiIndexQuantization> AreaRecord<FIQ> {
    fn bytes(words: usize, window: u32) -> u64 {
        words as u64 * u64::from(window) * core::mem::size_of::<u32>() as u64
    }

    /// The frame `back` bursts before the newest one. None if the record does not reach that far
    fn frame(&self, back: u32) -> Option<&[u32]> {
        if back >= self.held {
            return None;
        }
        let place = if self.next > back {
            self.next - 1 - back
        } else {
            self.window - 1 - (back - self.next)
        };
        Some(&self.ring[place as usize * self.words..][..self.words])
    }

    /// Makes the ring `window` frames long, keeping the newest
    fn resize(&mut self, window: u32) {
        let held = self.held.min(window);
        let mut ring = vec![0; self.words * window as usize];
        for back in 0..held {
            if let Some(frame) = self.frame(back) {
                let start = (held - 1 - back) as usize * self.words;
                ring[start..start + self.words].copy_from_slice(frame);
            }
        }
        self.ring = ring;
        self.window = window;
        self.held = held;
        self.next = held % window;
    }
}

/// What the copy holds of one area
#[derive(Clone, Debug)]
struct HeldArea<FIQ: FeagiIndexQuantization> {
    area: Area<FIQ>,
    /// The words of one frame
    words: usize,
    /// The frames the record had room for
    window: u32,
    /// The age of the frame copied first
    from: u32,
    /// The frames wanted that the record held
    wanted: u32,
    /// The frames copied
    count: u32,
    /// Where its frames are listed in `starts`, in the order copied
    listed: usize,
}

/// A copy of a range of every record
#[derive(Clone, Debug)]
struct HeldFires<FIQ: FeagiIndexQuantization> {
    /// The burst the ages are counted from. None without a copy
    at: Option<BurstIndex>,
    /// Whether the frames were copied from the highest age down
    is_oldest_first: bool,
    areas: Vec<HeldArea<FIQ>>,
    /// Where each frame starts in `words`
    starts: Vec<u32>,
    /// The frames. In a memory area, each is followed by the birth numbers of the memories that fired in it, in the order of their bits
    words: Vec<u32>,
}

impl<FIQ: FeagiIndexQuantization> Default for HeldFires<FIQ> {
    fn default() -> Self {
        Self {
            at: None,
            is_oldest_first: false,
            areas: vec![],
            starts: vec![],
            words: vec![],
        }
    }
}

impl<FIQ: FeagiIndexQuantization> HeldFires<FIQ> {
    fn extent(&self, held: &HeldArea<FIQ>) -> FireRecordExtent {
        let (first, last) = match held.count.checked_sub(1) {
            None => (1, 0),
            Some(more) if self.is_oldest_first => (held.from - more, held.from),
            Some(more) => (held.from, held.from + more),
        };
        FireRecordExtent {
            window: held.window,
            first,
            held: last,
            is_cut: held.count < held.wanted,
        }
    }

    /// The frame of an age the copy has, and what follows it
    fn frame(&self, held: &HeldArea<FIQ>, age: u32) -> (&[u32], &[u32]) {
        let place = if self.is_oldest_first { held.from - age } else { age - held.from };
        self.words[self.starts[held.listed + place as usize] as usize..].split_at(held.words)
    }
}

/// The records of all areas that have one
#[derive(Clone, Debug)]
pub(super) struct FireRecorder<FIQ: FeagiIndexQuantization> {
    areas: Vec<AreaRecord<FIQ>>,
    copy: HeldFires<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> Default for FireRecorder<FIQ> {
    fn default() -> Self {
        Self {
            areas: vec![],
            copy: HeldFires::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> FireRecorder<FIQ> {
    /// Part of the firing phase, once who fired is known. Nothing to do without a record
    #[inline]
    pub(super) fn push(&mut self, table_cortical: &RayonTableCorticalCollection<FIQ>, firing: &RayonFiring<FIQ>) {
        for record in &mut self.areas {
            let Some(element) = table_cortical.cortical_lookups.get(record.area) else {
                continue;
            };
            let fired = firing.area_fires(&record.area, element.first_group, record.neurons).newest;
            let start = record.next as usize * record.words;
            record.ring[start..start + record.words].copy_from_slice(fired);
            record.next = if record.next + 1 == record.window { 0 } else { record.next + 1 };
            record.held = record.held.saturating_add(1).min(record.window);
        }
    }

    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn drop_area(&mut self, area: Area<FIQ>) {
        self.areas.retain(|record| record.area != area);
        self.drop_copy_of(area);
    }

    /// Keeps the record, without the fires it held
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn forget_fires(&mut self, area: Area<FIQ>) {
        if let Some(record) = self.areas.iter_mut().find(|record| record.area == area) {
            record.held = 0;
            record.next = 0;
        }
        self.drop_copy_of(area);
    }

    /// Leaves an area out of the copy. The copy is freed with the last record
    fn drop_copy_of(&mut self, area: Area<FIQ>) {
        self.copy.areas.retain(|held| held.area != area);
        if self.areas.is_empty() {
            self.copy = HeldFires::default();
        }
    }

    fn of(&self, area: Area<FIQ>) -> Option<&AreaRecord<FIQ>> {
        self.areas.iter().find(|record| record.area == area)
    }

    /// Gives the record of an area of `neurons` neurons room for `wanted` bursts, or as many as fit, and gives how many that is
    fn keep(&mut self, area: Area<FIQ>, neurons: usize, wanted: u32, most_bytes: u64) -> Option<u32> {
        let words = neurons.div_ceil(NEURONS_PER_GROUP);
        if words == 0 {
            return None;
        }
        let others: u64 = self
            .areas
            .iter()
            .filter(|record| record.area != area)
            .map(|record| AreaRecord::<FIQ>::bytes(record.words, record.window))
            .sum();
        let room = most_bytes.saturating_sub(others) / AreaRecord::<FIQ>::bytes(words, 1);
        let place = self.areas.iter().position(|record| record.area == area);
        let mut window = u32::try_from(room).unwrap_or(u32::MAX).min(wanted);
        // A record that grows never loses frames for lack of room
        if let Some(current) = place.map(|place| self.areas[place].window).filter(|current| wanted > *current) {
            window = window.max(current);
        }
        if window == 0 {
            if let Some(place) = place {
                self.areas.remove(place);
            }
            return None;
        }
        match place {
            Some(place) => {
                if self.areas[place].window != window {
                    self.areas[place].resize(window);
                }
            }
            None => self.areas.push(AreaRecord {
                area,
                neurons,
                words,
                window,
                next: 0,
                held: 0,
                ring: vec![0; words * window as usize],
            }),
        }
        Some(window)
    }
}

/// The neurons whose bit is set, from `from` on
fn fired_from(words: &[u32], from: usize) -> impl Iterator<Item = usize> + '_ {
    words.iter().enumerate().skip(from / NEURONS_PER_GROUP).flat_map(move |(word, bits)| {
        let mut bits = *bits;
        if word == from / NEURONS_PER_GROUP {
            bits &= u32::MAX << (from % NEURONS_PER_GROUP);
        }
        core::iter::from_fn(move || {
            (bits != 0).then(|| {
                let neuron = word * NEURONS_PER_GROUP + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                neuron
            })
        })
    })
}

/// How many of the neurons before `neuron` have their bit set
fn fired_before(words: &[u32], neuron: usize) -> usize {
    let (whole, bits) = (neuron / NEURONS_PER_GROUP, neuron % NEURONS_PER_GROUP);
    let in_last = words.get(whole).map_or(0, |word| (word & !(u32::MAX << bits)).count_ones());
    words.iter().take(whole).map(|word| word.count_ones() as usize).sum::<usize>() + in_last as usize
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// The burst ages are counted from, and how many bursts ran since. A burst index from before the count started over names nothing
    fn counted_from(&self, at: Option<BurstIndex>) -> (BurstIndex, u32) {
        let now = self.burst_index;
        let at = at.filter(|at| at.get_u32() <= now.get_u32()).unwrap_or(now);
        (at, *BurstDelta::from_burst_indexes(&now, &at).get_u32())
    }

    /// Copies a range of every record. Age by age over all areas, so that a copy that stops early has the same number of ages of each
    fn hold_fire_records(&mut self, step: &ConnectomeEditHoldFireRecords) -> ConnectomeEditResultantHoldFireRecords {
        let (at, since) = self.counted_from(step.at);
        // Taken out, so that it can be filled from the rest
        let mut copy = core::mem::take(&mut self.fire_record.copy);
        copy.at = Some(at);
        copy.is_oldest_first = step.is_oldest_first;
        copy.areas.clear();
        copy.starts.clear();
        copy.words.clear();
        // A copy of very large areas may have grown past the limit
        copy.words.shrink_to(MOST_COPY_WORDS);
        for record in &self.fire_record.areas {
            let held = record.held.saturating_sub(since);
            let (low, high) = (step.ages.start.max(1), step.ages.end.min(held.saturating_add(1)));
            let wanted = high.saturating_sub(low);
            let count = wanted.min(step.most);
            copy.areas.push(HeldArea {
                area: record.area,
                words: record.words,
                window: record.window,
                from: if step.is_oldest_first { high.saturating_sub(1) } else { low },
                wanted,
                count,
                listed: copy.starts.len(),
            });
            copy.starts.resize(copy.starts.len() + count as usize, 0);
        }
        let most = copy.areas.iter().map(|held| held.count).max().unwrap_or(0);
        let mut done = 0;
        while done < most {
            for (held, record) in copy.areas.iter().zip(&self.fire_record.areas) {
                if done >= held.count {
                    continue;
                }
                let age = if step.is_oldest_first { held.from - done } else { held.from + done };
                let back = since.saturating_add(age - 1);
                let Some(frame) = record.frame(back) else { continue };
                let start = copy.words.len();
                copy.words.extend_from_slice(frame);
                if let Some(birth_of) = births_then(self, held.area, back) {
                    for slot in fired_from(frame, 0) {
                        match birth_of(slot as u32) {
                            Some(birth_number) => copy.words.push(birth_number),
                            // Gone before the copy was made, so it did not fire as far as the copy says
                            None => copy.words[start + slot / NEURONS_PER_GROUP] &= !(1 << (slot % NEURONS_PER_GROUP)),
                        }
                    }
                }
                copy.starts[held.listed + done as usize] = start as u32;
            }
            done += 1;
            if copy.words.len() >= MOST_COPY_WORDS {
                break;
            }
        }
        for held in &mut copy.areas {
            held.count = held.count.min(done);
        }
        self.fire_record.copy = copy;
        ConnectomeEditResultantHoldFireRecords { at }
    }

    fn answer_fire_record(&self, query: &ConnectomeEditQueryFireRecord<FIQ>) -> ConnectomeEditResultantQueryFireRecord<FIQ> {
        let is_memory = self.memory_areas.find(query.area).is_some();
        let mut fired = if is_memory {
            FiredInBursts::Memories(heapless::Vec::new())
        } else {
            FiredInBursts::Neurons(heapless::Vec::new())
        };
        let mut reached = None;
        let Some(at) = query.at else {
            let record = self.fire_record.of(query.area).map(|record| FireRecordExtent {
                window: record.window,
                first: 1,
                held: record.held,
                is_cut: false,
            });
            return ConnectomeEditResultantQueryFireRecord {
                at: self.burst_index,
                record,
                fired,
                reached,
            };
        };
        let copy = &self.fire_record.copy;
        let held = copy.areas.iter().find(|held| held.area == query.area && copy.at == Some(at));
        let extent = held.map(|held| copy.extent(held));

        if let (Some(held), Some(extent)) = (held, extent) {
            let (first, end) = (query.ages.start.max(extent.first), query.ages.end.min(extent.held.saturating_add(1)));
            let number = end.saturating_sub(first);
            let mut words_read = 0;
            // The position to go on from is that of the first age asked for, and says nothing about another one
            let is_same_start = if query.is_oldest_first {
                end == query.ages.end
            } else {
                first == query.ages.start.max(1)
            };
            let mut from = if is_same_start { query.from_neuron.quant_to_usize() } else { 0 };
            'ages: for step in 0..number {
                let age = if query.is_oldest_first { end - 1 - step } else { first + step };
                if words_read >= WORDS_PER_ANSWER {
                    reached = Some((age, FIQ::NeuronIndexCountQuant::QUANT_ZERO));
                    break;
                }
                let (frame, births) = copy.frame(held, age);
                words_read += held.words;
                let mut birth = if is_memory { fired_before(frame, from) } else { 0 };
                for neuron in fired_from(frame, from) {
                    let position = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(neuron);
                    let is_full = match &mut fired {
                        FiredInBursts::Neurons(list) => list.push((age, position)).is_err(),
                        FiredInBursts::Memories(list) => {
                            let is_full = list.push((age, births[birth])).is_err();
                            birth += 1;
                            is_full
                        }
                    };
                    if is_full {
                        reached = Some((age, position));
                        break 'ages;
                    }
                }
                from = 0;
            }
        }
        ConnectomeEditResultantQueryFireRecord {
            at,
            record: extent,
            fired,
            reached,
        }
    }
}

/// Starts, resizes or ends a record. Changes nothing a burst reads
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditSetFireRecording<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditSetFireRecording<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditSetFireRecording<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let wanted = match edit.change {
            FireRecordingChange::Drop => None,
            FireRecordingChange::Keep(bursts) => Some(bursts.get()),
            FireRecordingChange::Grow(bursts) => Some(
                data.fire_record
                    .of(edit.area)
                    .map_or(bursts.get(), |record| record.window.max(bursts.get())),
            ),
        };
        let window = match wanted {
            None => {
                data.fire_record.areas.retain(|record| record.area != edit.area);
                None
            }
            Some(wanted) => {
                let most_bytes = self.most_fire_record_bytes();
                let exists = self.cortical_areas.get(edit.area.quant_to_usize()).is_some_and(Option::is_some);
                let neurons = data
                    .table_cortical
                    .cortical_lookups
                    .get(edit.area)
                    .filter(|_| exists)
                    .map(|element| element.number_neurons());
                neurons.and_then(|neurons| data.fire_record.keep(edit.area, neurons, wanted, most_bytes))
            }
        };
        if data.fire_record.of(edit.area).is_none() {
            data.fire_record.drop_copy_of(edit.area);
        }
        Ok(ConnectomeEditResultantSetFireRecording(window))
    }
}

/// Copies from the records. Changes nothing a burst reads
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditHoldFireRecords, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditHoldFireRecords,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeEditResultantHoldFireRecords, ConnectomeEditError<FIQ>> {
        Ok(data.hold_fire_records(&edit))
    }
}

/// Answers from the copy. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryFireRecord<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryFireRecord<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryFireRecord<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(data.answer_fire_record(&edit))
    }
}
