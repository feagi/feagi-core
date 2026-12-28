//! Requests about what the brain holds: lists and counts of its areas, neurons and synapses. All but the learning switches and
//! single memories are answered from the genome, which knows them without asking the connectome

use super::cortical_area::{cortical_area_info, neuron_count_of};
use super::learning::learning_frozen;
use super::memory_inspection::memory_neuron;
use super::neuron_state::read_neuron_state;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, NotForgotten};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_interop::node::agent_uuid::{AgentUuidBytes, AGENT_UUID_TEXT_LENGTH};
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::unit_codes;
// Other categories have stats of their own, so this name is not unique in the prelude
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::{
    AgentAreasInfo, AgentUnitInfo, ConnectomeCorticalTypeGroup, ForgetAgentError, ReadStatsFeagiRequestMessageResponse,
};
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

pub(in crate::feagi_genome) async fn connectome_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<ConnectomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    told_scope: &mut Option<String>,
) -> bool {
    responder
        .try_process_next(async |request: ConnectomeRequests| match &request {
            ConnectomeRequests::Nothing => ConnectomeResponses::Nothing,
            ConnectomeRequests::ReadCorticalAreasListDetailed(_) => {
                graph.refresh_learned_synapse_counts().await;
                let areas = graph
                    .cortical_areas
                    .keys()
                    .filter_map(|id| Some((id.to_base_64(), cortical_area_info(graph, id)?)))
                    .collect();
                ConnectomeResponses::ReadCorticalAreasListDetailed(Ok(ReadCorticalAreasListDetailedFeagiRequestMessageResponse { areas }))
            }
            ConnectomeRequests::ReadAgentAreas(_) => ConnectomeResponses::ReadAgentAreas(Ok(agent_areas(graph))),
            ConnectomeRequests::DeleteAgentAreas(request) => ConnectomeResponses::DeleteAgentAreas(forget_agent(graph, &request.agent_uuid)),
            ConnectomeRequests::EditAgentAreasScope(request) => ConnectomeResponses::EditAgentAreasScope(tell_scope(told_scope, &request.scope).inspect(|told| {
                graph.adopt_owner_scope(&told.scope);
            })),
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
            ConnectomeRequests::ReadSynapseCount(_) => {
                graph.refresh_learned_synapse_counts().await;
                ConnectomeResponses::ReadSynapseCount(Ok(ReadSynapseCountFeagiRequestMessageResponse {
                    count: i64::try_from(graph.total_synapse_count()).unwrap_or(i64::MAX),
                }))
            }
            ConnectomeRequests::ReadLearningFrozen(_) => ConnectomeResponses::ReadLearningFrozen(learning_frozen(graph).await),
            ConnectomeRequests::ReadNeuronState(request) => ConnectomeResponses::ReadNeuronState(read_neuron_state(graph, request).await),
            ConnectomeRequests::ReadMemoryNeuron(request) => ConnectomeResponses::ReadMemoryNeuron(memory_neuron(graph, request).await),
            _ => ConnectomeRequestCategory::not_implemented_response(&request),
        })
        .await
        .is_ok()
}

fn uuid_text(uuid: AgentUuidBytes) -> String {
    uuid.write_uuid_text(&mut [0; AGENT_UUID_TEXT_LENGTH]).to_string()
}

/// The records of the agents, and the sensor and motor areas of nobody
fn agent_areas<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> ReadAgentAreasFeagiRequestMessageResponse {
    let mut records: Vec<_> = graph.owner_records().iter().collect();
    records.sort_by_key(|(uuid, _)| uuid.get_id_bytes());
    let agents = records
        .into_iter()
        .map(|(uuid, record)| AgentAreasInfo {
            agent_uuid: uuid_text(*uuid),
            label: (!record.label.is_empty()).then(|| record.label.as_str().to_string()),
            connected: graph.is_owner_connected(record),
            units: record
                .units
                .iter()
                .map(|unit| AgentUnitInfo {
                    kind: unit_codes::unit_key(unit.kind).to_string(),
                    asked_group: unit.asked_group,
                    group: unit.group,
                    cortical_area_ids: unit.areas.iter().map(|id| id.to_base_64()).collect(),
                })
                .collect(),
        })
        .collect();
    let mut unowned_sensor_area_ids = Vec::new();
    let mut unowned_motor_area_ids = Vec::new();
    for id in graph.cortical_areas.keys() {
        let list = match id {
            CorticalIdentifier::Sensor(_) => &mut unowned_sensor_area_ids,
            CorticalIdentifier::Motor(_) => &mut unowned_motor_area_ids,
            _ => continue,
        };
        if graph.owner_of(id).is_none() {
            list.push(id.to_base_64());
        }
    }
    unowned_sensor_area_ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    unowned_motor_area_ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    ReadAgentAreasFeagiRequestMessageResponse {
        agents,
        unowned_sensor_area_ids,
        unowned_motor_area_ids,
        scope: graph.owner_scope().map(str::to_string),
    }
}

fn forget_agent<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    agent_uuid: &str,
) -> Result<DeleteAgentAreasFeagiRequestMessageResponse, ForgetAgentError> {
    let uuid = AgentUuidBytes::from_uuid_text(agent_uuid).map_err(|_| ForgetAgentError::NotAnAgentId)?;
    let areas = graph.forget_disconnected_owner(&uuid).map_err(|refused| match refused {
        NotForgotten::Unknown => ForgetAgentError::UnknownAgent,
        NotForgotten::Connected => ForgetAgentError::AgentConnected,
    })?;
    Ok(DeleteAgentAreasFeagiRequestMessageResponse { cortical_area_ids: areas.iter().map(|id| id.to_base_64()).collect() })
}

/// Remembers the scope for the loads to come. It never drops an agent of the running brain, which may be saved next
fn tell_scope(
    told_scope: &mut Option<String>,
    scope: &str,
) -> Result<EditAgentAreasScopeFeagiRequestMessageResponse, EditAgentAreasScopeFeagiRequestMessageError> {
    let scope = scope.trim();
    if scope.is_empty() {
        return Err(EditAgentAreasScopeFeagiRequestMessageError::EmptyScope);
    }
    *told_scope = Some(scope.to_string());
    Ok(EditAgentAreasScopeFeagiRequestMessageResponse { scope: scope.to_string() })
}

/// Without a brain only the scope is taken, as it is for the brain that is loaded next
pub(in crate::feagi_genome) async fn connectome_without_brain(
    responder: &FeagiCategoryResponder<ConnectomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    told_scope: &mut Option<String>,
) -> bool {
    responder
        .try_process_next(async |request: ConnectomeRequests| match &request {
            ConnectomeRequests::EditAgentAreasScope(request) => ConnectomeResponses::EditAgentAreasScope(tell_scope(told_scope, &request.scope)),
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
