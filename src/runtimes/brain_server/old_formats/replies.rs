//! The replies the old interface wrote differently from the messages: many as the value of their one field alone (a
//! bare list, number, text or map), two without a body, and one without the fields that are null

use super::connection_info::OldConnectionInfo;
use crate::runtimes::brain_server::request_network::{NetworkRequestCategory, NetworkResponses};
use crate::runtimes::brain_server::circuit_size::circuit_size;
use super::old_leak::AreaWithOldLeak;
use super::registration::LegacyRegistration;
use super::{area_words, as_sent, OldAreaEditRequestCategory, OldCalls};
use feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    AmalgamationHistoryEntry, AmalgamationPendingSummary, CreateAmalgamationDestinationFeagiRequestMessageResponse,
};
use crate::runtimes::brain_server::request_agents::{
    AgentFrameStats, AgentInputRequestCategory, AgentInputResponses, AgentRegistrationResponses, AgentSummary, CreatedArea, RegisteredAgentsResponses,
};
use crate::runtimes::brain_server::request_system::{SystemRequestCategory, SystemResponses};
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{BurstEngineRequestCategory, BurstEngineResponses};
use feagi_genome::genome_worker::genome_server::requests::categories::connectome::{ConnectomeRequestCategory, ConnectomeResponses};
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, CorticalAreaResponses, ForgottenMemories};
use feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    FeagiGenomeRequestCategory, GenomePathMatch, GenomeRequestCategory, GenomeRequests, GenomeResponses,
};
use feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityResponses;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    CorticalMappingRequestCategory, CorticalMappingResponses, ModulatorRequestCategory, ModulatorResponses,
    MorphologyResponses, RegionRequestCategory, RegionResponses,
};
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestReply, SentRequest};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

impl OldCalls for OldAreaEditRequestCategory {}
impl OldCalls for FeagiGenomeRequestCategory {}
impl OldCalls for NetworkRequestCategory {
    fn write(response: NetworkResponses) -> RestReply<NetworkResponses> {
        let body = match &response {
            NetworkResponses::ReadConnectionInfo(Ok(reply)) => bare(&OldConnectionInfo::from(reply)),
            _ => None,
        };
        written(body, response)
    }
}

// The replies about a waiting block, which gave its size where the messages give its port areas

#[derive(Serialize)]
struct OldWaiting<'a> {
    amalgamation_id: &'a str,
    genome_title: &'a str,
    circuit_size: [i32; 3],
}

impl<'a> OldWaiting<'a> {
    fn new(waiting: &'a AmalgamationPendingSummary) -> Self {
        Self { amalgamation_id: &waiting.amalgamation_id, genome_title: &waiting.genome_title, circuit_size: circuit_size(&waiting.port_sizes) }
    }
}

#[derive(Serialize)]
struct OldPending<'a> {
    pending: Option<OldWaiting<'a>>,
}

#[derive(Serialize)]
struct OldHistory<'a> {
    amalgamation_id: &'a str,
    genome_title: &'a str,
    circuit_size: [i32; 3],
    status: &'a str,
    timestamp_ms: i64,
}

impl<'a> OldHistory<'a> {
    fn new(entry: &'a AmalgamationHistoryEntry) -> Self {
        Self {
            amalgamation_id: &entry.amalgamation_id,
            genome_title: &entry.genome_title,
            circuit_size: circuit_size(&entry.port_sizes),
            status: &entry.status,
            timestamp_ms: entry.timestamp_ms,
        }
    }
}

#[derive(Serialize)]
struct OldClone<'a> {
    message: &'a str,
    amalgamation_id: &'a str,
    circuit_size: [i32; 3],
}

/// The reply of placing a waiting block, with the count of classifiers that the old interface had. Blocks bring none
#[derive(Serialize)]
struct OldPlaced<'a> {
    #[serde(flatten)]
    reply: &'a CreateAmalgamationDestinationFeagiRequestMessageResponse,
    imported_classifier_count: u32,
}

/// The json of a value that the old interface sent alone
fn bare(value: &impl Serialize) -> Option<String> {
    serde_json::to_string(value).ok()
}

/// With `body` if the old interface had its own for the response
fn written<Response>(body: Option<String>, response: Response) -> RestReply<Response> {
    match body {
        Some(body) => RestReply::Body(body),
        None => RestReply::AsMessage(response),
    }
}

/// The reply of creating the areas of a unit, without what did not happen. The fields are in the order of their names,
/// as the old interface wrote them
#[derive(Serialize)]
struct CreatedUnit<'a> {
    areas: Vec<AreaWithOldLeak<'a>>,
    cortical_id: &'a str,
    cortical_ids: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    forgotten_memories: Option<&'a [ForgottenMemories]>,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    resized_twins: Option<&'a [CorticalIdentifierBase64]>,
    unit_count: u32,
}

/// The old names the list of an area's settings has always given with a setting. The genome takes none of them
const LISTED_OLD_NAMES: [(&str, &str); 3] =
    [("cortical_dimensions", "dimensions"), ("coordinates_2d", "coordinate_2d"), ("neurons_per_voxel", "cortical_neuron_per_vox_count")];

fn with_old_leaks(areas: &HashMap<CorticalIdentifierBase64, CorticalAreaInfo>) -> HashMap<&CorticalIdentifierBase64, AreaWithOldLeak<'_>> {
    areas.iter().map(|(id, area)| (id, AreaWithOldLeak(area))).collect()
}

pub(super) fn cortical_area(mut response: CorticalAreaResponses) -> RestReply<CorticalAreaResponses> {
    use CorticalAreaResponses::*;
    area_words::in_reply(&mut response);
    if let ReadParameterSchema(Ok(reply)) = &mut response {
        for parameter in &mut reply.parameters {
            let old_names = LISTED_OLD_NAMES.iter().filter(|(key, _)| *key == parameter.key).map(|(_, old)| old.to_string());
            parameter.aliases.extend(old_names);
        }
    }
    let body = match &response {
        CreateCorticalAreaProperties(Ok(reply)) => bare(&AreaWithOldLeak(&reply.info)),
        CreateMultiCorticalAreaProperties(Ok(reply)) => bare(&with_old_leaks(&reply.areas)),
        ReadIpu(Ok(reply)) => bare(&reply.cortical_ids),
        ReadOpu(Ok(reply)) => bare(&reply.cortical_ids),
        ReadCorticalIdNameMapping(Ok(reply)) => bare(&reply.mapping),
        ReadCorticalTypes(Ok(reply)) => bare(&reply.cortical_types),
        ReadCorticalLocations2d(Ok(reply)) => bare(&reply.locations),
        ReadCorticalVisibility(Ok(reply)) => bare(&reply.visibility),
        CreateCorticalNameLocation(Ok(reply)) => bare(&reply.locations),
        CreateCorticalArea(Ok(reply)) => bare(&CreatedUnit {
            areas: reply.areas.iter().map(AreaWithOldLeak).collect(),
            cortical_id: &reply.cortical_id,
            cortical_ids: &reply.cortical_ids,
            forgotten_memories: reply.forgotten_memories.as_deref(),
            message: &reply.message,
            resized_twins: reply.resized_twins.as_deref(),
            unit_count: reply.unit_count,
        }),
        _ => None,
    };
    written(body, response)
}

pub(super) fn neuroplasticity(response: NeuroplasticityResponses) -> RestReply<NeuroplasticityResponses> {
    let body = match &response {
        NeuroplasticityResponses::ReadQueueDepth(Ok(reply)) => bare(&reply.depth),
        _ => None,
    };
    written(body, response)
}

pub(super) fn morphology(response: MorphologyResponses) -> RestReply<MorphologyResponses> {
    use MorphologyResponses::*;
    let body = match &response {
        ReadMorphologyTypes(Ok(reply)) => bare(&reply.types),
        ReadListTypes(Ok(reply)) => bare(&reply.types),
        CreateMorphologyUsage(Ok(reply)) => bare(&reply.usage),
        _ => None,
    };
    written(body, response)
}

impl OldCalls for BurstEngineRequestCategory {
    fn write(response: BurstEngineResponses) -> RestReply<BurstEngineResponses> {
        use BurstEngineResponses::*;
        let body = match &response {
            ReadSimulationTimestep(Ok(reply)) => bare(&reply.simulation_timestep),
            ReadBurstCounter(Ok(reply)) => bare(&reply.burst_count),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for ConnectomeRequestCategory {
    fn write(mut response: ConnectomeResponses) -> RestReply<ConnectomeResponses> {
        use ConnectomeResponses::*;
        area_words::in_connectome_reply(&mut response);
        let body = match &response {
            ReadCorticalAreasListDetailed(Ok(reply)) => bare(&with_old_leaks(&reply.areas)),
            ReadPropertiesMappings(Ok(reply)) => bare(&reply.mappings),
            ReadPropertiesDimensions(Ok(reply)) => bare(&reply.dimensions),
            ReadSynapseCount(Ok(reply)) => bare(&reply.count),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for CorticalMappingRequestCategory {
    fn write(response: CorticalMappingResponses) -> RestReply<CorticalMappingResponses> {
        use CorticalMappingResponses::*;
        let body = match &response {
            ReadMappingList(Ok(reply)) => bare(&reply.mappings),
            CreateMappingProperties(Ok(reply)) => bare(&reply.rules),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for GenomeRequestCategory {
    fn read(call: GenomePathMatch, sent: SentRequest<'_>) -> Result<GenomeRequests, ReadError<GenomeResponses>> {
        // A change as the list gives it
        match call {
            GenomePathMatch::CreateChangesApply(_) => {
                sent.body_as().and_then(super::changes::sent).map(Into::into).ok_or(ReadError::Unreadable)
            }
            _ => as_sent::<Self>(call, sent),
        }
    }

    fn write(response: GenomeResponses) -> RestReply<GenomeResponses> {
        let body = match &response {
            GenomeResponses::ReadCircuits(Ok(reply)) => bare(&reply.circuits),
            GenomeResponses::CreateAmalgamationDestination(Ok(reply)) => bare(&OldPlaced { reply, imported_classifier_count: 0 }),
            GenomeResponses::ReadChanges(Ok(reply)) => super::changes::page(reply),
            GenomeResponses::ReadAmalgamation(Ok(reply)) => bare(&OldPending { pending: reply.pending.as_ref().map(OldWaiting::new) }),
            GenomeResponses::ReadAmalgamationHistory(Ok(reply)) => bare(&reply.history.iter().map(OldHistory::new).collect::<Vec<_>>()),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for ModulatorRequestCategory {
    fn write(response: ModulatorResponses) -> RestReply<ModulatorResponses> {
        use ModulatorResponses::*;
        let body = match &response {
            ReadModulatorTypes(Ok(reply)) => bare(&reply.types),
            DeleteModulator(Ok(_)) | EditModulatorRename(Ok(_)) => Some(String::new()),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for RegionRequestCategory {
    fn write(response: RegionResponses) -> RestReply<RegionResponses> {
        use RegionResponses::*;
        let body = match &response {
            ReadRegions(Ok(reply)) => bare(&reply.region_ids),
            CreateClone(Ok(reply)) => bare(&OldClone {
                message: &reply.message,
                amalgamation_id: &reply.amalgamation_id,
                circuit_size: circuit_size(&reply.port_sizes),
            }),
            ReadRegionTitles(Ok(reply)) => bare(&reply.titles),
            _ => None,
        };
        written(body, response)
    }
}

impl OldCalls for SystemRequestCategory {
    fn write(response: SystemResponses) -> RestReply<SystemResponses> {
        use SystemResponses::*;
        let body = match &response {
            ReadCorticalAreaVisualizationSkipRate(Ok(reply)) => bare(&reply.skip_rate),
            ReadCorticalAreaVisualizationSuppressionThreshold(Ok(reply)) => bare(&reply.threshold),
            ReadVersion(Ok(reply)) => bare(&reply.version),
            ReadVersions(Ok(reply)) => bare(&reply.versions),
            _ => None,
        };
        written(body, response)
    }
}

#[derive(Serialize)]
struct OldSummary<'a> {
    agent_name: &'a str,
    capabilities: BTreeMap<&'static str, bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_registrations: Option<LegacyRegistration>,
}

/// The registration as the program sent it, or if that isn't kept, as its units say
fn registration(units: &[CorticalUnitSpawnRequest], as_sent: Option<&str>) -> LegacyRegistration {
    let sent = as_sent.and_then(|text| serde_json::from_str(text).ok());
    sent.unwrap_or_else(|| LegacyRegistration::from_requests(units))
}

impl<'a> OldSummary<'a> {
    fn of(agent: &'a AgentSummary) -> Self {
        let sends = agent.has_sensors.then_some(["send_sensor_data", "sensory"]);
        let receives = agent.has_motors.then_some(["receive_motor_data", "motor"]);
        Self {
            agent_name: agent.agent_name.as_deref().unwrap_or(""),
            capabilities: sends.into_iter().chain(receives).flatten().map(|word| (word, true)).collect(),
            device_registrations: agent.units.as_ref().map(|units| registration(units, agent.as_sent.as_deref())),
        }
    }
}

#[derive(Serialize)]
struct OldArea<'a> {
    cortical_id: &'a str,
    name: &'a str,
}

/// The old interface wrote an empty name for one that could not be read
fn old_areas(created: &[CreatedArea]) -> Vec<OldArea<'_>> {
    let old = created.iter().map(|area| OldArea {
        cortical_id: &area.cortical_id,
        name: area.name.as_deref().unwrap_or(""),
    });
    old.collect()
}

#[derive(Serialize)]
struct OldRegister<'a> {
    status: &'a str,
    message: String,
    success: bool,
    created: Vec<OldArea<'a>>,
}

#[derive(Serialize)]
struct OldImport<'a> {
    success: bool,
    message: String,
    agent_id: &'a str,
    created: Vec<OldArea<'a>>,
}

pub(super) fn agent_registration(response: AgentRegistrationResponses) -> RestReply<AgentRegistrationResponses> {
    let body = match &response {
        AgentRegistrationResponses::CreateRegister(Ok(reply)) => bare(&OldRegister {
            status: "success",
            message: format!("Agent '{}' registered", reply.agent_id),
            success: true,
            created: old_areas(&reply.created),
        }),
        AgentRegistrationResponses::CreateDeviceRegistrations(Ok(reply)) => bare(&OldImport {
            success: true,
            message: format!("Device registrations imported successfully for agent '{}'", reply.agent_id),
            agent_id: &reply.agent_id,
            created: old_areas(&reply.created),
        }),
        _ => None,
    };
    written(body, response)
}

#[derive(Serialize)]
struct OldRegistrations<'a> {
    device_registrations: LegacyRegistration,
    agent_id: &'a str,
}

pub(super) fn registered_agents(response: RegisteredAgentsResponses) -> RestReply<RegisteredAgentsResponses> {
    let body = match &response {
        RegisteredAgentsResponses::ReadList(Ok(reply)) => bare(&reply.agent_ids),
        RegisteredAgentsResponses::ReadAllCapabilities(Ok(reply)) => bare(
            &reply
                .agents
                .iter()
                .map(|(id, agent)| (id, OldSummary::of(agent)))
                .collect::<BTreeMap<_, _>>(),
        ),
        RegisteredAgentsResponses::ReadDeviceRegistrations(Ok(reply)) => bare(&OldRegistrations {
            device_registrations: registration(reply.units.as_deref().unwrap_or_default(), reply.as_sent.as_deref()),
            agent_id: &reply.agent_id,
        }),
        _ => None,
    };
    written(body, response)
}

/// The old interface named a source with a text, empty without a name
#[derive(Serialize)]
struct OldFrameStats<'a> {
    source_id: &'a str,
    frames_received: u32,
    sequential_frames_received: u32,
}

impl<'a> OldFrameStats<'a> {
    fn of(stats: &'a AgentFrameStats) -> Self {
        Self {
            source_id: stats.source_id.as_deref().unwrap_or(""),
            frames_received: stats.frames_received,
            sequential_frames_received: stats.sequential_frames_received,
        }
    }
}

#[derive(Serialize)]
struct OldSnapshot<'a> {
    frame_stats: Vec<OldFrameStats<'a>>,
}

impl OldCalls for AgentInputRequestCategory {
    fn write(response: AgentInputResponses) -> RestReply<AgentInputResponses> {
        let body = match &response {
            AgentInputResponses::ReadSensorSnapshotLast(Ok(reply)) => bare(&OldSnapshot {
                frame_stats: reply.frame_stats.iter().map(OldFrameStats::of).collect(),
            }),
            _ => None,
        };
        written(body, response)
    }
}
