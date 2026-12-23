//! Morphologies: named connection patterns (vectors, patterns, functions, composite) used by
//! cortical mappings. Converted from the old `morphology` endpoints.

use crate::genome_worker::genome_server::requests::change_author::ChangeAuthorId;
use crate::basis::error_words::ErrorWords;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use std::collections::HashMap;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::genome_worker::genome_server::requests::pattern_text::{PatternTextError, PatternTexts};
use crate::genome_worker::genome_server::requests::unread::{Unread, UnknownKeys};

/// A morphology definition, as listed by `Morphologies`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MorphologyDefinition {
    /// Morphology name
    pub name: String,
    /// Morphology type (vectors, patterns, functions, composite)
    #[serde(rename = "type")]
    pub morphology_type: String,
    /// Morphology class (e.g. custom)
    pub class: String,
    /// Type specific parameters
    pub parameters: MorphologyDefinitionParameters,
    /// Where the definition came from (always "genome")
    pub source: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum MorphologyDefinitionParameters {
    #[serde(rename = "functions")]
    Functions(),
    #[serde(rename = "vectors")]
    Vectors(Vec<[i32; 3]>),
    #[serde(rename = "patterns")]
    Patterns(PatternTexts)
}

/// The `morphology_parameters` of a request. Which of the forms counts depends on `morphology_type`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum MorphologyParameters {
    Patterns(PatternsOnly),
    Vectors {
        vectors: Vec<[i64; 3]>,
        /// Says whether they were given beside the vectors, which patterns don't accept
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
        patterns: Option<Unread>,
        #[serde(flatten)]
        others: UnknownKeys,
    },
    BareVectors(Vec<[i64; 3]>),
    Randomizer(RandomizerParameters),
    Other(Unread),
}

/// `{"patterns": [[[x, y, z], [x, y, z]], ...]}`, with no other key
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum PatternsOnly {
    #[serde(rename = "patterns")]
    Patterns(PatternTexts),
}

/// What a new randomizer can be given
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RandomizerParameters {
    /// A new one is made up if it is missing
    pub seed: Option<u64>,
}

/// A key that is there, so that null differs from a missing one
fn given<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Unread>, D::Error> {
    serde::Deserialize::deserialize(deserializer).map(Some)
}

/// Errors that creating a morphology can respond with. Written by hand, as the generated errors
/// cannot say where exactly something was wrong
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum CreateMorphologyFeagiRequestMessageError {
    #[error("morphology_type is not a known type")]
    UnknownMorphologyType,
    #[error("morphology_parameters do not match the type")]
    InvalidParameters,
    #[error("{0}")]
    UnreadablePattern(PatternTextError),
    #[error("The patterns have to be written as {{\"patterns\": [[[x, y, z], [x, y, z]], ...]}}, each pair as source and destination")]
    PatternsWrongShape,
    #[error("A morphology with that name already exists")]
    MorphologyNameTaken,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for CreateMorphologyFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = CreateMorphologyFeagiRequestMessageError::NotImplemented;
}

/// Errors that changing a morphology can respond with. Written by hand, as the generated errors cannot say where exactly something was wrong
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditMorphologyFeagiRequestMessageError {
    #[error("No morphology has that name")]
    MorphologyNotFound,
    #[error("The morphology is built in and can't be changed")]
    MorphologyBuiltIn,
    #[error("morphology_type is not a known type")]
    UnknownMorphologyType,
    #[error("morphology_parameters do not match the type")]
    InvalidParameters,
    #[error("{0}")]
    UnreadablePattern(PatternTextError),
    #[error("The patterns have to be written as {{\"patterns\": [[[x, y, z], [x, y, z]], ...]}}, each pair as source and destination")]
    PatternsWrongShape,
    #[error("The areas of a mapping that uses the morphology can't be connected this way")]
    DoesNotFitMapping,
    #[error("The connectome refused the change. The morphology is as it was")]
    MappingConflict,
    /// The words of the board rule, which name the connections
    #[error("{0}")]
    BoardRule(ErrorWords),
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for EditMorphologyFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = EditMorphologyFeagiRequestMessageError::NotImplemented;
}

/// Errors of reading a morphology by path. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ReadInfoFeagiRequestMessageError {
    #[error("No morphology has that name")]
    MorphologyNotFound,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for ReadInfoFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of reading a morphology. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum CreateMorphologyPropertiesFeagiRequestMessageError {
    #[error("No morphology has that name")]
    MorphologyNotFound,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateMorphologyPropertiesFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of renaming a morphology. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditRenameFeagiRequestMessageError {
    #[error("No morphology has the old name")]
    MorphologyNotFound,
    #[error("The morphology is built in and can't be renamed")]
    MorphologyBuiltIn,
    #[error("A morphology with the new name already exists")]
    MorphologyIdTaken,
    #[error("The new name is blank")]
    BlankName,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditRenameFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of deleting a morphology. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum DeleteMorphologyFeagiRequestMessageError {
    #[error("No morphology has that name")]
    MorphologyNotFound,
    #[error("The morphology is built in and can't be deleted")]
    MorphologyBuiltIn,
    #[error("A mapping uses the morphology")]
    MorphologyInUse,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for DeleteMorphologyFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "Morphology",
    base_path: "v1/morphology",
    category_description: "Named connection patterns used by cortical mappings",
    read: {
        "MorphologyList": {
            path: "morphology_list",
            description: "Get all morphology names in alphabetical order",
            alloc_only: true,
            response: {
                morphology_list: Vec<String>,
            },
        },
        "MorphologyTypes": {
            path: "morphology_types",
            description: "Get the available morphology types",
            alloc_only: true,
            response: {
                types: Vec<String>,
            },
        },
        "ListTypes": {
            path: "list/types",
            description: "Get morphology names grouped by type",
            alloc_only: true,
            response: {
                types: HashMap<String, Vec<String>>, "Morphology names, keyed by type",
            },
        },
        "Morphologies": {
            path: "morphologies",
            description: "Get all morphology definitions with their complete configurations",
            alloc_only: true,
            flatten: true,
            response: {
                morphologies: HashMap<String, MorphologyDefinition>, "Definitions, keyed by name",
            },
        },
        "Info": {
            path: "info/:morphology_id<String>",
            path_item_descriptions: {
                morphology_id: "Morphology name",
            },
            description: "Get detailed properties of a morphology",
            alloc_only: true,
            response: {
                morphology_name: String,
                r#type: String, "Morphology type",
                class: String,
                parameters: MorphologyDefinitionParameters, "Type specific parameters",
                source: String, "Always genome",
            },
            error: ReadInfoFeagiRequestMessageError,
        },
    },
    create: {
        "Morphology": {
            path: "morphology",
            description: "Create a new morphology",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                morphology_name: String, "Name of the new morphology",
                morphology_type: String, "vectors, patterns or randomizer. Functions are built in, composite is not implemented",
                morphology_parameters: MorphologyParameters, "Type specific parameters",
            },
            response: {
                status: String,
            },
            error: CreateMorphologyFeagiRequestMessageError,
        },
        "MorphologyProperties": {
            path: "morphology_properties",
            description: "Get detailed properties of a morphology",
            alloc_only: true,
            payload: {
                morphology_name: String,
            },
            response: {
                morphology_name: String,
                r#type: String, "Morphology type",
                class: String,
                parameters: MorphologyDefinitionParameters, "Type specific parameters",
                source: String, "Always genome",
            },
            error: CreateMorphologyPropertiesFeagiRequestMessageError,
        },
        "MorphologyUsage": {
            path: "morphology_usage",
            description: "Get every [source, destination] cortical area pair whose mapping uses a morphology",
            alloc_only: true,
            payload: {
                morphology_name: String,
            },
            response: {
                usage: Vec<[CorticalIdentifierBase64; 2]>, "[source area ID, destination area ID] pairs",
            },
        },
        "Create": {
            path: "create",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
    edit: {
        "Morphology": {
            path: "morphology",
            description: "Change what a morphology connects, and connect every mapping that uses it anew. What those mappings learned is lost",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                morphology_name: String, "Name of the morphology to update",
                morphology_type: String, "vectors, patterns or randomizer. Functions are built in, composite is not implemented",
                morphology_parameters: MorphologyParameters, "Type specific parameters",
            },
            response: {
                status: String,
            },
            error: EditMorphologyFeagiRequestMessageError,
        },
        "Rename": {
            path: "rename",
            description: "Rename a morphology and update all references to it in the genome",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                old_morphology_id: String, "Current name",
                new_morphology_id: String, "New name",
            },
            response: {
                status: String,
                old_morphology_id: String,
                new_morphology_id: String,
            },
            error: EditRenameFeagiRequestMessageError,
        },
        "Update": {
            path: "update",
            description: "Does nothing, as in the old interface",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
    delete: {
        "Morphology": {
            path: "morphology",
            description: "Delete a morphology that no mapping uses",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                morphology_name: String,
            },
            response: {
                status: String,
            },
            error: DeleteMorphologyFeagiRequestMessageError,
        },
        "Delete": {
            path: "delete/:morphology_id<String>",
            path_item_descriptions: {
                morphology_id: "Morphology name",
            },
            description: "Delete a morphology using path parameter",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
}

// NOTES:
// MorphologyTypes, List: old responses were bare arrays; wrapped in `types` / `morphologies`.
// ListTypes, Morphologies: old responses were bare maps; wrapped in `types` / `morphologies`. ListTypes was a stub returning {}.
// MorphologyProperties, MorphologyUsage are reads but live in `create` because the old endpoints were POST.
// MorphologyUsage: old response was a bare Vec<Vec<String>>; wrapped in `usage` and typed as pairs.
// Composite parameters may be wrapped as {"composite": {...}} (old code accepted both forms).
// POST create: unimplemented stub, payload unknown; response only had `message`.
// PUT update: unimplemented stub, payload unknown; response only had `message`.
// DELETE delete/{morphology_id}: unimplemented stub; response only had `message`.
