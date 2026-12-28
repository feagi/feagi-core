//! The calls about "IO plates" as the old interface had them, for the Brain Visualizer and Studio. A plate is what the brain keeps of
//! an agent. They are turned into the genome's calls about agents

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::{
    ConnectomeRequestCategory, DeleteAgentAreasFeagiRequestMessage,
    EditAgentAreasScopeFeagiRequestMessage, ForgetAgentError, ReadAgentAreasFeagiRequestMessage, ReadCorticalAreasListDetailedFeagiRequestMessage,
};
use std::collections::{BTreeMap, HashMap};

use super::OldCalls;

/// The requester of the genome's calls about what the brain holds
pub(super) type Connectome = FeagiCategoryRequester<ConnectomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// The distance between two plates along x
// Voxels of the view, not a quantity of the brain: fixed
const PLATE_SPACING: i32 = 100;

/// One agent
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IoPlate {
    pub owner_agent_uuid: String,
    pub label: Option<String>,
    /// Where a viewer lays the plate out
    pub anchor: [i32; 3],
    pub input_area_ids: Vec<CorticalIdentifierBase64>,
    pub output_area_ids: Vec<CorticalIdentifierBase64>,
    pub connected: bool,
    /// The group the agent itself asks for, for those of its areas that are in another one
    pub local_indexes: BTreeMap<String, u16>,
}

/// The sensor and motor areas of no agent
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnassignedIoAreas {
    pub input_area_ids: Vec<CorticalIdentifierBase64>,
    pub output_area_ids: Vec<CorticalIdentifierBase64>,
}

/// Why an agent was not forgotten
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum UnlockPlateError {
    #[error(transparent)]
    Forget(ForgetAgentError),
    #[error("This isn't available yet")]
    NotImplemented,
}

impl FeagiMessageError for UnlockPlateError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "AgentPlate",
    base_path: "v1/connectome",
    category_description: "The agents and their areas, as the old interface named them",
    read: {
        "IoPlates": {
            path: "io_plates",
            description: "Get the agents and their sensor and motor areas. Whoever can reach FEAGI can read these agent IDs and use them",
            alloc_only: true,
            response: {
                plates: Vec<IoPlate>, "One per agent",
                unassigned: UnassignedIoAreas,
            },
        },
    },
    create: {
        "IoPlatesUnlock": {
            path: "io_plates/unlock",
            description: "Forget an agent. Its areas and their connections stay",
            alloc_only: true,
            payload: {
                owner_agent_uuid: String,
            },
            response: {
                unlocked_area_ids: Vec<CorticalIdentifierBase64>,
                removed_mapping_count: u32, "Always 0, as connections stay",
            },
            error: UnlockPlateError,
        },
    },
    edit: {
        "IoPlatesMove": {
            path: "io_plates/move",
            description: "Moving all areas of an agent together. This isn't available yet",
            alloc_only: true,
            payload: {
                owner_agent_uuid: String,
                anchor: [i32; 3],
            },
            response: {
                owner_agent_uuid: String,
            },
            error: {
                NotAvailable: "Moving all areas of an agent together isn't possible yet. Move them one at a time",
            },
        },
        "IoPlateScope": {
            path: "io_plate_scope",
            description: "Say where the brains are that are loaded from now on. The running brain keeps its agents",
            alloc_only: true,
            payload: {
                scope: String,
            },
            response: {
                scope: String,
                dropped_plate_ids: Vec<String>, "Always empty, as the running brain keeps its agents",
            },
            error: {
                EmptyScope: "scope must not be empty",
            },
        },
    },
}

impl OldCalls for AgentPlateRequestCategory {}

/// Sends a call on to the genome in its words, and gives its answer. None if the genome's worker is gone
pub(super) async fn answer_plates(genome: &mut Connectome, request: AgentPlateRequests) -> Option<AgentPlateResponses> {
    Some(match request {
        AgentPlateRequests::Nothing => AgentPlateResponses::Nothing,
        AgentPlateRequests::ReadIoPlates(_) => AgentPlateResponses::ReadIoPlates(Ok(plates(genome).await?)),
        AgentPlateRequests::CreateIoPlatesUnlock(sent) => {
            let reply = genome.request(DeleteAgentAreasFeagiRequestMessage::new(sent.owner_agent_uuid)).await.ok()?;
            AgentPlateResponses::CreateIoPlatesUnlock(
                reply
                    .map(|reply| CreateIoPlatesUnlockFeagiRequestMessageResponse {
                        unlocked_area_ids: reply.cortical_area_ids,
                        removed_mapping_count: 0,
                    })
                    .map_err(UnlockPlateError::Forget),
            )
        }
        AgentPlateRequests::EditIoPlatesMove(_) => {
            AgentPlateResponses::EditIoPlatesMove(Err(EditIoPlatesMoveFeagiRequestMessageError::NotAvailable))
        }
        AgentPlateRequests::EditIoPlateScope(sent) => {
            let reply = genome.request(EditAgentAreasScopeFeagiRequestMessage::new(sent.scope)).await.ok()?;
            AgentPlateResponses::EditIoPlateScope(match reply {
                Ok(reply) => Ok(EditIoPlateScopeFeagiRequestMessageResponse {
                    scope: reply.scope,
                    dropped_plate_ids: Vec::new(),
                }),
                // The only refusal of the genome
                Err(_) => Err(EditIoPlateScopeFeagiRequestMessageError::EmptyScope),
            })
        }
    })
}

async fn plates(genome: &mut Connectome) -> Option<ReadIoPlatesFeagiRequestMessageResponse> {
    let kept = genome.request(ReadAgentAreasFeagiRequestMessage {}).await.ok()?.ok()?;
    let detailed = genome.request(ReadCorticalAreasListDetailedFeagiRequestMessage {}).await.ok()?.ok()?;
    // Which side an area is on, for those of agents
    let areas: HashMap<&str, _> = detailed.areas.iter().map(|(id, area)| (id.as_str(), area)).collect();
    let is_output = |id: &CorticalIdentifierBase64| areas.get(id.as_str()).is_some_and(|area| area.cortical_group == "OPU");
    // The first plate is right of all sensor and motor areas, the others follow it
    let io_areas = || areas.values().filter(|area| matches!(area.cortical_group.as_str(), "IPU" | "OPU"));
    let right_end = |area: &[i32; 3], size: &[u32; 3]| area[0].saturating_add(i32::try_from(size[0]).unwrap_or(i32::MAX));
    let base = [
        io_areas().map(|area| right_end(&area.coordinates_3d, &area.cortical_dimensions)).max().map_or(0, |end| end.saturating_add(PLATE_SPACING)),
        io_areas().map(|area| area.coordinates_3d[1]).min().unwrap_or_default(),
        io_areas().map(|area| area.coordinates_3d[2]).min().unwrap_or_default(),
    ];
    let mut anchor = base;
    let plates = kept
        .agents
        .into_iter()
        .map(|agent| {
            let moved = agent.units.iter().filter(|unit| unit.asked_group != unit.group);
            let local_indexes = moved.flat_map(|unit| unit.cortical_area_ids.iter().map(|id| (id.as_str().to_string(), unit.asked_group))).collect();
            let (output_area_ids, input_area_ids) = agent.units.into_iter().flat_map(|unit| unit.cortical_area_ids).partition(|id| is_output(id));
            let plate = IoPlate {
                owner_agent_uuid: agent.agent_uuid,
                label: agent.label,
                anchor,
                input_area_ids,
                output_area_ids,
                connected: agent.connected,
                local_indexes,
            };
            anchor[0] = anchor[0].saturating_add(PLATE_SPACING);
            plate
        })
        .collect();
    Some(ReadIoPlatesFeagiRequestMessageResponse {
        plates,
        unassigned: UnassignedIoAreas { input_area_ids: kept.unowned_sensor_area_ids, output_area_ids: kept.unowned_motor_area_ids },
    })
}
