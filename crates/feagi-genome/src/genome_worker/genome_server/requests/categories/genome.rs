//! Genome: loading, saving, inspecting and amalgamating (merging) genomes.
//!
//! Converted from the old `genome` endpoints.

use crate::genome_worker::genome_server::change_log::{ChangeSnapshot, GenomeChange, GenomeChangeID, GenomeChangeOperation};
use crate::basis::brain_region_ports::PortSizes;
use super::region::PortEncodingEntry;
use crate::basis::error_words::ErrorWords;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

/// Summary of an amalgamation that is waiting for a destination
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AmalgamationPendingSummary {
    /// ID of the pending amalgamation
    pub amalgamation_id: String,
    /// Title of the genome being amalgamated
    pub genome_title: String,
    pub port_sizes: PortSizes,
}

/// One entry of the amalgamation history
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AmalgamationHistoryEntry {
    pub amalgamation_id: String,
    pub genome_title: String,
    pub port_sizes: PortSizes,
    /// "pending" | "confirmed" | "cancelled" | "replaced"
    pub status: String,
    /// Unix time in milliseconds
    pub timestamp_ms: i64,
}

/// Brain region as listed after an amalgamation is confirmed
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AmalgamationBrainRegion {
    pub region_id: String,
    pub title: String,
    pub description: String,
    pub parent_region_id: Option<String>,
    pub coordinate_2d: Vec<i32>,
    pub coordinate_3d: Vec<i32>,
    /// Cortical area IDs in this region
    pub areas: Vec<String>,
    /// Child region IDs
    pub regions: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub designated_inputs: Vec<String>,
    pub designated_outputs: Vec<String>,
    /// What each port carries, by area ID
    pub port_encoding: BTreeMap<String, PortEncodingEntry>,
}

/// Why a waiting amalgamation was not placed. Written by hand, as some carry words
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum CreateAmalgamationDestinationFeagiRequestMessageError {
    #[error("This isn't available yet")]
    NotImplemented,
    #[error("No circuit is waiting to be added. The brain is unchanged")]
    NoAmalgamationPending,
    #[error("{0}")]
    AmalgamationIdMismatch(ErrorWords),
    /// Refused before anything was done
    #[error("{0}")]
    Refused(ErrorWords),
    /// The block failed after it was confirmed. The words say if the brain is as before
    #[error("{0}")]
    Failed(ErrorWords),
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError
    for CreateAmalgamationDestinationFeagiRequestMessageError
{
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// An IO data type supported by a cortical template subunit
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalTemplateDataType {
    /// e.g. "Boolean", "Percentage", "Percentage2D", "CartesianPlane", "Misc"
    pub variant: String,
    /// "Absolute" | "Incremental"
    pub frame_change_handling: String,
    /// "Linear" | "Fractional", absent for non-percentage variants
    pub percentage_positioning: Option<String>,
    /// Raw IO configuration flag bitmask
    pub config_value: u16,
}

/// One subunit (cortical area) of a cortical template
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalTemplateSubunit {
    pub relative_position: [i32; 3],
    pub channel_dimensions_default: [u32; 3],
    pub channel_dimensions_min: [u32; 3],
    pub channel_dimensions_max: [u32; 3],
    pub supported_data_types: Vec<CorticalTemplateDataType>,
}

/// A sensory or motor cortical unit template
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalTemplate {
    /// "sensory" | "motor"
    pub r#type: String,
    pub friendly_name: String,
    pub cortical_id_prefix: String,
    pub number_of_cortical_areas: u32,
    /// Keyed by subunit index as a string
    pub subunits: HashMap<String, CorticalTemplateSubunit>,
    pub description: String,
}

use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;

/// What replaying a change did
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeApplyStatus {
    Applied,
    /// A change of this ID is held, so nothing was done
    AlreadyApplied,
}

/// Why a change was not replayed, or not all of it
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum ApplyChangeError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("This change history entry can't be repeated, because something it needs is not in this brain. The brain is unchanged")]
    NotFound,
    #[error("This change history entry can't be repeated, because this brain already has something with the same name or ID. The brain is unchanged")]
    Taken,
    #[error("This change history entry can't be repeated in this brain. The brain is unchanged")]
    Refused,
    #[error("This change history entry changes nothing in this brain. The brain is unchanged")]
    NothingToChange,
    #[error("This change history entry was only partly repeated. Read the brain again to see what changed")]
    PartlyMade,
    /// The connectome did not take it, so it isn't known what was changed
    #[error("This change history entry could not be repeated. Read the brain again to see whether anything changed")]
    EngineFailed,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for ApplyChangeError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "Genome",
    base_path: "v1/genome",
    category_description: "Loading, saving, inspecting and amalgamating genomes",
    read: {
        "Changes": {
            path: "changes",
            description: "Show the brain's change history after a given point, oldest first",
            alloc_only: true,
            payload: {
                since: u32, "The number of the newest change history entry you have already read. Use 0 to get all of them",
                limit: Option<u32>, "The most change history entries to return, from 1 to 10000. The default is 10000",
            },
            response: {
                changes: Vec<GenomeChange>,
                latest_sequence: u32, "The number of the newest change history entry, or 0 if there is none",
                oldest_available_sequence: Option<u32>, "The number of the oldest change history entry FEAGI still has",
                gap: bool, "Part of the change history after `since` is no longer there. Read the whole brain again",
                has_more: bool, "The change history has more entries after these",
            },
            error: {
                InvalidLimit: "Ask for between 1 and 10000 entries of the change history at a time",
            },
        },
        "FileName": {
            path: "file_name",
            description: "Get the current genome file name",
            alloc_only: true,
            response: {
                genome_file_name: String,
            },
        },
        "Circuits": {
            path: "circuits",
            description: "Get the list of available circuits from the circuit library",
            alloc_only: true,
            response: {
                circuits: Vec<String>,
            },
        },
        "Name": {
            path: "name",
            description: "Get the current genome name",
            alloc_only: true,
            response: {
                name: String, "Genome name",
            },
        },
        "Download": {
            path: "download",
            description: "Download the current genome as a JSON document (with the current runtime simulation timestep injected)",
            alloc_only: true,
            response: {
                genome: serde_json::Value, "Full genome JSON",
            },
        },
        "Metadata": {
            path: "metadata",
            description: "Get genome metadata (alternative endpoint to properties)",
            alloc_only: true,
            response: {
                properties: HashMap<String, serde_json::Value>,
            },
        },
        "Amalgamation": {
            path: "amalgamation",
            description: "Get the currently pending amalgamation, if any",
            alloc_only: true,
            response: {
                pending: Option<AmalgamationPendingSummary>, "None if no amalgamation is pending",
            },
        },
        "AmalgamationHistory": {
            path: "amalgamation_history",
            description: "Get the history of all genome amalgamation operations",
            alloc_only: true,
            response: {
                history: Vec<AmalgamationHistoryEntry>,
            },
        },
        "CorticalTemplate": {
            path: "cortical_template",
            description: "Get metadata about all sensory and motor cortical unit types, including per-subunit supported data types",
            alloc_only: true,
            flatten: true,
            response: {
                templates: HashMap<String, CorticalTemplate>, "Keyed by 'i'/'o' + cortical ID prefix",
            },
        },
        "DefaultsFiles": {
            path: "defaults/files",
            description: "Get the list of embedded default genomes (barebones, essential, test, vision)",
            alloc_only: true,
            response: {
                files: Vec<String>,
            },
        },
        "DownloadRegion": {
            path: "download_region",
            description: "Download a specific brain region of the genome as a genome JSON document",
            alloc_only: true,
            payload: {
                region_id: String, "ID of the brain region to export",
            },
            response: {
                genome: serde_json::Value, "Region genome JSON",
            },
        },
        "Diff": {
            path: "diff",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            response: {
                differences: Vec<String>,
            },
        },
    },
    create: {
        "ChangesApply": {
            path: "changes/apply",
            description: "Repeat an entry of another brain's change history in this brain, under the same IDs",
            alloc_only: true,
            payload: {
                change_id: GenomeChangeID, "ID of the change history entry. An entry this brain already has does nothing",
                group_id: GenomeChangeID, "What the entries of one request share",
                time: SystemTime, "When the entry was made",
                operation: GenomeChangeOperation, "What was done",
                after: Option<ChangeSnapshot>, "How it was afterwards, for settings that `operation` doesn't hold",
            },
            response: {
                status: ChangeApplyStatus, "`applied` or `already_applied`",
                sequence: Option<u32>, "The number of the new change history entry in this brain, if one was made",
            },
            error: ApplyChangeError,
        },
        "AmalgamationDestination": {
            path: "amalgamation_destination",
            description: "Confirm the pending amalgamation by placing it into a new brain region at the given origin",
            alloc_only: true,
            payload: {
                amalgamation_id: String, "Must match the pending amalgamation",
                circuit_origin_x: i32,
                circuit_origin_y: i32,
                circuit_origin_z: i32,
                rewire_mode: Option<String>, "Defaults to 'rewire_all'",
                brain_region_id: String, "Parent brain region for the new region",
            },
            response: {
                message: String,
                brain_regions: Vec<AmalgamationBrainRegion>, "All brain regions after the merge",
                skipped_existing_areas: Vec<String>, "Guest areas skipped because the host already has them",
                imported_new_area_count: u64,
                guest_cortical_area_count: u64,
                guest_custom_memory_id_remap_count: u64,
                imported_cortical_mappings: u64,
                skipped_cortical_mappings: u64,
                imported_morphology_count: u64,
                skipped_morphology_existing_count: u64,
                post_merge_brain_region_count: u64,
                post_merge_cortical_area_total: u64,
                created_sub_region_count: u32,
                modulator_notices: Vec<String>,
                imported_modulator_count: u32,
            },
            error: CreateAmalgamationDestinationFeagiRequestMessageError,
        },
        "UploadBarebones": {
            path: "upload/barebones",
            description: "Load the minimal barebones genome",
            alloc_only: true,
            response: {
                success: bool,
                message: String,
                cortical_area_count: u64,
                brain_region_count: u64,
                genome_id: String,
                genome_title: String,
            },
        },
        "UploadEssential": {
            path: "upload/essential",
            description: "Load the essential genome with core sensory and motor areas",
            alloc_only: true,
            response: {
                success: bool,
                message: String,
                cortical_area_count: u64,
                brain_region_count: u64,
                genome_id: String,
                genome_title: String,
            },
        },
        "Save": {
            path: "save",
            description: "Save the current genome to a file",
            alloc_only: true,
            payload: {
                genome_id: Option<String>, "ID to assign to the saved genome",
                genome_title: Option<String>, "Title to assign to the saved genome",
                file_path: Option<String>, "Defaults to <data root>/cache/.genome/saved_genome_<timestamp>.json",
            },
            response: {
                message: String,
                file_path: String, "Where the genome was written",
            },
        },
        "Upload": {
            path: "upload",
            description: "Upload and load a genome from a JSON payload",
            alloc_only: true,
            payload: {
                genome: serde_json::Value, "Full genome JSON",
            },
            response: {
                success: bool,
                message: String,
                cortical_area_count: u64,
                brain_region_count: u64,
            },
        },
        "Clone": {
            path: "clone",
            description: "Clone the current genome with a new name, creating an independent copy",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "AmalgamationByFilename": {
            path: "amalgamation_by_filename",
            description: "Queue an amalgamation of an embedded default genome by name",
            alloc_only: true,
            payload: {
                file_name: String, "One of barebones, essential, test, vision",
            },
            response: {
                message: String,
                amalgamation_id: String,
            },
            error: {
                UnsupportedFileName: "Not an embedded genome; use AmalgamationByPayload instead",
            },
        },
        "AmalgamationByPayload": {
            path: "amalgamation_by_payload",
            description: "Queue an amalgamation of a genome given as JSON",
            alloc_only: true,
            payload: {
                genome: serde_json::Value, "Full genome JSON",
            },
            response: {
                message: String,
                amalgamation_id: String,
            },
        },
        "AmalgamationByUpload": {
            path: "amalgamation_by_upload",
            description: "Queue an amalgamation of an uploaded genome file",
            alloc_only: true,
            payload: {
                file: String, "Genome file contents (UTF-8 JSON)",
            },
            response: {
                message: String,
                amalgamation_id: String,
            },
        },
        "AppendFile": {
            path: "append-file",
            description: "Append structures to the genome from a file",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "UploadFile": {
            path: "upload/file",
            description: "Upload and load a genome from a file",
            alloc_only: true,
            payload: {
                file: String, "Genome file contents (UTF-8 JSON)",
            },
            response: {
                success: bool,
                message: String,
                cortical_area_count: u64,
                brain_region_count: u64,
            },
        },
        "Transform": {
            path: "transform",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "Merge": {
            path: "merge",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "ExportFormat": {
            path: "export_format",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
    delete: {
        "AmalgamationCancellation": {
            path: "amalgamation_cancellation",
            description: "Cancel the pending genome amalgamation",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
}

// NOTES:
// - Wrapped bare responses: Circuits (Vec), Name (String), Timestamp (i64), GenomeNumber (i32), DefaultsFiles (Vec), AmalgamationHistory (Vec), CorticalTemplate (map).
// - Download / DownloadRegion returned the genome JSON directly; wrapped as `genome: serde_json::Value`.
// - Upload / Validate / AmalgamationByPayload took the whole genome JSON as body; wrapped as `genome: serde_json::Value`.
// - UploadString took a bare JSON string body; wrapped as `genome_json`.
// - Properties / Metadata were stubs returning an empty untyped map; wrapped as `properties: HashMap<String, Value>`.
// - AmalgamationDestination mixed query params (origin, amalgamation_id, rewire_mode) and body (brain_region_id); merged into one payload.
// - AmalgamationBrainRegion coordinate and inputs/outputs types guessed (old code built them from untyped region properties).
// - AmalgamationByFilename also accepted `filename` / `genome_file_name` as aliases for `file_name`.
// - Multipart uploads (AmalgamationByUpload, AppendFile, UploadFile, UploadFileEdit) modeled as `file: String` contents.
// - Transform / Merge payloads were untyped maps never read (stubs); payload omitted.
// - Clone `name` and ExportFormat `format` payload fields are guessed (old code took an unread HashMap<String, String>).
// - Diff returned `differences: []` stub; element type unknown, kept as serde_json::Value.
// - CorticalTemplate counts/config_value types inferred from the genomic context crate (usize -> u32, bitmask u16).
// - Skipped POST /v1/feagi/genome/append: outside the genome base path and unimplemented (always errored).

define_request_message_category! {
    category_name: "FeagiGenome",
    base_path: "v1/feagi/genome",
    category_description: "A call of the old interface that only ever failed",
    create: {
        "Append": {
            path: "append",
            description: "Always fails, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
            error: LegacyStubError,
        },
    },
}
