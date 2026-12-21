//! Answers what one memory of a memory area is, what it learned from and what it is linked to

use super::cortical_mapping::find_cortical_id;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::genomes::designer::{GenomeDesigner, InspectMemoryError, LinkedTo, MemoryLinksWith, MemorySourceSeen};
use crate::genome_worker::genome_server::requests::categories::connectome::{
    MemoryLinkItem, MemoryLinksItem, MemoryPatternNeuronItem, MemorySourceItem,
};
use crate::genome_worker::genome_server::requests::categories::cortical_area::MemoryItem;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::memory_inspection::{MemoryReport, MOST_PER_MEMORY_PAGE};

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
    let page_size = MOST_PER_MEMORY_PAGE as u32;
    let detail = graph
        .inspect_memory(area, birth_number, page.saturating_mul(page_size))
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
        page_size,
        learned_from: detail.learned_from.into_iter().map(|source| source_item(graph, source)).collect(),
        outgoing: detail.outgoing.into_iter().map(|links| links_item(graph, links)).collect(),
        incoming: detail.incoming.into_iter().map(|links| links_item(graph, links)).collect(),
    })
}

fn name_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifier) -> String {
    graph
        .get_cortical_area(id)
        .map(|(area, _)| area.metadata.name.clone())
        .unwrap_or_default()
}

fn source_item<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, seen: MemorySourceSeen) -> MemorySourceItem {
    let is_kept = seen.neurons.is_some();
    let (total, neurons) = seen.neurons.unwrap_or_default();
    MemorySourceItem {
        cortical_id: seen.source.to_base_64(),
        cortical_name: name_of(graph, &seen.source),
        neurons_kept: is_kept,
        neuron_count: total,
        neurons: neurons
            .into_iter()
            .map(|neuron| MemoryPatternNeuronItem {
                voxel: neuron.voxel,
                bursts_before_last: neuron.bursts_before_last,
            })
            .collect(),
    }
}

fn links_item<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, with: MemoryLinksWith) -> MemoryLinksItem {
    MemoryLinksItem {
        cortical_id: with.other.to_base_64(),
        cortical_name: name_of(graph, &with.other),
        link_count: with.total,
        links: with
            .links
            .into_iter()
            .map(|(to, weight)| match to {
                LinkedTo::Memory(birth_number) => MemoryLinkItem {
                    number: Some(number_of(birth_number)),
                    voxel: None,
                    weight,
                },
                LinkedTo::Voxel(voxel) => MemoryLinkItem { number: None, voxel, weight },
            })
            .collect(),
    }
}
