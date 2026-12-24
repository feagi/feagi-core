//! What programs ask about agents, and registering over REST, under the paths the old core had for it. Agents that send and
//! receive register over the network, not here

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use std::collections::BTreeMap;

/// What one registered agent does
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgentSummary {
    /// None if the agent gave none
    pub agent_name: Option<String>,
    /// Whether it registered a sensor
    pub has_sensors: bool,
    /// Whether it registered a motor
    pub has_motors: bool,
    /// What it registered, if that was asked for
    pub units: Option<Vec<CorticalUnitSpawnRequest>>,
    /// The registration the program sent, if that was asked for and is kept
    pub as_sent: Option<String>,
}

/// Which agents are asked about. With both false, none
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentsWith {
    pub sensors: bool,
    pub motors: bool,
}

/// What one agent has sent since it registered
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentFrameStats {
    /// The name the agent registered with. None if it gave none
    pub source_id: Option<String>,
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
                only: Option<AgentsWith>, "Only agents with one of these",
                include_units: Option<bool>, "Say what each agent registered",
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
                units: Option<Vec<CorticalUnitSpawnRequest>>, "None for an unknown agent",
                agent_id: String, "The agent that was asked about",
                as_sent: Option<String>, "The registration the program sent, if it is kept",
            },
        },
    },
}

/// An area with another size or number of channels than asked for
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RegistrationSizeConflict {
    pub cortical_id: String,
    pub name: String,
    pub asked: [u32; 3],
    pub found: [u32; 3],
}

/// An area made for a registration
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CreatedArea {
    pub cortical_id: String,
    /// None if it could not be read
    pub name: Option<String>,
}

/// Why a registration over REST was refused. Nothing was made or kept, unless the message says otherwise
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum RegisterAgentError {
    #[error("Registration declares different dimensions than {} existing area(s); registration does not resize areas", .0.len())]
    SizeDiffers(Vec<RegistrationSizeConflict>),
    #[error("motor rate_hz {rate_hz} exceeds burst frequency {bursts_per_second}")]
    MotorRateRefused { rate_hz: f32, bursts_per_second: f64 },
    #[error("{0}")]
    Refused(String),
    #[error("The brain is too busy to keep the registration. Try again")]
    Busy,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for RegisterAgentError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "AgentRegistration",
    base_path: "v1/agent",
    category_description: "Registering agents over REST",
    create: {
        "Register": {
            path: "register",
            description: "Make the areas of an agent's units and keep what it registered. No agent is connected by this",
            alloc_only: true,
            payload: {
                agent_id: String,
                units: Vec<CorticalUnitSpawnRequest>,
                motor_rate_hz: Option<f32>, "At most the burst rate",
                as_sent: Option<String>, "The registration the program sent, with all its fields. Only given back",
            },
            response: {
                status: String,
                message: String,
                success: bool,
                created: Vec<CreatedArea>,
            },
            error: RegisterAgentError,
        },
        "DeviceRegistrations": {
            path: ":agent_id<String>/device_registrations",
            path_item_descriptions: {
                agent_id: "Agent ID",
            },
            description: "Replace what an agent registered, and make the areas its units lack",
            alloc_only: true,
            payload: {
                units: Vec<CorticalUnitSpawnRequest>,
                as_sent: Option<String>, "The registration the program sent, with all its fields. Only given back",
            },
            response: {
                success: bool,
                message: String,
                agent_id: String,
                created: Vec<CreatedArea>,
            },
            error: RegisterAgentError,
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
