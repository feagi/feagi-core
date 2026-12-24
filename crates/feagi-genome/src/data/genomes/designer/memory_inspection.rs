//! Asks the connectome about single memories, without pausing it

use super::*;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::CorticalSubType;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_burst::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons, MemoriesPage,
    MemoryAnswer, MemoryLinkDirection, MemoryLinkEnd, MemoryNeuronsPage, MemoryReport,
};

/// Why a memory can't be shown
#[derive(Debug, thiserror::Error)]
pub(crate) enum InspectMemoryError<FIQ: FeagiIndexQuantization> {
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

/// A neuron that fired in the pattern of a memory
pub(crate) struct PatternVoxel {
    /// None if the source has no voxels
    pub(crate) voxel: Option<[u32; 3]>,
    pub(crate) bursts_before_last: u16,
}

/// What a memory saw in one source
pub(crate) struct MemorySourceSeen {
    pub(crate) source: CorticalIdentifier,
    /// All neurons that fired there, and a page of them. None if the connectome does not keep them
    pub(crate) neurons: Option<(u32, Vec<PatternVoxel>)>,
}

/// Where a link of a memory leads to or comes from
pub(crate) enum LinkedTo {
    /// By birth number
    Memory(u32),
    /// None if the area has no voxels
    Voxel(Option<[u32; 3]>),
}

/// The links of a memory with one other area
pub(crate) struct MemoryLinksWith {
    pub(crate) other: CorticalIdentifier,
    /// All of them, not only those of the page
    pub(crate) total: u32,
    pub(crate) links: Vec<(LinkedTo, f32)>,
}

pub(crate) struct MemoryDetail {
    pub(crate) memory: MemoryReport,
    pub(crate) learned_from: Vec<MemorySourceSeen>,
    pub(crate) outgoing: Vec<MemoryLinksWith>,
    pub(crate) incoming: Vec<MemoryLinksWith>,
}

impl<FIQ: FeagiIndexQuantization> InspectMemoryError<FIQ> {
    fn unexpected() -> Self {
        Self::Connectome(FeagiRequestResponseError::UnexpectedResponse.into())
    }
}

/// The voxel of a neuron. None if the area has none, or no such neuron
fn voxel_in<FIQ: FeagiIndexQuantization>(layout: Option<&NeuronLayoutVoxel<FIQ>>, neuron: u32) -> Option<[u32; 3]> {
    let neuron = CorticalAreaNeuronLocalIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron as usize);
    let coordinates = layout?.get_neuron_layout_context(&neuron).ok()?;
    let [x, y, z, _] = coordinates.as_slice();
    Some([x, y, z].map(|axis| axis.quant_to_u32_unchecked()))
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// What a memory area holds, with a page of its memories, the one recalled or formed most recently first. `None` if the area doesn't exist
    /// or is not a memory area
    pub(crate) async fn query_memories(
        &mut self,
        area: &CorticalIdentifier,
        skip: u32,
        most: u32,
    ) -> Result<Option<MemoriesPage>, GenomeConnectomeEditError<FIQ>> {
        let Some((_, context)) = self.cortical_areas.get(area) else {
            return Ok(None);
        };
        let query = ConnectomeEditQueryMemories {
            area: context.cortical_area_index,
            skip,
            most,
        };
        let ConnectomeEditResultantEnum::QueryMemories(answer) = self.request_edit(query.into()).await? else {
            return Err(FeagiRequestResponseError::UnexpectedResponse.into());
        };
        Ok(answer.0)
    }

    /// One memory: what it is, what it saw in each source, and its links. The first `skip` neurons of each source and links of each area are
    /// left out. The connectome is asked once per source and per linked area, and bursts go on in between, so the memory can be forgotten on
    /// the way. That is the error then, as each question names it by birth number
    pub(crate) async fn inspect_memory(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        skip: u32,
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
            let neurons = self.query_memory_neurons(area, birth_number, source, skip).await?;
            let layout = self.voxel_layout_of(&source);
            learned_from.push(MemorySourceSeen {
                source,
                neurons: neurons.map(|page| {
                    let voxels = page.neurons.iter().map(|seen| PatternVoxel {
                        voxel: voxel_in(layout.as_ref(), seen.neuron),
                        bursts_before_last: seen.bursts_before_last,
                    });
                    (page.total, voxels.collect())
                }),
            });
        }
        Ok(MemoryDetail {
            memory,
            learned_from,
            outgoing: self.links_of_memory(area, birth_number, MemoryLinkDirection::Outgoing, skip).await?,
            incoming: self.links_of_memory(area, birth_number, MemoryLinkDirection::Incoming, skip).await?,
        })
    }

    async fn query_memory_neurons(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        source: CorticalIdentifier,
        skip: u32,
    ) -> Result<Option<MemoryNeuronsPage>, InspectMemoryError<FIQ>> {
        let query = ConnectomeEditQueryMemoryNeurons {
            area: self.engine_index_of(area)?,
            birth_number,
            source: self.engine_index_of(source)?,
            skip,
        };
        let ConnectomeEditResultantEnum::QueryMemoryNeurons(answer) = self.request_edit(query.into()).await? else {
            return Err(InspectMemoryError::unexpected());
        };
        found(answer.0, area)
    }

    /// The links of a memory in one direction, for every area it has a learned mapping with
    async fn links_of_memory(
        &mut self,
        area: CorticalIdentifier,
        birth_number: u32,
        direction: MemoryLinkDirection,
        skip: u32,
    ) -> Result<Vec<MemoryLinksWith>, InspectMemoryError<FIQ>> {
        let mut others: Vec<CorticalIdentifier> = self
            .learned_mappings
            .keys()
            .filter_map(|mapping| match direction {
                MemoryLinkDirection::Outgoing => (mapping.source == area).then_some(mapping.destination),
                MemoryLinkDirection::Incoming => (mapping.destination == area).then_some(mapping.source),
            })
            .collect();
        self.sort_by_name(&mut others);
        let mut linked = Vec::with_capacity(others.len());
        for other in others {
            let query = ConnectomeEditQueryMemoryLinks {
                area: self.engine_index_of(area)?,
                birth_number,
                other: self.engine_index_of(other)?,
                direction,
                skip,
            };
            let ConnectomeEditResultantEnum::QueryMemoryLinks(answer) = self.request_edit(query.into()).await? else {
                return Err(InspectMemoryError::unexpected());
            };
            let page = found(answer.0, area)?;
            let layout = self.voxel_layout_of(&other);
            let links = page.links.iter().map(|link| {
                let to = match link.other_end {
                    MemoryLinkEnd::Memory(birth_number) => LinkedTo::Memory(birth_number),
                    MemoryLinkEnd::Neuron(neuron) => LinkedTo::Voxel(voxel_in(layout.as_ref(), neuron)),
                };
                (to, link.weight)
            });
            linked.push(MemoryLinksWith {
                other,
                total: page.total,
                links: links.collect(),
            });
        }
        Ok(linked)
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

fn found<T, FIQ: FeagiIndexQuantization>(answer: MemoryAnswer<T>, area: CorticalIdentifier) -> Result<T, InspectMemoryError<FIQ>> {
    match answer {
        MemoryAnswer::Found(found) => Ok(found),
        MemoryAnswer::Forgotten => Err(InspectMemoryError::Forgotten),
        MemoryAnswer::NeverFormed => Err(InspectMemoryError::NeverFormed),
        MemoryAnswer::NotMemoryArea => Err(InspectMemoryError::NotMemoryArea(area)),
    }
}
