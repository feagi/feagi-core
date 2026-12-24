//! What programs ask about the agents that are registered, under the paths the old core had for it. Agents themselves
//! register and send over the network, not here

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use std::collections::BTreeMap;

/// What one registered agent does
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgentSummary {
    /// Empty if the agent has none
    pub agent_name: String,
    /// The names of what it does, each true
    pub capabilities: BTreeMap<String, bool>,
    /// What it registered, if that was asked for
    pub units: Option<Vec<CorticalUnitSpawnRequest>>,
    /// The registration the program sent, if that was asked for and is kept
    pub as_sent: Option<String>,
}

/// What one agent has sent since it registered
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentFrameStats {
    /// The name the agent registered with
    pub source_id: String,
    /// Frames of values that were taken. Refused ones don't count, and it starts from 0 when the agent registers again
    pub frames_received: u64,
    /// Frames that go to the brain one after another, and not newest first. Always 0, as there are none
    pub sequential_frames_received: u64,
}

define_request_message_category! {
    category_name: "RegisteredAgents",
    base_path: "v1/agent",
    category_description: "The agents that are registered",
    read: {
        "List": {
            path: "list",
            description: "Get the names of all registered agents, and the node of those without a name",
            alloc_only: true,
            response: {
                agent_ids: Vec<String>, "The name of every agent, or its node if it has none. Never two of the same",
            },
        },
        "AllCapabilities": {
            path: "capabilities/all",
            description: "Get what every registered agent does",
            alloc_only: true,
            payload: {
                agent_type: Option<String>, "Only agents of this type. Every agent's type is unknown",
                capability: Option<String>, "Only agents that do one of these, separated by commas",
                include_device_registrations: Option<bool>, "Say what each agent registered",
            },
            response: {
                agents: BTreeMap<String, AgentSummary>, "By the name in the list of agents",
            },
        },
        "DeviceRegistrations": {
            path: ":agent_id<String>/device_registrations",
            path_item_descriptions: {
                agent_id: "The name in the list of agents",
            },
            description: "Get what an agent registered last, also after it left",
            alloc_only: true,
            response: {
                units: Vec<CorticalUnitSpawnRequest>, "Empty for an unknown agent",
                agent_id: String, "The agent that was asked about",
                as_sent: Option<String>, "The registration the program sent, if it is kept",
            },
        },
    },
}

define_request_message_category! {
    category_name: "AgentInput",
    base_path: "v1/input",
    category_description: "What agents send to the brain",
    read: {
        "SensorSnapshotLast": {
            path: "sensor_snapshot/last",
            description: "Count the frames that agents sent. Two answers with the same numbers mean that nothing came in between. The values in the frames are not kept, so they are not in the answer",
            alloc_only: true,
            response: {
                frame_stats: Vec<AgentFrameStats>, "One entry for every registered agent that has sent something",
            },
        },
    },
}
