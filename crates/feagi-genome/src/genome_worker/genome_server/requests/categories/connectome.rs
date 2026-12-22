//! Connectome requests: inspecting, exporting and importing the neurons, synapses and cortical
//! areas of the running brain. Converted from the old `connectome` endpoints, for reference only

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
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
pub(crate) struct MemoryPatternNeuronItem {
    /// None if the source has no voxels
    pub voxel: Option<[u32; 3]>,
    /// How many bursts before the last one of the pattern it fired
    pub bursts_before_last: u16,
}

/// What a memory learned from one source
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct MemorySourceItem {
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
pub(crate) struct MemoryLinkItem {
    /// The memory at the other end, if that is a memory area
    pub number: Option<u64>,
    /// The voxel at the other end, if it is any other area
    pub voxel: Option<[u32; 3]>,
    pub weight: f32,
}

/// The learned connections of a memory with one area
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct MemoryLinksItem {
    pub cortical_id: CorticalIdentifierBase64,
    pub cortical_name: String,
    /// All of them, not only those of the page
    pub link_count: u32,
    /// The requested page of them, the strongest first
    pub links: Vec<MemoryLinkItem>,
}

/// A cortical area, by name
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaSummary {
    pub cortical_id: CorticalIdentifierBase64,
    pub cortical_name: String,
}

define_request_message_category! {
    category_name: "Connectome",
    base_path: "v1/connectome",
    category_description: "Inspection, statistics, export and import of the connectome (neurons, synapses and cortical areas)",
    read: {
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
        "CumulativeStats": {
            path: "cumulative_stats",
            description: "Get cumulative connectome statistics",
            response: {
                total_bursts: i64,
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
            description: "Always zero, as in the old interface",
            alloc_only: true,
            response: {
                dimensions: [u32; 3],
            },
        },
        "Paths": {
            path: "paths",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                paths: Vec<Vec<String>>,
            },
        },
        "Path": {
            path: "path",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                paths: Vec<Vec<String>>,
            },
        },
        "Validation": {
            path: "validation",
            description: "Always valid, as in the old interface",
            alloc_only: true,
            response: {
                valid: bool,
            },
        },
        "Topology": {
            path: "topology",
            description: "Always no layers, as in the old interface",
            alloc_only: true,
            response: {
                layers: u64,
            },
        },
        "ConnectivityMatrix": {
            path: "connectivity_matrix",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                matrix: Vec<Vec<i32>>,
            },
        },
        "CorticalAreasTransforming": {
            path: "cortical_areas/list/transforming",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                areas: Vec<String>,
            },
        },
        "AreaNeurons": {
            path: "area_neurons",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                neurons: Vec<u64>,
            },
        },
        "FireQueueArea": {
            path: "fire_queue/:cortical_area<String>",
            path_item_descriptions: {
                cortical_area: "Cortical area ID",
            },
            description: "Always empty, as in the old interface",
            alloc_only: true,
            flatten: true,
            response: {
                entries: std::collections::HashMap<String, String>,
            },
        },
        "StatsCorticalCumulative": {
            path: "stats/cortical/cumulative/:cortical_area<String>",
            path_item_descriptions: {
                cortical_area: "Cortical area ID",
            },
            description: "Always zero, as in the old interface",
            alloc_only: true,
            response: {
                total_fires: u64,
            },
        },
        "CorticalAreasListSummary": {
            path: "cortical_areas/list/summary",
            description: "The ID and name of every cortical area",
            alloc_only: true,
            response: {
                areas: Vec<CorticalAreaSummary>,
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
        "BatchNeuronOperations": {
            path: "batch_neuron_operations",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                processed: u64,
            },
        },
        "BatchSynapseOperations": {
            path: "batch_synapse_operations",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                processed: u64,
            },
        },
        "Rebuild": {
            path: "rebuild",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Clear": {
            path: "clear",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Optimize": {
            path: "optimize",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "NeuronsBatch": {
            path: "neurons/batch",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                processed: u64,
            },
        },
        "SynapsesBatch": {
            path: "synapses/batch",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                processed: u64,
            },
        },
    },
}

// NOTES:
// Most old handlers returned bare maps/arrays/numbers/tuples; each is wrapped in one named field.
// Many old handlers were stubs (paths, path, area_neurons, fire_queue, topology, rebuild, clear, optimize, batch ops, uploads of areas).
// Paths, Path, AreaNeurons: old query params were never parsed, so payloads are omitted (unknown).
// Batch ops / UploadCorticalArea bodies were untyped maps; operation shape unknown (Value).
// Upload / Download: connectome snapshot kept as serde_json::Value (ConnectomeSnapshot lives in feagi_services); old body was the bare snapshot, now wrapped.
// CorticalAreasListDetailed, CorticalAreaListTypes: bare maps, as in the old code, since programs read them so.
// Neuron properties, synapse lists: untyped Value maps in the old code.
// AreaSynapses(:id/synapses) is a top-level path parameter and may clash with static routes in a router.
// usize fields changed to u64.
