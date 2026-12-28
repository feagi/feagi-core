//! Connectome requests: inspecting, exporting and importing the neurons, synapses and cortical
//! areas of the running brain. Converted from the old `connectome` endpoints, for reference only

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use std::collections::HashMap;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use super::cortical_area::{CorticalAreaInfo, MemoryItem};

/// All cortical areas of one cortical subtype
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ConnectomeCorticalTypeGroup {
    /// Human readable name of the subtype
    pub title: String,
    /// Base64 cortical IDs of this subtype, sorted
    pub cortical_ids: Vec<CorticalIdentifierBase64>,
    /// Group IDs used by this subtype, sorted
    pub group_ids: Vec<u16>,
}

/// A neuron of a source that fired in the pattern of a memory
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::feagi_genome) struct MemoryPatternNeuronItem {
    /// None if the source has no voxels
    pub voxel: Option<[u32; 3]>,
    /// How many bursts before the last one of the pattern it fired
    pub bursts_before_last: u16,
}

/// What a memory learned from one source
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::feagi_genome) struct MemorySourceItem {
    pub cortical_id: CorticalIdentifierBase64,
    pub cortical_name: String,
    /// If the core keeps which neurons fired there. It only does for a source it can play back into a twin. Of any other it keeps a
    /// fingerprint, from which the neurons can't be told
    pub neurons_kept: bool,
    /// All that are kept. 0 if none fired there, if the memory is older than this connection, or if they are not kept
    pub neuron_count: u32,
    /// The requested page of them, the earliest burst first
    pub neurons: Vec<MemoryPatternNeuronItem>,
}

/// A learned connection of a memory
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::feagi_genome) struct MemoryLinkItem {
    /// The memory at the other end, if that is a memory area
    pub number: Option<u64>,
    /// The voxel at the other end, if it is any other area
    pub voxel: Option<[u32; 3]>,
    pub weight: f32,
}

/// The learned connections of a memory with one area
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::feagi_genome) struct MemoryLinksItem {
    pub cortical_id: CorticalIdentifierBase64,
    pub cortical_name: String,
    /// All of them, not only those of the page
    pub link_count: u32,
    /// The requested page of them, the strongest first
    pub links: Vec<MemoryLinkItem>,
}

pub type ReadNeuronStateFeagiRequestMessageError = crate::feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::FireRecordError;

/// The fields of a neuron state reply, by the names tools know from the previous engine
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeuronStateField {
    MembranePotential,
    Threshold,
    ThresholdLimit,
    LeakCoefficient,
    RestingPotential,
    NeuronType,
    RefractoryPeriod,
    RefractoryCountdown,
    Excitability,
    ConsecutiveFireCount,
    ConsecutiveFireLimit,
    SnoozePeriod,
    MpChargeAccumulation,
    RateEma,
    RateTarget,
    HomeostatRegulated,
    HomeostaticLeakCurrent,
}

impl NeuronStateField {
    pub const ALL: [Self; 17] = [
        Self::MembranePotential,
        Self::Threshold,
        Self::ThresholdLimit,
        Self::LeakCoefficient,
        Self::RestingPotential,
        Self::NeuronType,
        Self::RefractoryPeriod,
        Self::RefractoryCountdown,
        Self::Excitability,
        Self::ConsecutiveFireCount,
        Self::ConsecutiveFireLimit,
        Self::SnoozePeriod,
        Self::MpChargeAccumulation,
        Self::RateEma,
        Self::RateTarget,
        Self::HomeostatRegulated,
        Self::HomeostaticLeakCurrent,
    ];
}

/// An agent the brain keeps areas for
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentAreasInfo {
    /// With hyphens
    pub agent_uuid: String,
    /// What the agent calls itself, if anything
    pub label: Option<String>,
    pub connected: bool,
    pub units: Vec<AgentUnitInfo>,
}

/// One unit of an agent
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentUnitInfo {
    /// The kind of sensor or motor
    pub kind: String,
    /// The group the agent asked for
    pub asked_group: u16,
    /// The group the unit is in
    pub group: u16,
    pub cortical_area_ids: Vec<CorticalIdentifierBase64>,
}

/// Why an agent was not forgotten
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ForgetAgentError {
    #[error("That is not a valid agent ID. Nothing was changed")]
    NotAnAgentId,
    #[error("The brain keeps no cortical areas for this agent ID. Nothing was changed")]
    UnknownAgent,
    #[error("This agent is connected. Disconnect it first. Nothing was changed")]
    AgentConnected,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl FeagiMessageError for ForgetAgentError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "Connectome",
    base_path: "v1/connectome",
    category_description: "Inspection, statistics, export and import of the connectome (neurons, synapses and cortical areas)",
    read: {
        "AgentAreas": {
            path: "agent_areas",
            description: "Get the agents the brain keeps sensor and motor areas for, and the areas that no agent has. Whoever can reach FEAGI can read these agent IDs and use them",
            alloc_only: true,
            response: {
                agents: Vec<AgentAreasInfo>, "By agent ID",
                unowned_sensor_area_ids: Vec<CorticalIdentifierBase64>,
                unowned_motor_area_ids: Vec<CorticalIdentifierBase64>,
                scope: Option<String>, "Where the brain's agents were registered, if that was said",
            },
        },
        "CorticalAreasListDetailed": {
            path: "cortical_areas/list/detailed",
            description: "Get every cortical area with all its properties",
            alloc_only: true,
            flatten: true,
            response: {
                areas: HashMap<CorticalIdentifierBase64, CorticalAreaInfo>, "Cortical area per cortical ID",
            },
        },
        "CorticalAreaListTypes": {
            path: "cortical_area/list/types",
            description: "Get the cortical areas grouped by cortical subtype, with their IDs and group IDs",
            alloc_only: true,
            flatten: true,
            response: {
                types: HashMap<String, ConnectomeCorticalTypeGroup>, "Group per cortical subtype (e.g. svi, mot)",
            },
        },
        "PropertiesMappings": {
            path: "properties/mappings",
            description: "Get all cortical area mappings",
            alloc_only: true,
            response: {
                mappings: HashMap<CorticalIdentifierBase64, Vec<CorticalIdentifierBase64>>, "Destination cortical IDs per source cortical ID",
            },
        },
        "Snapshot": {
            path: "snapshot",
            description: "Get a count of cortical areas and brain regions",
            response: {
                cortical_area_count: u64,
                brain_region_count: u64,
            },
        },
        "Stats": {
            path: "stats",
            description: "Get neuron and cortical area counts",
            response: {
                neuron_count: u64,
                cortical_area_count: u64,
            },
        },
        "NeuronCount": {
            path: "neuron_count",
            description: "Get the total number of neurons",
            response: {
                count: i64,
            },
        },
        "SynapseCount": {
            path: "synapse_count",
            description: "Get the total number of synapses",
            response: {
                count: i64,
            },
        },
        "NeuronPropertiesById": { // cannot be implemented
            path: "neuron/:neuron_id<u64>/properties",
            path_item_descriptions: {
                neuron_id: "Neuron ID",
            },
            description: "Get the properties of a neuron, by ID in the path",
            alloc_only: true,
            response: {
                properties: HashMap<CorticalIdentifierBase64, serde_json::Value>,
            },
        },
        "NeuronProperties": {
            path: "neuron_properties",
            description: "Get the properties of a neuron, by ID in the query",
            alloc_only: true,
            payload: {
                neuron_id: u64,
            },
            response: {
                properties: HashMap<CorticalIdentifierBase64, serde_json::Value>,
            },
        },
        "NeuronState": {
            path: "cortical_area/:cortical_id<String>/neuron_state",
            path_item_descriptions: {
                cortical_id: "Base64 ID of the cortical area",
            },
            description: "Get the state of the neurons of a cortical area, as columns. A reply holds as many neurons as fit in 18 kB",
            alloc_only: true,
            payload: {
                fields: Option<String>, "Names separated by commas. All fields if left out",
                skip: Option<u32>, "Neurons of earlier pages, as `next_skip` gave",
                limit: Option<u32>, "The most neurons wanted",
            },
            response: {
                cortical_id: String,
                count: u32, "Neurons in this reply",
                total: u32, "Neurons of the area that can be read. 0 for a memory area",
                next_skip: Option<u32>, "`skip` of the next page, if there is one",
                x: Vec<u32>,
                y: Vec<u32>,
                z: Vec<u32>,
                fields: std::collections::BTreeMap<NeuronStateField, Vec<Option<f32>>>, "By name, aligned with x, y and z. null where the neuron has no such value",
            },
            error: ReadNeuronStateFeagiRequestMessageError,
        },
        "MemoryNeuron": {
            path: "memory_neuron",
            description: "Get one memory of a memory area: its age and use, what it learned from and its learned connections",
            alloc_only: true,
            payload: {
                cortical_id: CorticalIdentifierBase64, "Base64 ID of a memory cortical area",
                number: u64, "Number of the memory in its area, from 1, as cortical_area/memory lists it. Never given to another memory",
                page: Option<u32>, "0-based page of the neurons of each source and of the connections with each area (default 0)",
            },
            response: {
                cortical_id: CorticalIdentifierBase64,
                cortical_name: String,
                memory: MemoryItem,
                page: u32,
                page_size: u32, "Most neurons per source, and connections per area, on a page",
                learned_from: Vec<MemorySourceItem>, "The areas the memory area learns from now, by name",
                outgoing: Vec<MemoryLinksItem>, "Learned connections from the memory, per area, by name",
                incoming: Vec<MemoryLinksItem>, "Learned connections to the memory, per area, by name",
            },
            error: {
                CorticalAreaNotFound: "No cortical area has that ID",
                NotAMemoryArea: "The cortical area is not a memory area",
                MemoryForgotten: "The area formed that memory and has forgotten it since. Its number is not used again",
                MemoryNeverFormed: "The area has not formed a memory with that number",
                IntrospectionUnavailable: "The engine cannot provide memory runtime detail",
            },
        },
        "LearningFrozen": {
            path: "learning_frozen",
            description: "Get every memory area and connection whose learning is stopped",
            alloc_only: true,
            response: {
                memory_areas: Vec<CorticalIdentifierBase64>,
                mappings: Vec<[CorticalIdentifierBase64; 2]>, "[source area ID, destination area ID] pairs",
            },
            error: {
                IntrospectionUnavailable: "The connectome did not answer",
            },
        },
        "Download": { // cannot be implemented as is, instead return the struct
            path: "download",
            description: "Export the whole connectome",
            alloc_only: true,
            response: {
                connectome: serde_json::Value, "Serialized connectome snapshot",
            },
        },
        "PropertiesDimensions": {
            path: "properties/dimensions",
            description: "The sizes of the brain. This isn't available yet",
            alloc_only: true,
            response: {
                dimensions: [u32; 3],
            },
        },
    },
    create: {
        "Upload": {
            path: "upload", // cannot be implemented as is
            description: "Import a whole connectome snapshot, replacing the current one",
            alloc_only: true,
            payload: {
                connectome: serde_json::Value, "Serialized connectome snapshot",
            },
            response: {
                message: String,
            },
            error: {
                InvalidSnapshot: "The data is not a valid connectome snapshot",
            },
        },
    },
    edit: {
        "AgentAreasScope": {
            path: "agent_areas/scope",
            description: "Say where the running brain is. If its agents were registered somewhere else, they are forgotten. Areas and connections stay",
            alloc_only: true,
            payload: {
                scope: String, "Any text that names the place, such as the ID of an experiment",
            },
            response: {
                scope: String,
                forgotten_agent_uuids: Vec<String>,
            },
            error: {
                EmptyScope: "Give a scope that isn't empty. Nothing was changed",
            },
        },
    },
    delete: {
        "AgentAreas": {
            path: "agent_areas",
            description: "Forget an agent. Its cortical areas and their connections stay, and the next agent that fits gets them",
            alloc_only: true,
            payload: {
                agent_uuid: String, "With hyphens",
            },
            response: {
                cortical_area_ids: Vec<CorticalIdentifierBase64>, "The areas the agent had",
            },
            error: ForgetAgentError,
        },
    },
}

// NOTES:
// Most old handlers returned bare maps/arrays/numbers/tuples; each is wrapped in one named field.
// Many old handlers were stubs (paths, path, area_neurons, uploads of areas).
// Paths, Path, AreaNeurons: old query params were never parsed, so payloads are omitted (unknown).
// UploadCorticalArea bodies were untyped maps; shape unknown (Value).
// Upload / Download: connectome snapshot kept as serde_json::Value (ConnectomeSnapshot lives in feagi_services); old body was the bare snapshot, now wrapped.
// CorticalAreasListDetailed, CorticalAreaListTypes: bare maps, as in the old code, since programs read them so.
// Neuron properties, synapse lists: untyped Value maps in the old code.
// AreaSynapses(:id/synapses) is a top-level path parameter and may clash with static routes in a router.
// usize fields changed to u64.
