//! What programs ask of the brain by hand, under the path the old core had for agents. Agents that send and receive
//! register over the network. Registering here makes the areas and keeps what was said

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;

use crate::basis::cortical_unit::CorticalUnitSpawnRequest;

/// Errors of stimulating by hand. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum CreateManualStimulationFeagiRequestMessageError {
    #[error("mode must be force_fire or candidate, or left out for force_fire")]
    InvalidMode,
    #[error("potential must be a number above 0, or left out for 100")]
    InvalidPotential,
    #[error("The burst engine is too busy to take the stimulation, so nothing was stimulated. Try again")]
    NotHandedOver,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateManualStimulationFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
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
    pub name: String,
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
    category_name: "Agent",
    base_path: "v1/agent",
    category_description: "Stimulating the brain by hand, and registering agents over REST",
    read: {
        "SharedMem": {
            path: "shared_mem",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            flatten: true,
            response: {
                entries: std::collections::HashMap<String, String>,
            },
        },
    },
    create: {
        "Register": {
            path: "register",
            description: "Make the areas of an agent's units and keep what it registered. No agent is connected by this",
            alloc_only: true,
            payload: {
                agent_id: String,
                units: Vec<CorticalUnitSpawnRequest>,
                motor_rate_hz: Option<f32>, "At most the burst rate",
                as_sent: Option<String>, "The registration the program sent, with all its fields. Not read by the brain, only given back",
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
                as_sent: Option<String>, "The registration the program sent, with all its fields. Not read by the brain, only given back",
            },
            response: {
                success: bool,
                message: String,
                agent_id: String,
                created: Vec<CreatedArea>,
            },
            error: RegisterAgentError,
        },
        "ManualStimulation": {
            path: "manual_stimulation",
            description: "Stimulate chosen voxels of cortical areas by hand. What exists is stimulated, also if other voxels or areas don't exist",
            alloc_only: true,
            payload: {
                stimulation_payload: HashMap<String, Vec<Vec<i32>>>, "Cortical area IDs to lists of [x, y, z] voxels",
                mode: Option<String>, "\"force_fire\" (if left out): every voxel fires in the next burst, or in the first one after a pause. \"candidate\": strong input, and the neurons decide if they fire. It is lost while bursts are paused",
                potential: Option<f32>, "What the neurons fire with, or how much input they get. Above 0. 100 if left out",
            },
            response: {
                success: bool, "If all voxels of all areas were stimulated",
                total_coordinates: u64, "Voxels that were stimulated",
                requested_coordinates: u64, "Voxels that were asked for",
                matched_coordinates: u64, "Voxels asked for that exist. One asked for twice counts twice",
                unique_neuron_ids: u64, "Neurons that were stimulated",
                coordinates_not_found: u64, "Voxels asked for that don't exist, in areas that do",
                mode: String, "What was done: force_fire or candidate",
                applied_potential: f32,
                successful_areas: u64, "Areas of which at least one voxel was stimulated",
                failed_areas: Vec<String>, "IDs of areas that don't exist or can't be stimulated. error says why",
                error: Option<String>, "What was not stimulated, and why",
            },
            error: CreateManualStimulationFeagiRequestMessageError,
        },
        "Configure": {
            path: "configure",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
                status: String,
            },
        },
    },
}
