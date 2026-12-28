//! Who fired in the past bursts of the areas tools asked for. The firing phase copies the words of who fired of each such area into a ring of
//! its own, so a burst without a record costs one look at an empty list. A ring keeps no burst index: the newest frame is that of the burst
//! that ran last. Never saved. Removing or resizing an area drops its record

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::{RayonConnectome, RayonTableCorticalCollection};
use crate::parallel_burst_engines::rayon_engine::firing::{RayonFiring, NEURONS_PER_GROUP};
use crate::parallel_burst_engines::rayon_engine::memory_inspection::birth_that_fired;
use burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditStep};
use burst_basis::fire_record::{
    ConnectomeEditQueryFireRecord, ConnectomeEditResultantQueryFireRecord, ConnectomeEditResultantSetFireRecording, ConnectomeEditSetFireRecording,
    FireRecordExtent, FireRecordingChange, FiredInBursts,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use feagi_basis::{BurstDelta, BurstIndex};

/// So many words of who fired one answer looks through, which takes well under a millisecond. The walk goes on in the next request
const WORDS_PER_ANSWER: usize = 1 << 18;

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

/// The records of all areas that have one
#[derive(Clone, Debug)]
pub(super) struct FireRecorder<FIQ: FeagiIndexQuantization> {
    areas: Vec<AreaRecord<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> Default for FireRecorder<FIQ> {
    fn default() -> Self {
        Self { areas: vec![] }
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
    }

    /// Keeps the record, without the fires it held
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn forget_fires(&mut self, area: Area<FIQ>) {
        if let Some(record) = self.areas.iter_mut().find(|record| record.area == area) {
            record.held = 0;
            record.next = 0;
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

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    fn answer_fire_record(&self, query: &ConnectomeEditQueryFireRecord<FIQ>) -> ConnectomeEditResultantQueryFireRecord<FIQ> {
        let now = self.burst_index;
        // A burst index from before the count started over names nothing
        let at: BurstIndex = query.at.filter(|at| at.get_u32() <= now.get_u32()).unwrap_or(now);
        let since = *BurstDelta::from_burst_indexes(&now, &at).get_u32();
        let is_memory = self.memory_areas.find(query.area).is_some();
        let mut fired = if is_memory {
            FiredInBursts::Memories(heapless::Vec::new())
        } else {
            FiredInBursts::Neurons(heapless::Vec::new())
        };
        let record = self.fire_record.of(query.area);
        let extent = record.map(|record| FireRecordExtent {
            window: record.window,
            held: record.held.saturating_sub(since),
        });
        let mut reached = None;

        if let (Some(record), Some(extent)) = (record, extent) {
            let (first, end) = (query.ages.start.max(1), query.ages.end.min(extent.held.saturating_add(1)));
            let number = end.saturating_sub(first);
            let mut words_read = 0;
            // If the frame of the age a walk stopped at is gone, the position says nothing about the frame it starts in now
            let is_same_start = !query.is_oldest_first || end == query.ages.end;
            let mut from = if is_same_start { query.from_neuron.quant_to_usize() } else { 0 };
            'ages: for step in 0..number {
                let age = if query.is_oldest_first { end - 1 - step } else { first + step };
                if words_read >= WORDS_PER_ANSWER {
                    reached = Some((age, FIQ::NeuronIndexCountQuant::QUANT_ZERO));
                    break;
                }
                let back = since.saturating_add(age - 1);
                let Some(frame) = record.frame(back) else { continue };
                words_read += record.words;
                for neuron in fired_from(frame, from) {
                    let position = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(neuron);
                    let is_full = match &mut fired {
                        FiredInBursts::Neurons(list) => list.push((age, position)).is_err(),
                        FiredInBursts::Memories(list) => match birth_that_fired(self, query.area, neuron as u32, back) {
                            Some(birth_number) => list.push((age, birth_number)).is_err(),
                            None => false,
                        },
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
        let window = match edit.change {
            FireRecordingChange::Drop => {
                data.fire_record.areas.retain(|record| record.area != edit.area);
                None
            }
            FireRecordingChange::Keep(bursts) => {
                let most_bytes = self.most_fire_record_bytes();
                let exists = self.cortical_areas.get(edit.area.quant_to_usize()).is_some_and(Option::is_some);
                let neurons = data
                    .table_cortical
                    .cortical_lookups
                    .get(edit.area)
                    .filter(|_| exists)
                    .map(|element| element.number_neurons());
                neurons.and_then(|neurons| data.fire_record.keep(edit.area, neurons, bursts.get(), most_bytes))
            }
        };
        Ok(ConnectomeEditResultantSetFireRecording(window))
    }
}

/// Answers from the records. Changes nothing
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
