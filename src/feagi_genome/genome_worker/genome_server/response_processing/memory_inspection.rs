//! Answers what one memory of a memory area is, what it learned from and what it is linked to

use super::cortical_mapping::find_cortical_id;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, InspectMemoryError, MemoryLinksWith, MemorySourceSeen};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::{
    MemoryLinkItem, MemoryLinksItem, MemoryPatternNeuronItem, MemorySourceItem,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::MemoryItem;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::memory_inspection::{MemoryLink, MemoryLinkEnd, MemoryReport};
use std::cmp::Reverse;

/// The most memories, neurons or links on a page
pub(super) const LARGEST_PAGE_SIZE: u32 = 32;

/// The items of a page. Those before it are passed over
pub(super) fn on_page<T>(items: Vec<T>, page: u32, page_size: u32) -> impl Iterator<Item = T> {
    items.into_iter().skip(page.saturating_mul(page_size) as usize).take(page_size as usize)
}

/// The number people see. Counts from 1, while birth numbers count from 0
fn number_of(birth_number: u32) -> u64 {
    u64::from(birth_number) + 1
}

pub(super) fn memory_item(memory: &MemoryReport) -> MemoryItem {
    MemoryItem {
        number: number_of(memory.birth_number),
        is_long_term: memory.bursts_left.is_none(),
        times_recalled: memory.recalls,
        bursts_since_last_recall: memory.since_last_recall,
        bursts_since_formed: memory.since_formed,
        bursts_left: memory.bursts_left,
    }
}

pub(super) async fn memory_neuron<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &ReadMemoryNeuronFeagiRequestMessage,
) -> Result<ReadMemoryNeuronFeagiRequestMessageResponse, ReadMemoryNeuronFeagiRequestMessageError> {
    use ReadMemoryNeuronFeagiRequestMessageError as Error;
    let area = find_cortical_id(graph, &request.cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    // 0 and numbers beyond the last birth number were never given to a memory
    let birth_number = request
        .number
        .checked_sub(1)
        .and_then(|birth_number| u32::try_from(birth_number).ok())
        .ok_or(Error::MemoryNeverFormed)?;
    let page = request.page.unwrap_or(0);
    let detail = graph
        .inspect_memory(area, birth_number)
        .await
        .map_err(|error| match error {
            InspectMemoryError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
            InspectMemoryError::NotMemoryArea(_) => Error::NotAMemoryArea,
            InspectMemoryError::Forgotten => Error::MemoryForgotten,
            InspectMemoryError::NeverFormed => Error::MemoryNeverFormed,
            InspectMemoryError::Connectome(_) => Error::IntrospectionUnavailable,
        })?;
    Ok(ReadMemoryNeuronFeagiRequestMessageResponse {
        cortical_id: request.cortical_id,
        cortical_name: name_of(graph, &area),
        memory: memory_item(&detail.memory),
        page,
        page_size: LARGEST_PAGE_SIZE,
        learned_from: detail.learned_from.into_iter().map(|source| source_item(graph, source, page)).collect(),
        outgoing: detail.outgoing.into_iter().map(|links| links_item(graph, links, page)).collect(),
        incoming: detail.incoming.into_iter().map(|links| links_item(graph, links, page)).collect(),
    })
}

fn name_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifier) -> String {
    graph
        .get_cortical_area(id)
        .map(|(area, _)| area.metadata.name.clone())
        .unwrap_or_default()
}

/// The earliest burst first, and the lowest neuron first in a burst
fn source_item<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, seen: MemorySourceSeen, page: u32) -> MemorySourceItem {
    let is_kept = seen.neurons.is_some();
    let mut neurons = seen.neurons.unwrap_or_default();
    neurons.sort_unstable_by_key(|seen| (Reverse(seen.bursts_before_last), seen.neuron));
    let total = neurons.len() as u32;
    let shown: Vec<_> = on_page(neurons, page, LARGEST_PAGE_SIZE).collect();
    let voxels = graph.voxels_of(&seen.source, shown.iter().map(|seen| seen.neuron));
    MemorySourceItem {
        cortical_id: seen.source.to_base_64(),
        cortical_name: name_of(graph, &seen.source),
        neurons_kept: is_kept,
        neuron_count: total,
        neurons: shown
            .iter()
            .zip(voxels)
            .map(|(seen, voxel)| MemoryPatternNeuronItem {
                voxel,
                bursts_before_last: seen.bursts_before_last,
            })
            .collect(),
    }
}

/// The strongest link first
fn links_item<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, with: MemoryLinksWith, page: u32) -> MemoryLinksItem {
    let place = |link: &MemoryLink<u32, f32>| match link.other_end {
        MemoryLinkEnd::Memory(place) | MemoryLinkEnd::Neuron(place) => place,
    };
    let mut links = with.links;
    links.sort_unstable_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| place(a).cmp(&place(b))));
    let total = links.len() as u32;
    let shown: Vec<_> = on_page(links, page, LARGEST_PAGE_SIZE).collect();
    let voxels = graph.voxels_of(&with.other, shown.iter().map(place));
    MemoryLinksItem {
        cortical_id: with.other.to_base_64(),
        cortical_name: name_of(graph, &with.other),
        link_count: total,
        links: shown
            .iter()
            .zip(voxels)
            .map(|(link, voxel)| match link.other_end {
                MemoryLinkEnd::Memory(birth_number) => MemoryLinkItem {
                    number: Some(number_of(birth_number)),
                    voxel: None,
                    weight: link.weight,
                },
                MemoryLinkEnd::Neuron(_) => MemoryLinkItem {
                    number: None,
                    voxel,
                    weight: link.weight,
                },
            })
            .collect(),
    }
}
