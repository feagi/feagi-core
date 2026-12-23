//! Answers what each memory of a memory area is, what it saw and what it is linked to, between bursts. Changes nothing

use crate::neuron_model_dynamics::memory_fire_hashing::replay::ReplayPool;
use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::learned_pieces::LearnedPiece;
use crate::parallel_burst_engines::rayon_engine::memory::{MemoryModel, RayonMemoryArea, RayonMemoryReplay};
use burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditStep};
use burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons,
    ConnectomeEditResultantQueryMemories, ConnectomeEditResultantQueryMemory, ConnectomeEditResultantQueryMemoryLinks,
    ConnectomeEditResultantQueryMemoryNeurons, MemoriesPage, MemoryAnswer, MemoryLink, MemoryLinkDirection, MemoryLinkEnd, MemoryLinksPage,
    MemoryNeuronsPage, MemoryPatternNeuron, MemoryReport, MOST_PER_MEMORY_PAGE,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryCounters, MemoryNeuron};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::learned_links::{LearnedLinkStore, LearnedLinkVisit};
use core::cmp::{Ordering, Reverse};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// The items from `skip` on, `most` of them and no more than a page holds, as if all were in order. Only those of the page are put in order,
/// as an area can hold tens of thousands
fn page_of<T: Copy>(items: &mut [T], skip: u32, most: usize, order: impl Fn(&T, &T) -> Ordering) -> heapless::Vec<T, MOST_PER_MEMORY_PAGE> {
    let skip = skip as usize;
    let most = most.min(MOST_PER_MEMORY_PAGE);
    if skip >= items.len() || most == 0 {
        return heapless::Vec::new();
    }
    if skip > 0 {
        items.select_nth_unstable_by(skip, &order);
    }
    let rest = &mut items[skip..];
    if rest.len() > most {
        rest.select_nth_unstable_by(most, &order);
    }
    let end = most.min(rest.len());
    let page = &mut rest[..end];
    page.sort_unstable_by(&order);
    page.iter().copied().collect()
}

/// A memory area that is looked at, with its neurons by slot up to the highest one ever used
struct Memories<'a, FIQ: FeagiIndexQuantization> {
    data: &'a RayonConnectome<FIQ>,
    area: &'a RayonMemoryArea<FIQ>,
    counters: &'a MemoryCounters,
}

impl<'a, FIQ: FeagiIndexQuantization> Memories<'a, FIQ> {
    fn of(data: &'a RayonConnectome<FIQ>, area: Area<FIQ>) -> Option<Self> {
        let area = data.memory_areas.areas.iter().find(|memory| memory.cortical_index == area)?;
        let saved = data.cortical_model_data.memory_fire_hashing_32_bit.get(area.cortical_quant_index)?;
        Some(Self {
            data,
            area,
            counters: &saved.internal.counters,
        })
    }

    fn slots_used(&self) -> u32 {
        self.counters.slots_high_water.min(self.area.slots as u32)
    }

    /// The memory in a slot, if it holds one
    fn in_slot(&self, slot: u32) -> Option<&'a MemoryNeuron<MemoryModel>> {
        if slot >= self.slots_used() {
            return None;
        }
        let neurons = self.data.neuron_model_data.memory_fire_hashing_32_bit.store();
        let memory = &neurons.get(self.area.model_neuron_start + slot as usize)?.internal.memory;
        memory.is_in_use().then_some(memory)
    }

    fn all(&self) -> impl Iterator<Item = (u32, &'a MemoryNeuron<MemoryModel>)> + '_ {
        (0..self.slots_used()).filter_map(|slot| Some((slot, self.in_slot(slot)?)))
    }

    /// The slot and the memory with a birth number, whichever slot it is in
    fn find(&self, birth_number: u32) -> MemoryAnswer<(u32, &'a MemoryNeuron<MemoryModel>)> {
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

    fn report(&self, memory: &MemoryNeuron<MemoryModel>) -> MemoryReport {
        // The burst that formed it counts as its first match
        let recalls = memory.matches.saturating_sub(1);
        MemoryReport {
            birth_number: memory.birth_number,
            recalls,
            since_last_recall: (recalls > 0).then(|| self.since(memory.last_match)),
            since_formed: self.since(memory.created),
            bursts_left: (!memory.is_long_term()).then(|| memory.lifespan.deref()),
        }
    }
}

/// Finds a memory and goes on with its slot
fn with_memory<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, birth_number: u32) -> MemoryAnswer<u32> {
    match Memories::of(data, area).map(|memories| memories.find(birth_number)) {
        Some(MemoryAnswer::Found((slot, _))) => MemoryAnswer::Found(slot),
        Some(MemoryAnswer::Forgotten) => MemoryAnswer::Forgotten,
        Some(MemoryAnswer::NeverFormed) => MemoryAnswer::NeverFormed,
        Some(MemoryAnswer::NotMemoryArea) | None => MemoryAnswer::NotMemoryArea,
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
        let Some(area) = data.memory_area_report(edit.area) else {
            return Ok(ConnectomeEditResultantQueryMemories(None));
        };
        let page = Memories::of(data, edit.area).map(|memories| {
            // A memory that was only formed counts from then
            let mut order: Vec<(u32, u32)> = memories.all().map(|(slot, memory)| (memories.since(memory.last_match), slot)).collect();
            MemoriesPage {
                area,
                memories: page_of(&mut order, edit.skip, edit.most as usize, Ord::cmp)
                    .iter()
                    .filter_map(|(_, slot)| Some(memories.report(memories.in_slot(*slot)?)))
                    .collect(),
            }
        });
        Ok(ConnectomeEditResultantQueryMemories(page))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemory<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemory<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemory<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let answer = match Memories::of(data, edit.area) {
            None => MemoryAnswer::NotMemoryArea,
            Some(memories) => match memories.find(edit.birth_number) {
                MemoryAnswer::Found((_, memory)) => MemoryAnswer::Found(memories.report(memory)),
                MemoryAnswer::Forgotten => MemoryAnswer::Forgotten,
                MemoryAnswer::NeverFormed => MemoryAnswer::NeverFormed,
                MemoryAnswer::NotMemoryArea => MemoryAnswer::NotMemoryArea,
            },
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
        let slot = with_memory(data, edit.area, edit.birth_number);
        let answer = answer_for(slot, |slot| neurons_of(data, &edit, slot));
        Ok(ConnectomeEditResultantQueryMemoryNeurons(answer))
    }
}

fn neurons_of<FIQ: FeagiIndexQuantization>(
    data: &mut RayonConnectome<FIQ>,
    edit: &ConnectomeEditQueryMemoryNeurons<FIQ>,
    slot: u32,
) -> Option<MemoryNeuronsPage> {
    let sources = &data.memory_areas.sources;
    let memory = data.memory_areas.areas.iter_mut().find(|memory| memory.cortical_index == edit.area)?;
    let newest = memory.window.len().saturating_sub(1);
    let RayonMemoryReplay {
        twins,
        blocks,
        first_free,
        first_of_slot,
    } = memory.replay.as_mut()?;
    let place = twins
        .iter()
        .position(|twin| sources[memory.inputs[twin.input].source].cortical_index == edit.source)?;
    let mut neurons: Vec<(Reverse<u16>, u32)> = Vec::new();
    let slot = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(slot as usize);
    ReplayPool::<FIQ>::new(blocks, first_free, first_of_slot).for_each_stored(slot, |burst, source, neuron| {
        if usize::from(source) == place {
            neurons.push((Reverse(newest.saturating_sub(usize::from(burst)) as u16), neuron.quant_to_usize() as u32));
        }
    });
    Some(MemoryNeuronsPage {
        total: neurons.len() as u32,
        neurons: page_of(&mut neurons, edit.skip, MOST_PER_MEMORY_PAGE, Ord::cmp)
            .iter()
            .map(|(Reverse(bursts_before_last), neuron)| MemoryPatternNeuron {
                bursts_before_last: *bursts_before_last,
                neuron: *neuron,
            })
            .collect(),
    })
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryLinks<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryMemoryLinks<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMemoryLinks<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let slot = with_memory(data, edit.area, edit.birth_number);
        let answer = answer_for(slot, |slot| {
            let mut links = match edit.direction {
                MemoryLinkDirection::Outgoing => outgoing_links(data, &edit, slot),
                MemoryLinkDirection::Incoming => incoming_links(data, &edit, slot),
            };
            MemoryLinksPage {
                total: links.len() as u32,
                links: page_of(&mut links, edit.skip, MOST_PER_MEMORY_PAGE, strongest_first),
            }
        });
        Ok(ConnectomeEditResultantQueryMemoryLinks(answer))
    }
}

fn strongest_first(a: &MemoryLink, b: &MemoryLink) -> Ordering {
    let place = |link: &MemoryLink| match link.other_end {
        MemoryLinkEnd::Memory(place) | MemoryLinkEnd::Neuron(place) => place,
    };
    b.weight.total_cmp(&a.weight).then_with(|| place(a).cmp(&place(b)))
}

/// The links from a memory. The bursts free those to a memory that is gone. One that is still there, for whatever reason, is left out, as its
/// slot may hold another memory
fn outgoing_links<FIQ: FeagiIndexQuantization>(
    data: &mut RayonConnectome<FIQ>,
    edit: &ConnectomeEditQueryMemoryLinks<FIQ>,
    slot: u32,
) -> Vec<MemoryLink> {
    let mut found: Vec<(u32, u32, f32)> = Vec::new();
    if let Some(mapping) = data.learned_mappings.find_mut(edit.area, edit.other) {
        for piece in &mut mapping.pieces {
            for_each_link(piece, slot, edit.birth_number, |destination, birth, weight| {
                found.push((destination, birth, weight));
            });
        }
    }
    let memories = Memories::of(data, edit.other);
    found
        .into_iter()
        .filter_map(|(destination, birth, weight)| {
            let other_end = match &memories {
                None => MemoryLinkEnd::Neuron(destination),
                Some(memories) => {
                    memories.in_slot(destination).filter(|memory| memory.birth_number == birth)?;
                    MemoryLinkEnd::Memory(birth)
                }
            };
            Some(MemoryLink { other_end, weight })
        })
        .collect()
}

/// The links to a memory. They are listed by source, so this walks every link of the one piece that holds those to this slot
fn incoming_links<FIQ: FeagiIndexQuantization>(
    data: &mut RayonConnectome<FIQ>,
    edit: &ConnectomeEditQueryMemoryLinks<FIQ>,
    slot: u32,
) -> Vec<MemoryLink> {
    let sources: Vec<(u32, u32)> = Memories::of(data, edit.other)
        .map(|memories| memories.all().map(|(slot, memory)| (slot, memory.birth_number)).collect())
        .unwrap_or_default();
    let mut links = Vec::new();
    if let Some(mapping) = data.learned_mappings.find_mut(edit.other, edit.area) {
        let piece = &mut mapping.pieces[mapping.map.piece_of(slot as usize)];
        for (source, source_birth) in sources {
            for_each_link(piece, source, source_birth, |destination, birth, weight| {
                if destination == slot && birth == edit.birth_number {
                    links.push(MemoryLink {
                        other_end: MemoryLinkEnd::Memory(source_birth),
                        weight,
                    });
                }
            });
        }
    }
    links
}

/// The links of a memory in one piece, as destination, its birth number and weight. None if they are still those of the memory that was in
/// the slot before
fn for_each_link(piece: &mut LearnedPiece, slot: u32, birth_number: u32, mut on_link: impl FnMut(u32, u32, f32)) {
    let mut store = LearnedLinkStore::new(&mut piece.links, &mut piece.first_free, &mut piece.sources);
    if store.source(slot).is_none_or(|source| source.birth() != birth_number) {
        return;
    }
    store.visit(slot, |link| {
        on_link(link.destination, link.destination_birth, link.learning.weight);
        LearnedLinkVisit::Keep
    });
}
