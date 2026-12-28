//! The old refusal replies: `{"code", "message", "error_data"}` with a status per kind; `error_data` fields in name order.

use std::io::Write;

use super::OldFormats;
use crate::basis::feagi_message::request::feagi_request_response_payloads::{FeagiMessageError, FeagiUnexpectedError};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::basis::cortical_mapping::MappingEnd;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{
    BurstNotRespondingError, CreateSimulationTimestepFeagiRequestMessageError, EditConfigFeagiRequestMessageError, FireRecordError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::{
    CreateUploadFeagiRequestMessageError, ReadLearningFrozenFeagiRequestMessageError, ReadMemoryNeuronFeagiRequestMessageError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CreateCloneFeagiRequestMessageError, CreateCorticalAreaFeagiRequestMessageError, CreateCorticalAreaPropertiesFeagiRequestMessageError,
    CreateCustomCorticalAreaFeagiRequestMessageError, CreateMoveGroupsFeagiRequestMessageError, CreateVoxelNeuronsFeagiRequestMessageError,
    DeleteCorticalAreaFeagiRequestMessageError, DeleteMultiCorticalAreaFeagiRequestMessageError, EditCorticalAreaFeagiRequestMessageError,
    EditLearningFrozenFeagiRequestMessageError, EditResetFeagiRequestMessageError, EditResetWeightsFeagiRequestMessageError, MemoryAreaToForget,
    ModulatorUserInfo, ReadAreaMemoryUsageFeagiRequestMessageError, ReadMemoryFeagiRequestMessageError, ReadParameterSchemaFeagiRequestMessageError,
    ReadVoxelNeuronsFeagiRequestMessageError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    ApplyChangeError, CreateAmalgamationDestinationFeagiRequestMessageError, ReadChangesFeagiRequestMessageError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::CreateResetFeagiRequestMessageError;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    CreateAfferentsFeagiRequestMessageError, CreateEfferentsFeagiRequestMessageError, CreateManualStimulationFeagiRequestMessageError,
    CreateMappingPropertiesFeagiRequestMessageError, CreateMorphologyFeagiRequestMessageError, CreateMorphologyPropertiesFeagiRequestMessageError,
    DeleteMappingFeagiRequestMessageError, DeleteModulatorError, DeleteMorphologyFeagiRequestMessageError,
    EditMappingPropertiesFeagiRequestMessageError, EditModulatorRenameFeagiRequestMessageError, EditMorphologyFeagiRequestMessageError,
    EditPlasticityFrozenFeagiRequestMessageError, EditRenameFeagiRequestMessageError, EditResetMappingWeightsFeagiRequestMessageError,
    ReadInfoFeagiRequestMessageError, ReadMappingFeagiRequestMessageError, ReadModulatorFeagiRequestMessageError,
    ReadModulatorUsageFeagiRequestMessageError, ReadPlasticityFrozenFeagiRequestMessageError, WriteModulatorError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::region::{
    CreateCloneFeagiRequestMessageError as CreateRegionCloneError, EditRegionError, ReadRegionFeagiRequestMessageError,
};
use crate::runtimes::brain_server::request_agents::RegisterAgentError;
use super::agent_plates::{EditIoPlateScopeFeagiRequestMessageError, EditIoPlatesMoveFeagiRequestMessageError, UnlockPlateError};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::{
    EditAgentAreasScopeFeagiRequestMessageError, ForgetAgentError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
use crate::feagi_genome::genome_worker::genome_server::requests::pattern_text::{PatternAxis, PatternTextElementError, PatternTextError};
use crate::feagi_interop::transport::rest::server::server_basis::{Refusal, WriteRefusal};
use crate::feagi_io_units::request::{Axis, RequestError};
use serde::Serialize;

//region Registration

impl WriteRefusal<RegisterAgentError> for OldFormats {
    fn write(error: &RegisterAgentError) -> Refusal {
        match error {
            RegisterAgentError::SizeDiffers(conflicts) => refusal(409, error, Some(conflicts)),
            // The request is fine, the fault is FEAGI's
            RegisterAgentError::NotKept | RegisterAgentError::Stopped => refusal(503, error, None::<()>),
            _ => refusal(400, error, None::<()>),
        }
    }
}

//endregion

//region Body

#[derive(Serialize)]
struct RefusalBody<Data: Serialize> {
    code: u16,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_data: Option<Data>,
}

/// Writes `/` as `\/`, as the server's own json does
struct EscapedSlashes;

impl serde_json::ser::Formatter for EscapedSlashes {
    fn write_string_fragment<W: ?Sized + Write>(&mut self, writer: &mut W, fragment: &str) -> std::io::Result<()> {
        for (index, part) in fragment.split('/').enumerate() {
            if index > 0 {
                writer.write_all(b"\\/")?;
            }
            writer.write_all(part.as_bytes())?;
        }
        Ok(())
    }
}

fn refusal(status: u16, error: &impl FeagiMessageError, error_data: Option<impl Serialize>) -> Refusal {
    let body = RefusalBody {
        code: status,
        message: error.to_string(),
        error_data,
    };
    let mut json = Vec::new();
    let written = body.serialize(&mut serde_json::Serializer::with_formatter(&mut json, EscapedSlashes));
    match written.ok().and_then(|()| String::from_utf8(json).ok()) {
        Some(body) => Refusal::Json { status, body },
        None => Refusal::AsMessage { status },
    }
}

//endregion

//region Errors without data

/// The errors that are only names, each with the statuses of those that are not 400
macro_rules! without_data {
    ($($error:ident { $($refused:pat => $status:literal,)* })*) => {$(
        impl WriteRefusal<$error> for OldFormats {
            fn write(error: &$error) -> Refusal {
                let status = match error {
                    $($refused => $status,)*
                    _ => 400,
                };
                refusal(status, error, None::<()>)
            }
        }
    )*};
}

impl WriteRefusal<FeagiUnexpectedError> for OldFormats {
    fn write(error: &FeagiUnexpectedError) -> Refusal {
        let status = match error {
            FeagiUnexpectedError::UnexpectedError => 500,
            FeagiUnexpectedError::NotImplemented => 501,
        };
        refusal(status, error, None::<()>)
    }
}

without_data! {
    // System and agents
    LegacyStubError {
        LegacyStubError::NotYetImplemented => 500,
    }
    CreateManualStimulationFeagiRequestMessageError {
        CreateManualStimulationFeagiRequestMessageError::NotHandedOver => 500,
    }
    // Burst engine
    BurstNotRespondingError {
        BurstNotRespondingError::ConnectomeNotResponding => 500,
    }
    CreateSimulationTimestepFeagiRequestMessageError {
        CreateSimulationTimestepFeagiRequestMessageError::ConnectomeNotResponding => 500,
    }
    EditConfigFeagiRequestMessageError {
        EditConfigFeagiRequestMessageError::ConnectomeNotResponding => 500,
    }
    // Fire history, window sizes and neuron state
    FireRecordError {
        FireRecordError::EngineUnavailable => 500,
    }
    // Connectome
    ForgetAgentError {
        ForgetAgentError::UnknownAgent => 404,
        ForgetAgentError::AgentConnected => 409,
    }
    EditAgentAreasScopeFeagiRequestMessageError {}
    UnlockPlateError {
        UnlockPlateError::Forget(ForgetAgentError::UnknownAgent) => 404,
        UnlockPlateError::Forget(ForgetAgentError::AgentConnected) => 409,
    }
    EditIoPlatesMoveFeagiRequestMessageError {
        EditIoPlatesMoveFeagiRequestMessageError::NotAvailable => 501,
    }
    EditIoPlateScopeFeagiRequestMessageError {}
    ReadMemoryNeuronFeagiRequestMessageError {}
    ReadLearningFrozenFeagiRequestMessageError {}
    CreateUploadFeagiRequestMessageError {}
    // Cortical areas
    ReadParameterSchemaFeagiRequestMessageError {}
    ReadVoxelNeuronsFeagiRequestMessageError {}
    ReadMemoryFeagiRequestMessageError {}
    ReadAreaMemoryUsageFeagiRequestMessageError {}
    CreateCorticalAreaPropertiesFeagiRequestMessageError {}
    CreateVoxelNeuronsFeagiRequestMessageError {}
    EditResetFeagiRequestMessageError {
        EditResetFeagiRequestMessageError::ConnectomeEditFailed => 500,
        EditResetFeagiRequestMessageError::EngineDamaged => 500,
    }
    EditLearningFrozenFeagiRequestMessageError {}
    DeleteCorticalAreaFeagiRequestMessageError {
        DeleteCorticalAreaFeagiRequestMessageError::AreaUsedByAgent => 409,
        DeleteCorticalAreaFeagiRequestMessageError::AreaOwned => 409,
        DeleteCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable => 500,
        DeleteCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory => 500,
        DeleteCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator => 500,
        DeleteCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval => 500,
        DeleteCorticalAreaFeagiRequestMessageError::EngineDamaged => 500,
        DeleteCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed => 500,
    }
    DeleteMultiCorticalAreaFeagiRequestMessageError {
        DeleteMultiCorticalAreaFeagiRequestMessageError::AreaUsedByAgent => 409,
        DeleteMultiCorticalAreaFeagiRequestMessageError::AreaOwned => 409,
        DeleteMultiCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable => 500,
        DeleteMultiCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory => 500,
        DeleteMultiCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator => 500,
        DeleteMultiCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval => 500,
        DeleteMultiCorticalAreaFeagiRequestMessageError::EngineDamaged => 500,
        DeleteMultiCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed => 500,
    }
    CreateMoveGroupsFeagiRequestMessageError {
        CreateMoveGroupsFeagiRequestMessageError::GroupTaken => 409,
        CreateMoveGroupsFeagiRequestMessageError::NotOfAUnit => 409,
        CreateMoveGroupsFeagiRequestMessageError::ListedTwice => 409,
        CreateMoveGroupsFeagiRequestMessageError::AreaUsedByAgent => 409,
        CreateMoveGroupsFeagiRequestMessageError::AreaOwned => 409,
    }
    EditResetWeightsFeagiRequestMessageError {
        EditResetWeightsFeagiRequestMessageError::ConnectomeEditFailed => 500,
        EditResetWeightsFeagiRequestMessageError::EngineDamaged => 500,
    }
    // Mappings
    ReadMappingFeagiRequestMessageError {}
    ReadPlasticityFrozenFeagiRequestMessageError {}
    CreateMappingPropertiesFeagiRequestMessageError {}
    CreateAfferentsFeagiRequestMessageError {}
    CreateEfferentsFeagiRequestMessageError {}
    EditPlasticityFrozenFeagiRequestMessageError {}
    DeleteMappingFeagiRequestMessageError {}
    EditResetMappingWeightsFeagiRequestMessageError {
        EditResetMappingWeightsFeagiRequestMessageError::MappingNotFound => 404,
        EditResetMappingWeightsFeagiRequestMessageError::ConnectomeEditFailed => 500,
        EditResetMappingWeightsFeagiRequestMessageError::EngineDamaged => 500,
    }
    // Genome
    ReadChangesFeagiRequestMessageError {}
    CreateAmalgamationDestinationFeagiRequestMessageError {
        CreateAmalgamationDestinationFeagiRequestMessageError::Failed(_) => 500,
    }
    CreateResetFeagiRequestMessageError {
        CreateResetFeagiRequestMessageError::EngineGone => 500,
    }
    // Modulators
    ReadModulatorFeagiRequestMessageError {
        ReadModulatorFeagiRequestMessageError::ModulatorNotFound => 404,
    }
    ReadModulatorUsageFeagiRequestMessageError {
        ReadModulatorUsageFeagiRequestMessageError::ModulatorNotFound => 404,
    }
    EditModulatorRenameFeagiRequestMessageError {
        EditModulatorRenameFeagiRequestMessageError::ModulatorNotFound => 404,
        EditModulatorRenameFeagiRequestMessageError::ModulatorNameTaken => 409,
    }
    // Morphologies
    ReadInfoFeagiRequestMessageError {
        ReadInfoFeagiRequestMessageError::MorphologyNotFound => 404,
    }
    CreateMorphologyPropertiesFeagiRequestMessageError {
        CreateMorphologyPropertiesFeagiRequestMessageError::MorphologyNotFound => 404,
    }
    EditRenameFeagiRequestMessageError {
        EditRenameFeagiRequestMessageError::MorphologyNotFound => 404,
        EditRenameFeagiRequestMessageError::MorphologyIdTaken => 409,
    }
    DeleteMorphologyFeagiRequestMessageError {
        DeleteMorphologyFeagiRequestMessageError::MorphologyNotFound => 404,
    }
    // Brain regions
    CreateRegionCloneError { CreateRegionCloneError::RegionNotFound => 404, CreateRegionCloneError::RootRegionNotCloneable => 403, }
    ReadRegionFeagiRequestMessageError {
        ReadRegionFeagiRequestMessageError::RegionNotFound => 404,
    }
}

//endregion

//region Data

#[derive(Serialize)]
struct ForgottenArea {
    cortical_id: CorticalIdentifierBase64,
    learned_directly: bool,
    memories: u32,
    twin: Option<CorticalIdentifierBase64>,
}

fn forgotten(areas: &[MemoryAreaToForget]) -> Vec<ForgottenArea> {
    areas
        .iter()
        .map(
            |&MemoryAreaToForget {
                 cortical_id,
                 memories,
                 twin,
                 learned_directly,
             }| ForgottenArea {
                cortical_id,
                learned_directly,
                memories,
                twin,
            },
        )
        .collect()
}

#[derive(Serialize)]
enum UnitData<'a> {
    SizeAboveLimit {
        area: u8,
        axis: Axis,
        largest: u32,
        size: u32,
    },
    TooNarrow {
        area: u8,
        needed: u32,
        width: u32,
    },
    #[serde(untagged)]
    AsIs(&'a RequestError),
}

fn unit_data(error: &RequestError) -> UnitData<'_> {
    match *error {
        RequestError::SizeAboveLimit { area, axis, size, largest } => UnitData::SizeAboveLimit { area, axis, largest, size },
        RequestError::TooNarrow { area, width, needed } => UnitData::TooNarrow { area, needed, width },
        _ => UnitData::AsIs(error),
    }
}

/// For the errors of which only the size limit is declared in another order
#[derive(Serialize)]
enum SizeData<'a, Error: Serialize> {
    BrainTooLarge {
        limit_mb: u64,
        needs_mb: u64,
    },
    #[serde(untagged)]
    AsIs(&'a Error),
}

impl WriteRefusal<ApplyChangeError> for OldFormats {
    fn write(error: &ApplyChangeError) -> Refusal {
        // The names of the settings that are not known, as for the edit of an area
        let names = match error {
            ApplyChangeError::FieldsNotSupported(_) => Some(error),
            _ => None,
        };
        let status = match error {
            ApplyChangeError::FieldsNotSupported(_) | ApplyChangeError::NotFound | ApplyChangeError::Taken | ApplyChangeError::Refused | ApplyChangeError::NothingToChange => 409,
            // Not a conflict, as programs take one to mean that nothing was done
            ApplyChangeError::PartlyMade | ApplyChangeError::EngineFailed => 500,
            ApplyChangeError::NotImplemented => 501,
        };
        refusal(status, error, names)
    }
}

impl WriteRefusal<CreateCustomCorticalAreaFeagiRequestMessageError> for OldFormats {
    fn write(error: &CreateCustomCorticalAreaFeagiRequestMessageError) -> Refusal {
        use CreateCustomCorticalAreaFeagiRequestMessageError as E;
        let status = match error {
            E::RegionNotFound | E::RegionNotAllowed | E::EngineDamaged | E::CreationFailed => 500,
            _ => 400,
        };
        let data = match *error {
            E::BrainTooLarge { needs_mb, limit_mb } => Some(SizeData::<E>::BrainTooLarge { limit_mb, needs_mb }),
            _ => None,
        };
        refusal(status, error, data)
    }
}

impl WriteRefusal<CreateCloneFeagiRequestMessageError> for OldFormats {
    fn write(error: &CreateCloneFeagiRequestMessageError) -> Refusal {
        use CreateCloneFeagiRequestMessageError as E;
        let status = match error {
            E::BoardRule(_) => 409,
            E::MappingsRefused | E::EngineDamaged | E::CreationFailed => 500,
            _ => 400,
        };
        let data = match *error {
            E::BrainTooLarge { needs_mb, limit_mb } => Some(SizeData::BrainTooLarge { limit_mb, needs_mb }),
            E::BoardRule(_) => Some(SizeData::AsIs(error)),
            _ => None,
        };
        refusal(status, error, data)
    }
}

#[derive(Serialize)]
enum EditAreaData<'a> {
    BrainTooLarge {
        limit_mb: u64,
        needs_mb: u64,
    },
    ChannelsDontDivideWidth {
        channels: u16,
        width: u32,
    },
    TemporalDepthForgetsMemories {
        memory_areas: Vec<ForgottenArea>,
        not_listed: u32,
    },
    ResizeForgetsMemories {
        memory_areas: Vec<ForgottenArea>,
        not_listed: u32,
    },
    UnitRefused(UnitData<'a>),
    #[serde(untagged)]
    AsIs(&'a EditCorticalAreaFeagiRequestMessageError),
}

fn edit_area_data(error: &EditCorticalAreaFeagiRequestMessageError) -> EditAreaData<'_> {
    use EditCorticalAreaFeagiRequestMessageError as E;
    match error {
        &E::BrainTooLarge { needs_mb, limit_mb } => EditAreaData::BrainTooLarge { limit_mb, needs_mb },
        &E::ChannelsDontDivideWidth { width, channels } => EditAreaData::ChannelsDontDivideWidth { channels, width },
        E::TemporalDepthForgetsMemories { memory_areas, not_listed } => EditAreaData::TemporalDepthForgetsMemories {
            memory_areas: forgotten(memory_areas),
            not_listed: *not_listed,
        },
        E::ResizeForgetsMemories { memory_areas, not_listed } => EditAreaData::ResizeForgetsMemories {
            memory_areas: forgotten(memory_areas),
            not_listed: *not_listed,
        },
        E::UnitRefused(refused) => EditAreaData::UnitRefused(unit_data(refused)),
        _ => EditAreaData::AsIs(error),
    }
}

fn edit_area_status(error: &EditCorticalAreaFeagiRequestMessageError) -> u16 {
    use EditCorticalAreaFeagiRequestMessageError as E;
    match error {
        E::AreaUsedByAgent | E::AreaOwned | E::AreaOwnedGroup | E::GroupTaken | E::NotOfAUnit | E::ListedTwice => 409,
        E::ConnectomeEditFailed | E::ResizeTakenBack | E::EngineDamaged => 500,
        _ => 400,
    }
}

impl WriteRefusal<EditCorticalAreaFeagiRequestMessageError> for OldFormats {
    fn write(error: &EditCorticalAreaFeagiRequestMessageError) -> Refusal {
        use EditCorticalAreaFeagiRequestMessageError as E;
        let holds_data = matches!(
            error,
            E::FieldsNotSupported(_)
                | E::TemporalDepthForgetsMemories { .. }
                | E::NoRoomForMemoryCap { .. }
                | E::ResizeForgetsMemories { .. }
                | E::ResizeTooManyAreas { .. }
                | E::ChannelsDontDivideWidth { .. }
                | E::UnitRefused(_)
                | E::BrainTooLarge { .. }
                | E::OutOfRange(_)
        );
        refusal(edit_area_status(error), error, holds_data.then(|| edit_area_data(error)))
    }
}

#[derive(Serialize)]
enum CreateAreaData<'a> {
    DataTypeConfigNotSupported {
        config: u16,
        subunit: u8,
    },
    UnitRefused(UnitData<'a>),
    ResizeRefused {
        cortical_id: CorticalIdentifierBase64,
        reason: EditAreaData<'a>,
    },
    BrainTooLarge {
        limit_mb: u64,
        needs_mb: u64,
    },
    #[serde(untagged)]
    AsIs(&'a CreateCorticalAreaFeagiRequestMessageError),
}

impl WriteRefusal<CreateCorticalAreaFeagiRequestMessageError> for OldFormats {
    fn write(error: &CreateCorticalAreaFeagiRequestMessageError) -> Refusal {
        use CreateCorticalAreaFeagiRequestMessageError as E;
        let status = match error {
            E::EngineDamaged | E::CreationFailed => 500,
            E::ResizeRefused { reason, .. } => edit_area_status(reason),
            _ => 400,
        };
        let data = match error {
            &E::DataTypeConfigNotSupported { subunit, config } => Some(CreateAreaData::DataTypeConfigNotSupported { config, subunit }),
            E::UnitRefused(refused) => Some(CreateAreaData::UnitRefused(unit_data(refused))),
            E::ResizeRefused { cortical_id, reason } => Some(CreateAreaData::ResizeRefused {
                cortical_id: *cortical_id,
                reason: edit_area_data(reason),
            }),
            &E::BrainTooLarge { needs_mb, limit_mb } => Some(CreateAreaData::BrainTooLarge { limit_mb, needs_mb }),
            E::NoSuchSubunit { .. } | E::MissingDataTypeConfig { .. } | E::SubunitTooLarge { .. } => Some(CreateAreaData::AsIs(error)),
            _ => None,
        };
        refusal(status, error, data)
    }
}

impl WriteRefusal<EditMappingPropertiesFeagiRequestMessageError> for OldFormats {
    fn write(error: &EditMappingPropertiesFeagiRequestMessageError) -> Refusal {
        let board_rule = matches!(error, EditMappingPropertiesFeagiRequestMessageError::BoardRule(_));
        refusal(if board_rule { 409 } else { 400 }, error, board_rule.then_some(error))
    }
}

/// The first user of a modulator
#[derive(Serialize)]
#[serde(untagged)]
enum UserData {
    Area {
        cortical_area: CorticalIdentifierBase64,
    },
    Connection {
        dst_cortical_area: CorticalIdentifierBase64,
        src_cortical_area: CorticalIdentifierBase64,
    },
}

impl From<&ModulatorUserInfo> for UserData {
    fn from(user: &ModulatorUserInfo) -> Self {
        match *user {
            ModulatorUserInfo::Area { cortical_area } => UserData::Area { cortical_area },
            ModulatorUserInfo::Connection {
                src_cortical_area,
                dst_cortical_area,
            } => UserData::Connection {
                dst_cortical_area,
                src_cortical_area,
            },
        }
    }
}

#[derive(Serialize)]
enum ModulatorData {
    TypeInUse { first_user: UserData, users: u32 },
    ModulatorInUse { first_user: UserData, users: u32 },
}

impl WriteRefusal<WriteModulatorError> for OldFormats {
    fn write(error: &WriteModulatorError) -> Refusal {
        use WriteModulatorError as E;
        let status = match error {
            E::ModulatorNotFound => 404,
            E::ModulatorNameTaken | E::DriverTaken | E::TypeInUse { .. } => 409,
            E::EngineDamaged | E::ConnectomeEditFailed => 500,
            _ => 400,
        };
        let data = match error {
            E::TypeInUse { users, first_user } => Some(ModulatorData::TypeInUse {
                first_user: first_user.into(),
                users: *users,
            }),
            _ => None,
        };
        refusal(status, error, data)
    }
}

impl WriteRefusal<DeleteModulatorError> for OldFormats {
    fn write(error: &DeleteModulatorError) -> Refusal {
        use DeleteModulatorError as E;
        let status = match error {
            E::ModulatorNotFound => 404,
            E::ModulatorInUse { .. } | E::AreaUsedByAgent => 409,
            E::EngineDamaged | E::ConnectomeEditFailed => 500,
            _ => 400,
        };
        let data = match error {
            E::ModulatorInUse { users, first_user } => Some(ModulatorData::ModulatorInUse {
                first_user: first_user.into(),
                users: *users,
            }),
            _ => None,
        };
        refusal(status, error, data)
    }
}

#[derive(Serialize)]
struct PatternData {
    axis: PatternAxis,
    pair: u32,
    reason: PatternTextElementError,
    side: MappingEnd,
}

#[derive(Serialize)]
enum MorphologyData<'a, Error: Serialize> {
    UnreadablePattern(PatternData),
    #[serde(untagged)]
    AsIs(&'a Error),
}

fn unreadable_pattern<'a, Error: Serialize>(&PatternTextError { pair, side, axis, reason }: &PatternTextError) -> MorphologyData<'a, Error> {
    MorphologyData::UnreadablePattern(PatternData { axis, pair, reason, side })
}

impl WriteRefusal<CreateMorphologyFeagiRequestMessageError> for OldFormats {
    fn write(error: &CreateMorphologyFeagiRequestMessageError) -> Refusal {
        use CreateMorphologyFeagiRequestMessageError as E;
        let status = match error {
            E::MorphologyNameTaken => 409,
            _ => 400,
        };
        let data = match error {
            E::UnreadablePattern(pattern) => Some(unreadable_pattern::<E>(pattern)),
            _ => None,
        };
        refusal(status, error, data)
    }
}

impl WriteRefusal<EditMorphologyFeagiRequestMessageError> for OldFormats {
    fn write(error: &EditMorphologyFeagiRequestMessageError) -> Refusal {
        use EditMorphologyFeagiRequestMessageError as E;
        let status = match error {
            E::BoardRule(_) => 409,
            E::MorphologyNotFound => 404,
            _ => 400,
        };
        let data = match error {
            E::UnreadablePattern(pattern) => Some(unreadable_pattern(pattern)),
            E::BoardRule(_) => Some(MorphologyData::AsIs(error)),
            _ => None,
        };
        refusal(status, error, data)
    }
}

impl WriteRefusal<EditRegionError> for OldFormats {
    fn write(error: &EditRegionError) -> Refusal {
        use EditRegionError as E;
        let status = match error {
            E::NoRegionToDelete => 404,
            E::AreaUsedByAgent | E::AreaOwned | E::BoardRule(_) | E::PortRefused(_) => 409,
            E::EngineDamaged | E::ConnectomeEditFailed => 500,
            _ => 400,
        };
        let holds_data = matches!(
            error,
            E::AreaNotAllowedInRoot(_)
                | E::AreaOnlyAllowedInRoot(_)
                | E::BoardRule(_)
                | E::InvalidPorts(_)
                | E::PortRefused(_)
                | E::FieldRequired(_)
                | E::FieldNotSupported(_)
                | E::ModulatorUsedOutside { .. }
        );
        refusal(status, error, holds_data.then_some(error))
    }
}

//endregion
