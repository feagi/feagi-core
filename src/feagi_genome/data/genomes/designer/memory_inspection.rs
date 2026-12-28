//! Asks the connectome about single memories, without pausing it

use super::*;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::MemoryAreaReport;
use crate::feagi_connectome::connectome_burst::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons, MemoryAnswer,
    MemoryLink, MemoryLinkEnd, MemoryLinkRange, MemoryLinksQuantEnum, MemoryPatternNeuron, MemoryReport, MEMORIES_REPLY_CAPACITY,
    MEMORY_LINKS_REPLY_CAPACITY, MEMORY_NEURONS_REPLY_CAPACITY,
};
use std::ops::Range;

/// The most ranges asked for at once. The engine answers all that wait between two bursts, and its queue has room for 8 requests of anybody
const RANGES_AT_ONCE: usize = 6;

/// Why a memory can't be shown
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum InspectMemoryError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area")]
    NotMemoryArea(CorticalIdentifier),
    #[error("The memory was forgotten")]
    Forgotten,
    #[error("The area never formed that memory")]
    NeverFormed,
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

/// What a memory area holds
pub(in crate::feagi_genome) struct MemoriesHeld {
    pub(in crate::feagi_genome) area: MemoryAreaReport,
    /// Every memory, with how many bursts ago it was recalled or formed. In no order
    pub(in crate::feagi_genome) memories: Vec<(u32, MemoryReport)>,
}

/// What a memory saw in one source
pub(in crate::feagi_genome) struct MemorySourceSeen {
    pub(in crate::feagi_genome) source: CorticalIdentifier,
    /// The neurons that fired there, in no order. None if the connectome does not keep them
    pub(in crate::feagi_genome) neurons: Option<Vec<MemoryPatternNeuron<u32>>>,
}

/// The links of a memory with one other area
pub(in crate::feagi_genome) struct MemoryLinksWith {
    pub(in crate::feagi_genome) other: CorticalIdentifier,
    /// In no order
    pub(in crate::feagi_genome) links: Vec<MemoryLink<u32, f32>>,
}

pub(in crate::feagi_genome) struct MemoryDetail {
    pub(in crate::feagi_genome) memory: MemoryReport,
    pub(in crate::feagi_genome) learned_from: Vec<MemorySourceSeen>,
    pub(in crate::feagi_genome) outgoing: Vec<MemoryLinksWith>,
    pub(in crate::feagi_genome) incoming: Vec<MemoryLinksWith>,
}

impl<FIQ: FeagiIndexQuantization> InspectMemoryError<FIQ> {
    fn unexpected() -> Self {
        Self::Connectome(FeagiRequestResponseError::UnexpectedResponse.into())
    }
}

/// The voxel of a neuron. None if the area has none, or no such neuron
pub(super) fn voxel_in<FIQ: FeagiIndexQuantization>(layout: Option<&NeuronLayoutVoxel<FIQ>>, neuron: u32) -> Option<[u32; 3]> {
    let neuron = CorticalAreaNeuronLocalIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron as usize);
    let coordinates = layout?.get_neuron_layout_context(&neuron).ok()?;
    let [x, y, z, _] = coordinates.as_slice();
    Some([x, y, z].map(|axis| axis.quant_to_u32_unchecked()))
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Which voxel each of some neurons of an area is. None for one that has none
    pub(in crate::feagi_genome) fn voxels_of(&self, area: &CorticalIdentifier, neurons: impl Iterator<Item = u32>) -> Vec<Option<[u32; 3]>> {
        let layout = self.voxel_layout_of(area);
        neurons.map(|neuron| voxel_in(layout.as_ref(), neuron)).collect()
    }

    /// Reads all places of something the engine gives by range. `take` gets each reply, in the order of the ranges, and says how many places
    /// there are. A request waits for a burst, so after the first range several are asked for at once. An error ends it. False if the number
    /// of places changed meanwhile
    async fn read_all_places(
        &mut self,
        most_per_reply: usize,
        query: impl Fn(Range<u32>) -> ConnectomeEditEnum<FIQ>,
        mut take: impl FnMut(ConnectomeEditResultantEnum<FIQ>) -> Result<u32, InspectMemoryError<FIQ>>,
    ) -> Result<bool, InspectMemoryError<FIQ>> {
        let step = most_per_reply as u32;
        let first = self.request_edit(query(0..step)).await?;
        let mut places = take(first)?;
        let mut is_steady = true;
        let mut next = step;
        if next >= places {
            return Ok(is_steady);
        }
        let mut ahead: Vec<_> = (1..RANGES_AT_ONCE).map(|_| self.connectome.clone()).collect();
        while next < places {
            let starts = (next..places).step_by(most_per_reply).take(RANGES_AT_ONCE);
            let round: Vec<Range<u32>> = starts.map(|start| start..start.saturating_add(step).min(places)).collect();
            let mut sent = 0;
            for (requester, range) in ahead.iter_mut().zip(&round[..round.len() - 1]) {
                match requester.try_start_request(NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, query(range.clone()))) {
                    Ok(()) => sent += 1,
                    // The queue is full, so the round ends with this range
                    Err(FeagiRequestResponseError::RequestNotSent(_)) => break,
                    Err(error) => return Err(GenomeConnectomeEditError::from(error).into()),
                }
            }
            // Requests are answered in the order they were sent, so with this reply the others are there too
            let last = self.request_edit(query(round[sent].clone())).await?;
            next = round[sent].end;
            let mut replies = Vec::with_capacity(sent + 1);
            for requester in &mut ahead[..sent] {
                match requester.try_take_reply().map_err(GenomeConnectomeEditError::from)? {
                    Some(NeuralProcessingUnitResultant::ConnectomeEdit(_, reply)) => replies.push(reply.map_err(GenomeConnectomeEditError::from)?),
                    _ => return Err(InspectMemoryError::unexpected()),
                }
            }
            replies.push(last);
            for reply in replies {
                let now = take(reply)?;
                is_steady &= now == places;
                places = now;
            }
        }
        Ok(is_steady)
    }

    /// What a memory area holds. `None` if the area doesn't exist or is not a memory area
    pub(in crate::feagi_genome) async fn query_memories(&mut self, area: &CorticalIdentifier) -> Result<Option<MemoriesHeld>, InspectMemoryError<FIQ>> {
        let Some((_, context)) = self.cortical_areas.get(area) else {
            return Ok(None);
        };
        let index = context.cortical_area_index;
        let mut newest: Option<(MemoryAreaReport, u32)> = None;
        // With the time of the area when it was last recalled or formed, as the replies can be of different bursts
        let mut memories: Vec<(u32, MemoryReport)> = Vec::new();
        self.read_all_places(
            MEMORIES_REPLY_CAPACITY,
            |slots| ConnectomeEditQueryMemories { area: index, slots: slots_of::<FIQ>(slots) }.into(),
            |reply| {
                let ConnectomeEditResultantEnum::QueryMemories(answer) = reply else {
                    return Err(InspectMemoryError::unexpected());
                };
                let Some(held) = answer.0 else {
                    return Ok(0);
                };
                newest = Some((held.area, held.clock));
                memories.extend(held.memories.iter().map(|memory| {
                    let last_use = memory.since_last_recall.unwrap_or(memory.since_formed);
                    (held.clock.wrapping_sub(last_use), *memory)
                }));
                Ok(held.places)
            },
        )
        .await?;
        Ok(newest.map(|(area, clock)| {
            for (last_use, _) in &mut memories {
                *last_use = clock.wrapping_sub(*last_use);
            }
            MemoriesHeld { area, memories }
        }))
    }

    /// One memory, what it saw and its links. Bursts run between queries, so it may be forgotten meanwhile (an error).
    pub(in crate::feagi_genome) async fn inspect_memory(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
    ) -> Result<MemoryDetail, InspectMemoryError<FIQ>> {
        use InspectMemoryError as Error;
        let (_, context) = self.cortical_areas.get(&area).ok_or(Error::CorticalAreaNotFound(area))?;
        if !CSTProcessingMemory::owns_cortical_identifier(&area) {
            return Err(Error::NotMemoryArea(area));
        }
        let query = ConnectomeEditQueryMemory {
            area: context.cortical_area_index,
            birth_number,
        };
        let ConnectomeEditResultantEnum::QueryMemory(answer) = self.request_edit(query.into()).await? else {
            return Err(Error::unexpected());
        };
        let memory = found(answer.0, area)?;

        let mut sources: Vec<CorticalIdentifier> = self
            .memory_inputs
            .keys()
            .filter(|input| input.memory == area)
            .map(|input| input.source)
            .collect();
        self.sort_by_name(&mut sources);
        let mut learned_from = Vec::with_capacity(sources.len());
        for source in sources {
            let neurons = self.query_memory_neurons(area, birth_number, source).await?;
            learned_from.push(MemorySourceSeen { source, neurons });
        }
        Ok(MemoryDetail {
            memory,
            learned_from,
            outgoing: self.links_of_memory(area, birth_number, false).await?,
            incoming: self.links_of_memory(area, birth_number, true).await?,
        })
    }

    async fn query_memory_neurons(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        source: CorticalIdentifier,
    ) -> Result<Option<Vec<MemoryPatternNeuron<u32>>>, InspectMemoryError<FIQ>> {
        let (index, source) = (self.engine_index_of(area)?, self.engine_index_of(source)?);
        let mut seen = None;
        self.read_all_places(
            MEMORY_NEURONS_REPLY_CAPACITY,
            |neurons| ConnectomeEditQueryMemoryNeurons { area: index, birth_number, source, neurons }.into(),
            |reply| {
                let ConnectomeEditResultantEnum::QueryMemoryNeurons(answer) = reply else {
                    return Err(InspectMemoryError::unexpected());
                };
                let Some(held) = found(answer.0, area)? else {
                    return Ok(0);
                };
                let neurons = held.neurons.iter().map(|seen| MemoryPatternNeuron {
                    bursts_before_last: seen.bursts_before_last,
                    neuron: seen.neuron.quant_to_u32_unchecked(),
                });
                seen.get_or_insert_with(Vec::new).extend(neurons);
                Ok(held.places)
            },
        )
        .await?;
        Ok(seen)
    }

    /// The links of a memory in one direction, for every area it has a learned mapping with
    async fn links_of_memory(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        is_incoming: bool,
    ) -> Result<Vec<MemoryLinksWith>, InspectMemoryError<FIQ>> {
        let mut others: Vec<CorticalIdentifier> = self
            .learned_mappings
            .keys()
            .filter_map(|mapping| match is_incoming {
                false => (mapping.source == area).then_some(mapping.destination),
                true => (mapping.destination == area).then_some(mapping.source),
            })
            .collect();
        self.sort_by_name(&mut others);
        let mut linked = Vec::with_capacity(others.len());
        for other in others {
            let mut links = Vec::new();
            let is_steady = self.read_links(area, birth_number, other, is_incoming, &mut links).await?;
            // Slots stay where they are, but a link that was freed meanwhile moved the places of the outgoing ones behind it. Only another
            // number of links shows that. If one was freed and one added, a link can be missing or there twice, until the next look
            if !is_steady && !is_incoming {
                links.clear();
                self.read_links(area, birth_number, other, is_incoming, &mut links).await?;
            }
            linked.push(MemoryLinksWith { other, links });
        }
        Ok(linked)
    }

    /// Adds the links of a memory with one other area to `links`. False if their places changed meanwhile
    async fn read_links(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        other: CorticalIdentifier,
        is_incoming: bool,
        links: &mut Vec<MemoryLink<u32, f32>>,
    ) -> Result<bool, InspectMemoryError<FIQ>> {
        let (index, other) = (self.engine_index_of(area)?, self.engine_index_of(other)?);
        self.read_all_places(
            MEMORY_LINKS_REPLY_CAPACITY,
            |places| {
                let links = match is_incoming {
                    false => MemoryLinkRange::Outgoing(places),
                    true => MemoryLinkRange::Incoming(slots_of::<FIQ>(places)),
                };
                ConnectomeEditQueryMemoryLinks { area: index, birth_number, other, links }.into()
            },
            |reply| {
                let ConnectomeEditResultantEnum::QueryMemoryLinks(answer) = reply else {
                    return Err(InspectMemoryError::unexpected());
                };
                // The one place where weights leave the type the connectome keeps them in
                let Some(MemoryLinksQuantEnum::Float32(held)) = found(answer.0, area)? else {
                    return Ok(0);
                };
                links.extend(held.links.iter().map(|link| MemoryLink {
                    other_end: match link.other_end {
                        MemoryLinkEnd::Memory(birth_number) => MemoryLinkEnd::Memory(birth_number),
                        MemoryLinkEnd::Neuron(neuron) => MemoryLinkEnd::Neuron(neuron.quant_to_u32_unchecked()),
                    },
                    weight: link.weight.quant_to_f32(),
                }));
                Ok(held.places)
            },
        )
        .await
    }

    fn engine_index_of(&self, id: CorticalIdentifier) -> Result<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, InspectMemoryError<FIQ>> {
        let (_, context) = self.cortical_areas.get(&id).ok_or(InspectMemoryError::CorticalAreaNotFound(id))?;
        Ok(context.cortical_area_index)
    }

    /// By name, as people see them, and areas with the same name by ID
    fn sort_by_name(&self, areas: &mut [CorticalIdentifier]) {
        let name = |id: &CorticalIdentifier| self.cortical_areas.get(id).map(|(area, _)| area.metadata.name.as_str());
        areas.sort_by(|a, b| name(a).cmp(&name(b)).then_with(|| a.to_base_64().as_str().cmp(b.to_base_64().as_str())));
    }
}

/// Slots as the engine numbers them. An area has no more than the type counts, so what is beyond that is cut off
fn slots_of<FIQ: FeagiIndexQuantization>(slots: Range<u32>) -> Range<FIQ::NeuronIndexCountQuant> {
    let slot = |at: u32| FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked((at as usize).min(FIQ::NeuronIndexCountQuant::QUANT_MAX_USIZE));
    slot(slots.start)..slot(slots.end)
}

fn found<T, FIQ: FeagiIndexQuantization>(answer: MemoryAnswer<T>, area: CorticalIdentifier) -> Result<T, InspectMemoryError<FIQ>> {
    match answer {
        MemoryAnswer::Found(found) => Ok(found),
        MemoryAnswer::Forgotten => Err(InspectMemoryError::Forgotten),
        MemoryAnswer::NeverFormed => Err(InspectMemoryError::NeverFormed),
        MemoryAnswer::NotMemoryArea => Err(InspectMemoryError::NotMemoryArea(area)),
    }
}
