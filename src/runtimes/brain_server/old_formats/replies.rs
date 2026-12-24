//! The replies the old interface wrote differently from the messages: many as the value of their one field alone (a
//! bare list, number, text or map), two without a body, and one without the fields that are null

use super::circuit_size::circuit_size;
use super::{as_sent, OldCalls};
use feagi_genome::genome_worker::genome_server::requests::categories::genome::{AmalgamationHistoryEntry, AmalgamationPendingSummary};
use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, RegisteredAgentsRequestCategory, RegisteredAgentsResponses};
use crate::runtimes::brain_server::request_system::{SystemRequestCategory, SystemResponses};
use feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{BurstEngineRequestCategory, BurstEngineResponses};
use feagi_genome::genome_worker::genome_server::requests::categories::connectome::{ConnectomeRequestCategory, ConnectomeResponses};
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, CorticalAreaResponses, ForgottenMemories};
use feagi_genome::genome_worker::genome_server::requests::categories::evolution::EvolutionRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    FeagiGenomeRequestCategory, GenomePathMatch, GenomeRequestCategory, GenomeRequests, GenomeResponses,
};
use feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityResponses;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    AgentRequestCategory, CorticalMappingRequestCategory, CorticalMappingResponses, ModulatorRequestCategory, ModulatorResponses,
    MorphologyResponses, RegionRequestCategory, RegionResponses,
};
use feagi_genome::genome_worker::genome_server::requests::categories::training::TrainingRequestCategory;
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestReply, SentRequest};
use serde::Serialize;

impl OldCalls for AgentRequestCategory {}
impl OldCalls for AgentInputRequestCategory {}
impl OldCalls for EvolutionRequestCategory {}
impl OldCalls for FeagiGenomeRequestCategory {}
impl OldCalls for TrainingRequestCategory {}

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
    areas: &'a [CorticalAreaInfo],
    cortical_id: &'a str,
    cortical_ids: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    forgotten_memories: Option<&'a [ForgottenMemories]>,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    resized_twins: Option<&'a [CorticalIdentifierBase64]>,
    unit_count: u32,
}

pub(super) fn cortical_area(response: CorticalAreaResponses) -> RestReply<CorticalAreaResponses> {
    use CorticalAreaResponses::*;
    let body = match &response {
        ReadIpu(Ok(reply)) => bare(&reply.cortical_ids),
        ReadOpu(Ok(reply)) => bare(&reply.cortical_ids),
        ReadCorticalIdNameMapping(Ok(reply)) => bare(&reply.mapping),
        ReadCorticalTypes(Ok(reply)) => bare(&reply.cortical_types),
        ReadCorticalLocations2d(Ok(reply)) => bare(&reply.locations),
        ReadCorticalVisibility(Ok(reply)) => bare(&reply.visibility),
        CreateCorticalNameLocation(Ok(reply)) => bare(&reply.locations),
        CreateCorticalArea(Ok(reply)) => bare(&CreatedUnit {
            areas: &reply.areas,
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
    fn write(response: ConnectomeResponses) -> RestReply<ConnectomeResponses> {
        use ConnectomeResponses::*;
        let body = match &response {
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

impl OldCalls for RegisteredAgentsRequestCategory {
    fn write(response: RegisteredAgentsResponses) -> RestReply<RegisteredAgentsResponses> {
        let body = match &response {
            RegisteredAgentsResponses::ReadList(Ok(reply)) => bare(&reply.agent_ids),
            _ => None,
        };
        written(body, response)
    }
}
