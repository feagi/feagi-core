//! Requests that stop and start learning, give learned weights back their start, and tell what a memory area holds

use super::cortical_area::cortical_area_info;
use super::cortical_mapping::find_cortical_id;
use super::memory_inspection::{memory_item, on_page, LARGEST_PAGE_SIZE};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::CorticalSubType;
use crate::data::genomes::designer::{GenomeConnectomeEditError, GenomeDesigner, LearningEditError};
use crate::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaResetWeightsItem, MemoryCorticalAreaParameters};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Memories on a page of the detail of a memory area, if the request doesn't say
const PAGE_SIZE: u32 = 20;

pub(super) async fn learning_frozen<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
) -> Result<ReadLearningFrozenFeagiRequestMessageResponse, ReadLearningFrozenFeagiRequestMessageError> {
    let frozen = graph
        .frozen_learning()
        .await
        .map_err(|_| ReadLearningFrozenFeagiRequestMessageError::IntrospectionUnavailable)?;
    Ok(ReadLearningFrozenFeagiRequestMessageResponse {
        memory_areas: frozen.memory_areas.iter().map(|id| id.to_base_64()).collect(),
        mappings: frozen
            .mappings
            .iter()
            .map(|(source, destination)| [source.to_base_64(), destination.to_base_64()])
            .collect(),
    })
}

pub(super) async fn set_area_frozen<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditLearningFrozenFeagiRequestMessage,
) -> Result<EditLearningFrozenFeagiRequestMessageResponse, EditLearningFrozenFeagiRequestMessageError> {
    use EditLearningFrozenFeagiRequestMessageError as Error;
    let area = find_cortical_id(graph, &request.cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    graph.set_memory_area_frozen(area, request.frozen).await.map_err(|error| match error {
        LearningEditError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        LearningEditError::NotMemoryArea(_) => Error::NotAMemoryArea,
        LearningEditError::EngineDamaged => Error::EngineDamaged,
        LearningEditError::MappingNotFound { .. } | LearningEditError::MappingDoesNotLearn { .. } | LearningEditError::Connectome(_) => {
            Error::ConnectomeEditFailed
        }
    })?;
    Ok(EditLearningFrozenFeagiRequestMessageResponse {
        cortical_area: request.cortical_area,
        frozen: request.frozen,
    })
}

/// Only an unknown source is an error, as in the old core. An unknown destination has no mapping from it
pub(super) async fn mapping_frozen<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &ReadPlasticityFrozenFeagiRequestMessage,
) -> Result<ReadPlasticityFrozenFeagiRequestMessageResponse, ReadPlasticityFrozenFeagiRequestMessageError> {
    use ReadPlasticityFrozenFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let frozen = match find_cortical_id(graph, &request.dst_cortical_area) {
        Some(destination) => graph
            .is_mapping_frozen(source, destination)
            .await
            .map_err(|_| Error::IntrospectionUnavailable)?,
        None => None,
    };
    Ok(ReadPlasticityFrozenFeagiRequestMessageResponse {
        src_cortical_area: request.src_cortical_area,
        dst_cortical_area: request.dst_cortical_area,
        frozen,
    })
}

pub(super) async fn set_mapping_frozen<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditPlasticityFrozenFeagiRequestMessage,
) -> Result<EditPlasticityFrozenFeagiRequestMessageResponse, EditPlasticityFrozenFeagiRequestMessageError> {
    use EditPlasticityFrozenFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let destination = find_cortical_id(graph, &request.dst_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    graph
        .set_mapping_frozen(source, destination, request.frozen)
        .await
        .map_err(|error| match error {
            LearningEditError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
            LearningEditError::MappingNotFound { .. } => Error::MappingNotFound,
            LearningEditError::MappingDoesNotLearn { .. } => Error::MappingDoesNotLearn,
            LearningEditError::EngineDamaged => Error::EngineDamaged,
            LearningEditError::NotMemoryArea(_) | LearningEditError::Connectome(_) => Error::ConnectomeEditFailed,
        })?;
    Ok(EditPlasticityFrozenFeagiRequestMessageResponse {
        src_cortical_area: request.src_cortical_area,
        dst_cortical_area: request.dst_cortical_area,
        frozen: request.frozen,
    })
}

pub(super) async fn reset_mapping_weights<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditResetMappingWeightsFeagiRequestMessage,
) -> Result<EditResetMappingWeightsFeagiRequestMessageResponse, EditResetMappingWeightsFeagiRequestMessageError> {
    use EditResetMappingWeightsFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let destination = find_cortical_id(graph, &request.dst_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let reset = graph.reset_mapping_weights(source, destination).await.map_err(|error| match error {
        LearningEditError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        LearningEditError::MappingNotFound { .. } => Error::MappingNotFound,
        LearningEditError::MappingDoesNotLearn { .. } => Error::MemoryInputHasNoWeights,
        LearningEditError::EngineDamaged => Error::EngineDamaged,
        LearningEditError::NotMemoryArea(_) | LearningEditError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(EditResetMappingWeightsFeagiRequestMessageResponse {
        src_cortical_area: request.src_cortical_area,
        dst_cortical_area: request.dst_cortical_area,
        synapses_reset: reset.synapses,
        weight: reset.weight,
    })
}

/// Resets the weights into several areas. All are looked up first, so one that does not exist refuses all
pub(super) async fn reset_incoming_weights<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditResetWeightsFeagiRequestMessage,
) -> Result<EditResetWeightsFeagiRequestMessageResponse, EditResetWeightsFeagiRequestMessageError> {
    use EditResetWeightsFeagiRequestMessageError as Error;
    if request.area_list.is_empty() {
        return Err(Error::EmptyAreaList);
    }
    let areas: Vec<CorticalIdentifier> = request
        .area_list
        .iter()
        .map(|id| find_cortical_id(graph, id))
        .collect::<Option<_>>()
        .ok_or(Error::CorticalAreaNotFound)?;
    let resets = graph.reset_incoming_weights(&areas).await.map_err(|error| match error {
        LearningEditError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        LearningEditError::EngineDamaged => Error::EngineDamaged,
        LearningEditError::NotMemoryArea(_)
        | LearningEditError::MappingNotFound { .. }
        | LearningEditError::MappingDoesNotLearn { .. }
        | LearningEditError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(EditResetWeightsFeagiRequestMessageResponse {
        results: request
            .area_list
            .iter()
            .zip(resets)
            .map(|(id, reset)| CorticalAreaResetWeightsItem {
                cortical_id: *id,
                mappings_reset: reset.mappings,
                synapses_reset: reset.synapses,
            })
            .collect(),
    })
}

/// What a memory area holds, with a page of its memories. The page of memory neuron IDs is always empty: the memories of this core are named
/// by their number
pub(super) async fn memory_detail<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &ReadMemoryFeagiRequestMessage,
) -> Result<ReadMemoryFeagiRequestMessageResponse, ReadMemoryFeagiRequestMessageError> {
    use ReadMemoryFeagiRequestMessageError as Error;
    let id = find_cortical_id(graph, &request.cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    if !CSTProcessingMemory::owns_cortical_identifier(&id) {
        return Err(Error::NotAMemoryArea);
    }
    let info = cortical_area_info(graph, &id).ok_or(Error::CorticalAreaNotFound)?;
    let page = request.page.unwrap_or(0);
    let page_size = request.page_size.unwrap_or(PAGE_SIZE).clamp(1, LARGEST_PAGE_SIZE);
    let skip = page.saturating_mul(page_size);
    let mut held = graph
        .query_memories(&id)
        .await
        .ok()
        .flatten()
        .ok_or(Error::IntrospectionUnavailable)?;
    let report = held.area;
    // An area recalls or forms one memory per burst at the most, so two are only equal if they were read in different bursts
    held.memories.sort_unstable_by_key(|(since_last_use, memory)| (*since_last_use, memory.birth_number));
    let (links_in, links_out) = links_of(graph, id).await.map_err(|_| Error::IntrospectionUnavailable)?;
    let mut upstream: Vec<u32> = graph
        .memory_inputs
        .keys()
        .filter(|input| input.memory == id)
        .filter_map(|input| Some(graph.get_cortical_area(&input.source)?.1.cortical_area_index.quant_to_u32_unchecked()))
        .collect();
    upstream.sort_unstable();
    Ok(ReadMemoryFeagiRequestMessageResponse {
        cortical_id: request.cortical_id,
        cortical_idx: info.cortical_idx,
        cortical_name: info.cortical_name,
        short_term_neuron_count: u64::from(report.memories.saturating_sub(report.long_term)),
        long_term_neuron_count: u64::from(report.long_term),
        memory_parameters: MemoryCorticalAreaParameters {
            temporal_depth: info.temporal_depth.ok_or(Error::NotAMemoryArea)?,
            longterm_mem_threshold: info.neuron_longterm_mem_threshold,
            lifespan_growth_rate: info.neuron_lifespan_growth_rate as f32,
            init_lifespan: info.neuron_init_lifespan,
            mp_learning_enabled: info.mp_learning_enabled.unwrap_or(false),
        },
        upstream_cortical_area_count: upstream.len() as u64,
        upstream_cortical_area_indices: upstream,
        // Each memory is one pattern
        upstream_pattern_cache_size: u64::from(report.memories),
        incoming_synapse_count: info.incoming_synapse_count + links_in,
        outgoing_synapse_count: info.outgoing_synapse_count + links_out,
        total_memory_neuron_ids: u64::from(report.memories),
        page,
        page_size,
        memory_neuron_ids: Vec::new(),
        // By what was read, not by the count of the area, which can be of a later burst
        has_more: (skip.saturating_add(page_size) as usize) < held.memories.len(),
        memories: on_page(held.memories, page, page_size).map(|(_, memory)| memory_item(&memory)).collect(),
    })
}

/// Learned links into and out of an area
async fn links_of<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    id: CorticalIdentifier,
) -> Result<(u64, u64), GenomeConnectomeEditError<FIQ>> {
    let pairs: Vec<(CorticalIdentifier, CorticalIdentifier)> = graph
        .get_learned_mappings()
        .keys()
        .filter(|pair| pair.source == id || pair.destination == id)
        .map(|pair| (pair.source, pair.destination))
        .collect();
    let (mut links_in, mut links_out) = (0, 0);
    for (source, destination) in pairs {
        let links = graph
            .query_learned_mapping(source, destination)
            .await?
            .map_or(0, |report| u64::from(report.links));
        if destination == id {
            links_in += links;
        }
        if source == id {
            links_out += links;
        }
    }
    Ok((links_in, links_out))
}
