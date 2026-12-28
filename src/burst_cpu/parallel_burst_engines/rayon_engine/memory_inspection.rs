//! Answers what each memory of a memory area is, what it saw and what it is linked to, between bursts. Changes nothing

use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::MemoryNeuronDynamics;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::replay::ReplayPool;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_links::RayonLearnedMapping;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_pieces::LearnedPiece;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::{MemoryNeuronData, RayonMemoryArea, RayonMemoryModel, RayonMemoryReplay};
use crate::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditStep};
use crate::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons,
    ConnectomeEditResultantQueryMemories, ConnectomeEditResultantQueryMemory, ConnectomeEditResultantQueryMemoryLinks,
    ConnectomeEditResultantQueryMemoryNeurons, MemoriesInSlots, MemoryAnswer, MemoryLink, MemoryLinkEnd, MemoryLinkRange, MemoryLinksInRange,
    MemoryLinksQuantEnum, MemoryNeuronsInRange, MemoryPatternNeuron, MemoryReport, MEMORIES_REPLY_CAPACITY, MEMORY_LINKS_REPLY_CAPACITY,
    MEMORY_NEURONS_REPLY_CAPACITY,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{MemoryCounters, MemoryNeuron};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDefinition;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_links::{LearnedLinkStore, LearnedLinkVisit};
use core::ops::Range;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// The places in a range, if one reply holds that many
fn places_in<FIQ: FeagiIndexQuantization>(range: &Range<u32>, most: usize) -> Result<Range<u32>, ConnectomeEditError<FIQ>> {
    let asked = range.end.saturating_sub(range.start);
    if asked as usize > most {
        return Err(ConnectomeEditError::MemoryRangeTooLong(asked));
    }
    Ok(range.clone())
}

/// As [`places_in`], for slots
fn slots_in<FIQ: FeagiIndexQuantization>(range: &Range<FIQ::NeuronIndexCountQuant>, most: usize) -> Result<Range<u32>, ConnectomeEditError<FIQ>> {
    places_in(&(range.start.quant_to_u32_unchecked()..range.end.quant_to_u32_unchecked()), most)
}

/// A memory area that is looked at, with its neurons by slot up to the highest one ever used
struct Memories<'a, FIQ: FeagiIndexQuantization, NM: RayonMemoryModel> {
    neurons: &'a MemoryNeuronData<FIQ, NM>,
    area: &'a RayonMemoryArea<FIQ>,
    counters: &'a MemoryCounters<NM::NeuronCount>,
}

impl<'a, FIQ: FeagiIndexQuantization, NM: RayonMemoryModel> Memories<'a, FIQ, NM> {
    /// `area` must be of the quantization `NM`, as `kind_of` says
    fn of(data: &'a RayonConnectome<FIQ>, area: Area<FIQ>) -> Option<Self> {
        let (area, counters, _) = data.memory_saved::<NM>(area)?;
        Some(Self {
            neurons: NM::neurons(&data.neuron_model_data),
            area,
            counters,
        })
    }

    fn slots_used(&self) -> u32 {
        self.counters.slots_high_water.min(self.area.slots as u32)
    }

    /// The memory in a slot, if it holds one
    fn in_slot(&self, slot: u32) -> Option<&'a MemoryNeuron<NM>> {
        if slot >= self.slots_used() {
            return None;
        }
        let memory = &self.neurons.store().get(self.area.model_neuron_start + slot as usize)?.internal.memory;
        memory.is_in_use().then_some(memory)
    }

    fn all(&self) -> impl Iterator<Item = (u32, &'a MemoryNeuron<NM>)> + '_ {
        (0..self.slots_used()).filter_map(|slot| Some((slot, self.in_slot(slot)?)))
    }

    /// The slot and the memory with a birth number, whichever slot it is in
    fn find(&self, birth_number: u32) -> MemoryAnswer<(u32, &'a MemoryNeuron<NM>)> {
        match self.all().find(|(_, memory)| memory.birth_number == birth_number) {
            Some(found) => MemoryAnswer::Found(found),
            None if birth_number < self.counters.next_birth_number => MemoryAnswer::Forgotten,
            None => MemoryAnswer::NeverFormed,
        }
    }

    /// Bursts of the area since its clock stood at `then`
    fn since(&self, then: u32) -> u32 {
        self.counters.clock.wrapping_sub(then)
    }

    fn report(&self, memory: &MemoryNeuron<NM>) -> MemoryReport {
        // The burst that formed it counts as its first match
        let recalls = memory.matches.saturating_sub(1);
        MemoryReport {
            birth_number: memory.birth_number,
            recalls,
            since_last_recall: (recalls > 0).then(|| self.since(memory.last_match)),
            since_formed: self.since(memory.created),
            bursts_left: (!memory.is_long_term()).then(|| memory.lifespan.quant_to_f64() as u32),
        }
    }
}

/// Finds a memory and goes on with its slot
fn with_memory<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, birth_number: u32) -> MemoryAnswer<u32> {
    match data.memory_areas.kind_of(area) {
        None => MemoryAnswer::NotMemoryArea,
        Some(NMFeagiLegacyMemoryQuantKind::Standard32Bit(_)) => slot_of::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(data, area, birth_number),
    }
}

fn slot_of<FIQ: FeagiIndexQuantization, NM: RayonMemoryModel>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, birth_number: u32) -> MemoryAnswer<u32> {
    match Memories::<FIQ, NM>::of(data, area).map(|memories| memories.find(birth_number)) {
        Some(MemoryAnswer::Found((slot, _))) => MemoryAnswer::Found(slot),
        Some(MemoryAnswer::Forgotten) => MemoryAnswer::Forgotten,
        Some(MemoryAnswer::NeverFormed) => MemoryAnswer::NeverFormed,
        Some(MemoryAnswer::NotMemoryArea) | None => MemoryAnswer::NotMemoryArea,
    }
}

/// The birth number of the memory in a slot of a memory area, if it holds one
fn birth_in_slot<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, slot: u32) -> Option<u32> {
    match data.memory_areas.kind_of(area)? {
        NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => {
            let memories = Memories::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>::of(data, area)?;
            memories.in_slot(slot).map(|memory| memory.birth_number)
        }
    }
}

/// Names the memory that fired in a slot in the burst `back` bursts before the newest one: its birth number, or None if the slot is empty, or
/// the memory in it now was born after that burst. None if `area` is no memory area
pub(super) fn births_then<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, back: u32) -> Option<impl Fn(u32) -> Option<u32> + '_> {
    match data.memory_areas.kind_of(area)? {
        NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => {
            let memories = Memories::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>::of(data, area)?;
            let then = memories.counters.clock.wrapping_sub(back);
            Some(move |slot| {
                let memory = memories.in_slot(slot)?;
                memory.was_created_before(then).then_some(memory.birth_number)
            })
        }
    }
}

/// How many slots of a memory area were ever used. 0 for any other area
fn slots_used<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>) -> u32 {
    match data.memory_areas.kind_of(area) {
        None => 0,
        Some(NMFeagiLegacyMemoryQuantKind::Standard32Bit(_)) => {
            Memories::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>::of(data, area).map_or(0, |memories| memories.slots_used())
        }
    }
}

fn memories_in_slots<FIQ: FeagiIndexQuantization, NM: RayonMemoryModel>(
    data: &RayonConnectome<FIQ>,
    area: Area<FIQ>,
    slots: Range<u32>,
) -> Option<MemoriesInSlots> {
    let report = data.memory_area_report(area)?;
    let memories = Memories::<FIQ, NM>::of(data, area)?;
    let places = memories.slots_used();
    Some(MemoriesInSlots {
        area: report,
        clock: memories.counters.clock,
        places,
        memories: (slots.start..slots.end.min(places))
            .filter_map(|slot| Some(memories.report(memories.in_slot(slot)?)))
            .collect(),
    })
}

fn report_of<FIQ: FeagiIndexQuantization, NM: RayonMemoryModel>(
    data: &RayonConnectome<FIQ>,
    edit: &ConnectomeEditQueryMemory<FIQ>,
) -> MemoryAnswer<MemoryReport> {
    match Memories::<FIQ, NM>::of(data, edit.area) {
        None => MemoryAnswer::NotMemoryArea,
        Some(memories) => match memories.find(edit.birth_number) {
            MemoryAnswer::Found((_, memory)) => MemoryAnswer::Found(memories.report(memory)),
            MemoryAnswer::Forgotten => MemoryAnswer::Forgotten,
            MemoryAnswer::NeverFormed => MemoryAnswer::NeverFormed,
            MemoryAnswer::NotMemoryArea => MemoryAnswer::NotMemoryArea,
        },
    }
}

/// The answer about a memory whose slot was found
fn answer_for<T>(slot: MemoryAnswer<u32>, answer: impl FnOnce(u32) -> T) -> MemoryAnswer<T> {
    match slot {
        MemoryAnswer::Found(slot) => MemoryAnswer::Found(answer(slot)),
        MemoryAnswer::Forgotten => MemoryAnswer::Forgotten,
        MemoryAnswer::NeverFormed => MemoryAnswer::NeverFormed,
        MemoryAnswer::NotMemoryArea => MemoryAnswer::NotMemoryArea,
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemories<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemories<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemories<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let slots = slots_in(&edit.slots, MEMORIES_REPLY_CAPACITY)?;
        let held = match data.memory_areas.kind_of(edit.area) {
            None => None,
            Some(NMFeagiLegacyMemoryQuantKind::Standard32Bit(_)) => {
                memories_in_slots::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(data, edit.area, slots)
            }
        };
        Ok(ConnectomeEditResultantQueryMemories(held))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemory<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemory<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemory<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let answer = match data.memory_areas.kind_of(edit.area) {
            None => MemoryAnswer::NotMemoryArea,
            Some(NMFeagiLegacyMemoryQuantKind::Standard32Bit(_)) => report_of::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(data, &edit),
        };
        Ok(ConnectomeEditResultantQueryMemory(answer))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryNeurons<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemoryNeurons<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemoryNeurons<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let places = places_in(&edit.neurons, MEMORY_NEURONS_REPLY_CAPACITY)?;
        let slot = with_memory(data, edit.area, edit.birth_number);
        let answer = answer_for(slot, |slot| neurons_of(data, &edit, slot, &places));
        Ok(ConnectomeEditResultantQueryMemoryNeurons(answer))
    }
}

fn neurons_of<FIQ: FeagiIndexQuantization>(
    data: &mut RayonConnectome<FIQ>,
    edit: &ConnectomeEditQueryMemoryNeurons<FIQ>,
    slot: u32,
    places: &Range<u32>,
) -> Option<MemoryNeuronsInRange<FIQ::NeuronIndexCountQuant>> {
    let (memory, sources) = data.memory_areas.find_with_sources_mut(edit.area)?;
    let newest = memory.window.len().saturating_sub(1);
    let RayonMemoryReplay {
        twins,
        blocks,
        first_free,
        first_of_slot,
        fired_words: _,
        fired_slots: _,
    } = memory.replay.as_mut()?;
    let place = twins
        .iter()
        .position(|twin| sources[memory.inputs[twin.input].source].cortical_index == edit.source)?;
    let mut found = MemoryNeuronsInRange {
        places: 0,
        neurons: heapless::Vec::new(),
    };
    let slot = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(slot as usize);
    ReplayPool::<FIQ>::new(blocks, first_free, first_of_slot).for_each_stored(slot, |burst, source, neuron| {
        if usize::from(source) != place {
            return;
        }
        if places.contains(&found.places) {
            // Has room for a whole range
            let _ = found.neurons.push(MemoryPatternNeuron {
                bursts_before_last: newest.saturating_sub(usize::from(burst)) as u16,
                neuron,
            });
        }
        found.places += 1;
    });
    Some(found)
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryLinks<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemoryLinks<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemoryLinks<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let (area, birth_number, other) = (edit.area, edit.birth_number, edit.other);
        let answer = match &edit.links {
            MemoryLinkRange::Outgoing(places) => {
                let places = places_in(places, MEMORY_LINKS_REPLY_CAPACITY)?;
                answer_for(with_memory(data, area, birth_number), |slot| {
                    let Some(mapping) = data.learned_mappings.find_mut(area, other) else {
                        return Ok(None);
                    };
                    let links = outgoing_links(mapping, slot, birth_number, &places);
                    Ok(Some(MemoryLinksQuantEnum::Float32(with_other_ends(data, other, links))))
                })
            }
            MemoryLinkRange::Incoming(slots) => {
                let slots = slots_in(slots, MEMORY_LINKS_REPLY_CAPACITY)?;
                answer_for(with_memory(data, area, birth_number), |slot| {
                    let places = slots_used(data, other);
                    let sources = (slots.start..slots.end.min(places))
                        .filter_map(|source| Some((source, birth_in_slot(data, other, source)?)))
                        .collect::<heapless::Vec<_, MEMORY_LINKS_REPLY_CAPACITY>>();
                    let Some(mapping) = data.learned_mappings.find_mut(other, area) else {
                        return Ok(None);
                    };
                    let links = incoming_links(mapping, slot, birth_number, &sources)?;
                    Ok(Some(MemoryLinksQuantEnum::Float32(MemoryLinksInRange { places, links })))
                })
            }
        };
        Ok(ConnectomeEditResultantQueryMemoryLinks(match answer {
            MemoryAnswer::Found(links) => MemoryAnswer::Found(links?),
            MemoryAnswer::Forgotten => MemoryAnswer::Forgotten,
            MemoryAnswer::NeverFormed => MemoryAnswer::NeverFormed,
            MemoryAnswer::NotMemoryArea => MemoryAnswer::NotMemoryArea,
        }))
    }
}

/// Links from a memory: how many it has, and those in a range of places as destination, its birth number and weight
struct OutgoingLinks<N, W> {
    places: u32,
    links: heapless::Vec<(N, u32, W), MEMORY_LINKS_REPLY_CAPACITY>,
}

/// The links from a memory in a range of places: piece by piece, and in the order they were made in a piece
fn outgoing_links<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition>(
    mapping: &mut RayonLearnedMapping<FIQ, SM>,
    slot: u32,
    birth_number: u32,
    places: &Range<u32>,
) -> OutgoingLinks<FIQ::NeuronIndexCountQuant, SM::Weight> {
    let mut found = OutgoingLinks {
        places: 0,
        links: heapless::Vec::new(),
    };
    for piece in &mut mapping.pieces {
        for_each_link(piece, slot, birth_number, |destination, birth, weight| {
            if places.contains(&found.places) {
                // Has room for a whole range
                let _ = found.links.push((destination, birth, weight));
            }
            found.places += 1;
        });
    }
    found
}

/// Says what is at the other end of links from a memory. The bursts free those to a memory that is gone. One that is still there, for
/// whatever reason, is left out, as its slot may hold another memory
fn with_other_ends<FIQ: FeagiIndexQuantization, W: QuantizedDecimalUnwrappedTrait>(
    data: &RayonConnectome<FIQ>,
    other: Area<FIQ>,
    found: OutgoingLinks<FIQ::NeuronIndexCountQuant, W>,
) -> MemoryLinksInRange<FIQ::NeuronIndexCountQuant, W> {
    let is_memory_area = data.memory_areas.find(other).is_some();
    let links = found.links.into_iter().filter_map(|(destination, birth, weight)| {
        let other_end = if is_memory_area {
            birth_in_slot(data, other, destination.quant_to_u32_unchecked()).filter(|held| *held == birth)?;
            MemoryLinkEnd::Memory(birth)
        } else {
            MemoryLinkEnd::Neuron(destination)
        };
        Some(MemoryLink { other_end, weight })
    });
    MemoryLinksInRange {
        places: found.places,
        links: links.collect(),
    }
}

/// The links to the memory in `slot` from some memories of the other area, given as slot and birth number. They are listed by source, so
/// this walks the links of those memories, in the one piece that holds the links to this slot. An error if they are more than the memories,
/// which can't be
#[allow(clippy::type_complexity)]
fn incoming_links<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition>(
    mapping: &mut RayonLearnedMapping<FIQ, SM>,
    slot: u32,
    birth_number: u32,
    sources: &[(u32, u32)],
) -> Result<heapless::Vec<MemoryLink<FIQ::NeuronIndexCountQuant, SM::Weight>, MEMORY_LINKS_REPLY_CAPACITY>, ConnectomeEditError<FIQ>> {
    let piece = &mut mapping.pieces[mapping.map.piece_of(slot as usize)];
    let mut found = heapless::Vec::new();
    let mut has_room = true;
    for (source, source_birth) in sources {
        for_each_link(piece, *source, *source_birth, |destination, birth, weight| {
            if destination.quant_to_u32_unchecked() == slot && birth == birth_number {
                let other_end = MemoryLinkEnd::Memory(*source_birth);
                has_room &= found.push(MemoryLink { other_end, weight }).is_ok();
            }
        });
    }
    if has_room {
        Ok(found)
    } else {
        Err(ConnectomeEditError::GeneralEngineFailure("A memory has several links to one other memory", false))
    }
}

/// The links of a memory in one piece, as destination, its birth number and weight. None if they are still those of the memory that was in
/// the slot before
fn for_each_link<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait>(
    piece: &mut LearnedPiece<N, S, W>,
    slot: u32,
    birth_number: u32,
    mut on_link: impl FnMut(N, u32, W),
) {
    let mut store = LearnedLinkStore::new(&mut piece.links, &mut piece.first_free, &mut piece.sources);
    if store.source(slot).is_none_or(|source| source.birth() != birth_number) {
        return;
    }
    store.visit(slot, |link| {
        on_link(link.destination, link.destination_birth, link.learning.weight);
        LearnedLinkVisit::Keep
    });
}
