//! Requests about what the brain holds: lists and counts of its areas, neurons and synapses. All but the learning switches and
//! single memories are answered from the genome, which knows them without asking the connectome

use super::cortical_area::{cortical_area_info, neuron_count_of};
use super::learning::learning_frozen;
use super::memory_inspection::memory_neuron;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::genome_worker::genome_server::requests::unit_codes;
// Other categories have stats of their own, so this name is not unique in the prelude
use crate::genome_worker::genome_server::requests::categories::connectome::{ConnectomeCorticalTypeGroup, ReadStatsFeagiRequestMessageResponse};
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

pub(crate) async fn connectome_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<ConnectomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
) -> bool {
    responder
        .try_process_next(async |request: ConnectomeRequests| match &request {
            ConnectomeRequests::Nothing => ConnectomeResponses::Nothing,
            ConnectomeRequests::ReadCorticalAreasListDetailed(_) => {
                let areas = graph
                    .cortical_areas
                    .keys()
                    .filter_map(|id| Some((id.to_base_64(), cortical_area_info(graph, id)?)))
                    .collect();
                ConnectomeResponses::ReadCorticalAreasListDetailed(Ok(ReadCorticalAreasListDetailedFeagiRequestMessageResponse { areas }))
            }
            ConnectomeRequests::ReadCorticalAreaListTypes(_) => {
                ConnectomeResponses::ReadCorticalAreaListTypes(Ok(ReadCorticalAreaListTypesFeagiRequestMessageResponse {
                    types: areas_by_unit(graph),
                }))
            }
            ConnectomeRequests::ReadPropertiesMappings(_) => {
                let mappings = graph
                    .cortical_areas
                    .iter()
                    .filter(|(_, (_, context))| !context.outgoing_mappings.is_empty())
                    .map(|(id, (_, context))| {
                        let mut destinations: Vec<_> = context.outgoing_mappings.iter().map(|destination| destination.to_base_64()).collect();
                        destinations.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                        (id.to_base_64(), destinations)
                    })
                    .collect();
                ConnectomeResponses::ReadPropertiesMappings(Ok(ReadPropertiesMappingsFeagiRequestMessageResponse { mappings }))
            }
            ConnectomeRequests::ReadStats(_) => ConnectomeResponses::ReadStats(Ok(ReadStatsFeagiRequestMessageResponse {
                neuron_count: graph.cortical_areas.values().map(|(area, _)| neuron_count_of(area)).sum(),
                cortical_area_count: graph.cortical_areas.len() as u64,
            })),
            // Counted as the stats do
            ConnectomeRequests::ReadNeuronCount(_) => ConnectomeResponses::ReadNeuronCount(Ok(ReadNeuronCountFeagiRequestMessageResponse {
                count: i64::try_from(graph.cortical_areas.values().map(|(area, _)| neuron_count_of(area)).sum::<u64>()).unwrap_or(i64::MAX),
            })),
            ConnectomeRequests::ReadCorticalAreasListSummary(_) => {
                let areas = graph
                    .cortical_areas
                    .iter()
                    .map(|(id, (area, _))| CorticalAreaSummary {
                        cortical_id: id.to_base_64(),
                        cortical_name: area.metadata.name.clone(),
                    })
                    .collect();
                ConnectomeResponses::ReadCorticalAreasListSummary(Ok(ReadCorticalAreasListSummaryFeagiRequestMessageResponse { areas }))
            }
            ConnectomeRequests::ReadSynapseCount(_) => ConnectomeResponses::ReadSynapseCount(Ok(ReadSynapseCountFeagiRequestMessageResponse {
                count: i64::try_from(graph.total_synapse_count()).unwrap_or(i64::MAX),
            })),
            ConnectomeRequests::ReadLearningFrozen(_) => ConnectomeResponses::ReadLearningFrozen(learning_frozen(graph).await),
            ConnectomeRequests::ReadMemoryNeuron(request) => ConnectomeResponses::ReadMemoryNeuron(memory_neuron(graph, request).await),
            ConnectomeRequests::ReadPropertiesDimensions(_) => {
                ConnectomeResponses::ReadPropertiesDimensions(Ok(ReadPropertiesDimensionsFeagiRequestMessageResponse { dimensions: [0, 0, 0] }))
            }
            ConnectomeRequests::CreateBatchNeuronOperations(_) => {
                ConnectomeResponses::CreateBatchNeuronOperations(Ok(CreateBatchNeuronOperationsFeagiRequestMessageResponse { processed: 0 }))
            }
            ConnectomeRequests::CreateBatchSynapseOperations(_) => {
                ConnectomeResponses::CreateBatchSynapseOperations(Ok(CreateBatchSynapseOperationsFeagiRequestMessageResponse { processed: 0 }))
            }
            ConnectomeRequests::ReadPaths(_) => ConnectomeResponses::ReadPaths(Ok(ReadPathsFeagiRequestMessageResponse { paths: Vec::new() })),
            ConnectomeRequests::ReadPath(_) => ConnectomeResponses::ReadPath(Ok(ReadPathFeagiRequestMessageResponse { paths: Vec::new() })),
            ConnectomeRequests::CreateRebuild(_) => ConnectomeResponses::CreateRebuild(Ok(CreateRebuildFeagiRequestMessageResponse {
                message: "Not yet implemented".to_string(),
            })),
            ConnectomeRequests::CreateClear(_) => ConnectomeResponses::CreateClear(Ok(CreateClearFeagiRequestMessageResponse {
                message: "Not yet implemented".to_string(),
            })),
            ConnectomeRequests::ReadValidation(_) => {
                ConnectomeResponses::ReadValidation(Ok(ReadValidationFeagiRequestMessageResponse { valid: true }))
            }
            ConnectomeRequests::ReadTopology(_) => ConnectomeResponses::ReadTopology(Ok(ReadTopologyFeagiRequestMessageResponse { layers: 0 })),
            ConnectomeRequests::CreateOptimize(_) => ConnectomeResponses::CreateOptimize(Ok(CreateOptimizeFeagiRequestMessageResponse {
                message: "Not yet implemented".to_string(),
            })),
            ConnectomeRequests::ReadConnectivityMatrix(_) => {
                ConnectomeResponses::ReadConnectivityMatrix(Ok(ReadConnectivityMatrixFeagiRequestMessageResponse { matrix: Vec::new() }))
            }
            ConnectomeRequests::CreateNeuronsBatch(_) => {
                ConnectomeResponses::CreateNeuronsBatch(Ok(CreateNeuronsBatchFeagiRequestMessageResponse { processed: 0 }))
            }
            ConnectomeRequests::CreateSynapsesBatch(_) => {
                ConnectomeResponses::CreateSynapsesBatch(Ok(CreateSynapsesBatchFeagiRequestMessageResponse { processed: 0 }))
            }
            ConnectomeRequests::ReadCorticalAreasTransforming(_) => {
                ConnectomeResponses::ReadCorticalAreasTransforming(Ok(ReadCorticalAreasTransformingFeagiRequestMessageResponse { areas: Vec::new() }))
            }
            ConnectomeRequests::ReadAreaNeurons(_) => {
                ConnectomeResponses::ReadAreaNeurons(Ok(ReadAreaNeuronsFeagiRequestMessageResponse { neurons: Vec::new() }))
            }
            ConnectomeRequests::ReadFireQueueArea(_) => {
                ConnectomeResponses::ReadFireQueueArea(Ok(ReadFireQueueAreaFeagiRequestMessageResponse { entries: Default::default() }))
            }
            ConnectomeRequests::ReadStatsCorticalCumulative(_) => {
                ConnectomeResponses::ReadStatsCorticalCumulative(Ok(ReadStatsCorticalCumulativeFeagiRequestMessageResponse { total_fires: 0 }))
            }
            ConnectomeRequests::ReadCumulativeStats(_) => {
                ConnectomeResponses::ReadCumulativeStats(Ok(ReadCumulativeStatsFeagiRequestMessageResponse { total_bursts: 0 }))
            }
            _ => ConnectomeRequestCategory::not_implemented_response(&request),
        })
        .await
        .is_ok()
}

/// The sensor and motor areas by kind of unit. The key is that of the unit without the letter that says if it is a sensor or a motor, as
/// programs know it from the old core
fn areas_by_unit<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> HashMap<String, ConnectomeCorticalTypeGroup> {
    let mut types: HashMap<String, ConnectomeCorticalTypeGroup> = HashMap::new();
    for (id, (area, _)) in &graph.cortical_areas {
        let Some(unit_area) = area.get_unit_area() else { continue };
        let unit = unit_area.unit();
        let group = types
            .entry(unit_codes::unit_key(unit).get(1..).unwrap_or_default().to_string())
            .or_insert_with(|| ConnectomeCorticalTypeGroup {
                title: unit.definition().name.to_string(),
                cortical_ids: Vec::new(),
                group_ids: Vec::new(),
            });
        group.cortical_ids.push(id.to_base_64());
        group.group_ids.push(unit_area.group());
    }
    for group in types.values_mut() {
        group.cortical_ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        group.group_ids.sort_unstable();
        group.group_ids.dedup();
    }
    types
}
