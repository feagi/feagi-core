//! Modulators: signals that change how areas and connections work while an area they watch fires. Converted from the old `modulator`
//! endpoints, which name a modulator by its `modulator_id`: its name, which users pick

use super::cortical_area::ModulatorUserInfo;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use std::collections::HashMap;

/// A modulator as programs see it. What was read can be sent back to change it
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModulatorInfo {
    /// One of those `types` lists
    #[serde(rename = "type")]
    pub modulator_type: String,
    pub magnitude_percent: f64,
    /// How many bursts an effect lasts
    pub effect_duration_bursts: u16,
    /// How many bursts after an effect nothing starts another one
    pub rest_bursts: u16,
    /// Whether the effect follows the charge the area it watches fired with
    #[serde(default)]
    pub graded: bool,
    /// The charge of the full effect, above 0. Only counts if graded, and is left out if not
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_scale_potential: Option<f64>,
    /// The area it watches. Left out if that was deleted: nothing starts it then. A new modulator without one gets an area of its own
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_cortical_id: Option<CorticalIdentifierBase64>,
    /// For `memory.forget`, which doesn't exist in this core yet, so nothing but null is accepted
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recency_window_bursts: Option<u32>,
}

/// Which modulator a call is for. Programs send it in the URL, and the settings in the body
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModulatorName {
    pub modulator_id: String,
}

/// A connection that lists a modulator
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModulatedConnection {
    pub src: CorticalIdentifierBase64,
    pub dst: CorticalIdentifierBase64,
}

/// Errors that making and changing a modulator can respond with. Written by hand, as the generated errors can't say who uses it
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum WriteModulatorError {
    #[error("No modulator has that name")]
    ModulatorNotFound,
    #[error("The name is blank")]
    BlankName,
    #[error("Another modulator has that name")]
    ModulatorNameTaken,
    #[error("type is none of the known ones")]
    UnknownModulatorType,
    #[error("memory.capture and memory.forget don't exist in this core yet")]
    UnsupportedModulatorType,
    #[error("recency_window_bursts is for memory.forget only, which doesn't exist in this core yet")]
    UnsupportedRecencyWindow,
    #[error("magnitude_percent must be a number of at least -100, and above 0 for memory.freeze")]
    InvalidMagnitude,
    #[error("effect_duration_bursts must be at least 1")]
    InvalidEffectDuration,
    #[error("A graded modulator needs a full_scale_potential above 0")]
    InvalidFullScale,
    #[error("No cortical area has the ID of driver_cortical_id")]
    DriverNotFound,
    #[error("The area of driver_cortical_id starts another modulator")]
    DriverTaken,
    #[error("The modulator has a driver, which can't be another one. Make a new modulator")]
    DriverCannotChange,
    /// `usage` gives all its users
    #[error("The type can't change while {users} areas or connections use the modulator")]
    TypeInUse { users: u32, first_user: ModulatorUserInfo },
    #[error("Something learns into the area of driver_cortical_id, so a brain could learn to reward itself")]
    LearningIntoRewardDriver,
    #[error("The connectome can't hold more modulators")]
    TooManyModulators,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome refused the change. Everything is as it was")]
    ConnectomeEditFailed,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for WriteModulatorError {
    const NOT_IMPLEMENTED: Self = WriteModulatorError::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::ModulatorNotFound => Kind::NotFound,
            Self::ModulatorNameTaken | Self::DriverTaken | Self::TypeInUse { .. } => Kind::Conflict,
            Self::EngineDamaged => Kind::Internal,
            Self::ConnectomeEditFailed => Kind::Internal,
            _ => Kind::Invalid,
        }
    }
}

/// Errors that deleting a modulator can respond with. Written by hand, as the generated errors can't say who uses it
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum DeleteModulatorError {
    #[error("No modulator has that name")]
    ModulatorNotFound,
    /// `usage` gives all its users
    #[error("{users} areas or connections use the modulator. Take it off them first")]
    ModulatorInUse { users: u32, first_user: ModulatorUserInfo },
    #[error("Something connected to the brain uses the area the modulator made")]
    AreaUsedByAgent,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome refused the change. Everything is as it was")]
    ConnectomeEditFailed,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for DeleteModulatorError {
    const NOT_IMPLEMENTED: Self = DeleteModulatorError::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::ModulatorNotFound => Kind::NotFound,
            Self::ModulatorInUse { .. } | Self::AreaUsedByAgent => Kind::Conflict,
            Self::EngineDamaged => Kind::Internal,
            Self::ConnectomeEditFailed => Kind::Internal,
            _ => Kind::Invalid,
        }
    }
}

/// Errors of reading a modulator. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ReadModulatorFeagiRequestMessageError {
    #[error("No modulator has that name")]
    ModulatorNotFound,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for ReadModulatorFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::ModulatorNotFound => Kind::NotFound,
            _ => Kind::Invalid,
        }
    }
}

/// Errors of reading who uses a modulator. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ReadModulatorUsageFeagiRequestMessageError {
    #[error("No modulator has that name")]
    ModulatorNotFound,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for ReadModulatorUsageFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::ModulatorNotFound => Kind::NotFound,
            _ => Kind::Invalid,
        }
    }
}

/// Errors of renaming a modulator. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditModulatorRenameFeagiRequestMessageError {
    #[error("No modulator has the old name")]
    ModulatorNotFound,
    #[error("A modulator has the new name already")]
    ModulatorNameTaken,
    #[error("The new name is blank")]
    BlankName,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditModulatorRenameFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::ModulatorNotFound => Kind::NotFound,
            Self::ModulatorNameTaken => Kind::Conflict,
            _ => Kind::Invalid,
        }
    }
}

define_request_message_category! {
    category_name: "Modulator",
    base_path: "v1/modulator",
    category_description: "Modulators: signals that change how areas and connections work while an area they watch fires",
    read: {
        "ModulatorTypes": {
            path: "types",
            description: "Get the types a modulator can have",
            alloc_only: true,
            response: {
                types: Vec<String>,
            },
        },
        "Modulators": {
            path: "modulators",
            description: "Get every modulator",
            alloc_only: true,
            flatten: true,
            response: {
                modulators: HashMap<String, ModulatorInfo>, "Modulators, keyed by name",
            },
        },
        "Modulator": {
            path: "modulator/:modulator_id<String>",
            path_item_descriptions: {
                modulator_id: "Modulator name",
            },
            description: "Get one modulator",
            alloc_only: true,
            flatten: true,
            response: {
                modulator: ModulatorInfo,
            },
            error: ReadModulatorFeagiRequestMessageError,
        },
        "ModulatorUsage": {
            path: "usage/:modulator_id<String>",
            path_item_descriptions: {
                modulator_id: "Modulator name",
            },
            description: "Get the areas and connections that use a modulator",
            alloc_only: true,
            response: {
                areas: Vec<CorticalIdentifierBase64>, "IDs of the areas",
                mappings: Vec<ModulatedConnection>, "The connections, one for each of their rules that uses it",
            },
            error: ReadModulatorUsageFeagiRequestMessageError,
        },
    },
    create: {
        "Modulator": {
            path: "modulator",
            description: "Make a modulator, and the area that starts it unless an existing one is named. Nothing uses it yet",
            alloc_only: true,
            flatten: true,
            payload: {
                name: ModulatorName, "Its name, as modulator_id",
                settings: ModulatorInfo, "What reading a modulator gives",
            },
            response: {
                modulator: ModulatorInfo,
            },
            error: WriteModulatorError,
        },
    },
    edit: {
        "Modulator": {
            path: "modulator",
            description: "Change the settings of a modulator. Another duration or rest ends an effect that is running",
            alloc_only: true,
            flatten: true,
            payload: {
                name: ModulatorName, "Its name, as modulator_id",
                settings: ModulatorInfo, "What reading a modulator gives",
            },
            response: {
                modulator: ModulatorInfo,
            },
            error: WriteModulatorError,
        },
        "ModulatorRename": {
            path: "rename",
            description: "Rename a modulator. Everything that uses it goes on using it",
            alloc_only: true,
            payload: {
                old_modulator_id: String, "Current name",
                new_modulator_id: String, "New name",
            },
            response: {
                status: String,
                old_modulator_id: String,
                new_modulator_id: String,
            },
            error: EditModulatorRenameFeagiRequestMessageError,
        },
    },
    delete: {
        "Modulator": {
            path: "modulator",
            description: "Delete a modulator that nothing uses, and the area it made to start it. An area that was there before stays",
            alloc_only: true,
            payload: {
                modulator_id: String, "Name of the modulator",
                force: Option<bool>, "Accepted from older programs, without effect: one in use is never deleted",
            },
            response: {
                status: String,
            },
            error: DeleteModulatorError,
        },
    },
}
