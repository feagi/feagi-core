//! Answers the requests about modulators. The genome knows them by ID, programs by name

use super::cortical_area::modulator_user_info;
use super::cortical_mapping::shortest_decimal;
use crate::genome_worker::genome_server::change_log::{ChangeLog, ChangeSnapshot, GenomeChangeOperation};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::modulator::ModulatorID;
use crate::data::containers::modulator::ModulatorContainer;
use crate::data::genomes::designer::{EditModulatorError, GenomeConnectomeEditError, GenomeDesigner, ModulatorUser};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorSettingsError, ModulatorStrength, ModulatorTiming};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// What the calls that give nothing else answer
const SUCCESS: &str = "success";

/// In the order programs list them
const KINDS: [ModulatorKind; 10] = [
    ModulatorKind::FiringThreshold,
    ModulatorKind::Leak,
    ModulatorKind::ConstantLeak,
    ModulatorKind::FiringProbability,
    ModulatorKind::TransmissionGain,
    ModulatorKind::Gate,
    ModulatorKind::Reward,
    ModulatorKind::LearningRate,
    ModulatorKind::MemoryFormation,
    ModulatorKind::MemoryFreeze,
];

/// Kinds of the old core that wait for what they act on
const KINDS_TO_COME: [&str; 2] = ["memory.capture", "memory.forget"];

/// The name programs know a kind by, as in genomes of the old core
const fn kind_name(kind: ModulatorKind) -> &'static str {
    match kind {
        ModulatorKind::FiringThreshold => "neuro.firing_threshold",
        ModulatorKind::Leak => "neuro.leak",
        ModulatorKind::ConstantLeak => "neuro.constant_leak",
        ModulatorKind::FiringProbability => "neuro.firing_probability",
        ModulatorKind::TransmissionGain => "synaptic.transmission_gain",
        ModulatorKind::Gate => "synaptic.gate",
        ModulatorKind::Reward => "synaptic.reward",
        ModulatorKind::LearningRate => "synaptic.learning_rate",
        ModulatorKind::MemoryFormation => "memory.formation",
        ModulatorKind::MemoryFreeze => "memory.freeze",
    }
}

pub(crate) async fn modulator_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<ModulatorRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
) -> bool {
    let answer = async |request: ModulatorRequests| match &request {
        ModulatorRequests::Nothing => ModulatorResponses::Nothing,
        ModulatorRequests::ReadModulatorTypes(_) => {
            let types = KINDS.iter().map(|kind| kind_name(*kind).to_string()).collect();
            ModulatorResponses::ReadModulatorTypes(Ok(ReadModulatorTypesFeagiRequestMessageResponse { types }))
        }
        ModulatorRequests::ReadModulators(_) => {
            let modulators = graph.get_modulators().values();
            let modulators = modulators
                .map(|modulator| (modulator.get_name().to_string(), modulator_info(modulator)))
                .collect();
            ModulatorResponses::ReadModulators(Ok(ReadModulatorsFeagiRequestMessageResponse { modulators }))
        }
        ModulatorRequests::ReadModulator(m) => ModulatorResponses::ReadModulator(
            find_modulator(graph, &m.modulator_id)
                .map(|(_, modulator)| ReadModulatorFeagiRequestMessageResponse {
                    modulator: modulator_info(modulator),
                })
                .ok_or(ReadModulatorFeagiRequestMessageError::ModulatorNotFound),
        ),
        ModulatorRequests::ReadModulatorUsage(m) => ModulatorResponses::ReadModulatorUsage(
            find_modulator(graph, &m.modulator_id)
                .map(|(id, _)| usage_of(graph.users_of_modulator(&id)))
                .ok_or(ReadModulatorUsageFeagiRequestMessageError::ModulatorNotFound),
        ),
        ModulatorRequests::CreateModulator(m) => ModulatorResponses::CreateModulator(create_and_record(graph, changes, m, None).await),
        ModulatorRequests::EditModulator(m) => ModulatorResponses::EditModulator(change_and_record(graph, changes, m).await),
        ModulatorRequests::EditModulatorRename(m) => ModulatorResponses::EditModulatorRename(rename_and_record(graph, changes, m)),
        ModulatorRequests::DeleteModulator(m) => ModulatorResponses::DeleteModulator(delete_and_record(graph, changes, m).await),
    };
    responder.try_process_next(answer).await.is_ok()
}

pub(super) async fn create_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateModulatorFeagiRequestMessage,
    driver_id: Option<CorticalIdentifier>,
) -> Result<CreateModulatorFeagiRequestMessageResponse, WriteModulatorError> {
    let created = create_modulator(graph, request, driver_id).await?;
    let write = created.modulator.clone();
    // The driver is made with the modulator if none was asked for
    if let Some(driver_cortical_id) = write.driver_cortical_id {
        let made_driver = request.settings.driver_cortical_id.is_none();
        let after = Some(ChangeSnapshot::Modulator(write.clone()));
        let modulator_id = request.name.modulator_id.trim().to_string();
        let operation = GenomeChangeOperation::CreateModulator { modulator_id, write, driver_cortical_id, made_driver };
        changes.record(request.author.change_agent_id.as_ref(), None, operation, None, after);
    }
    Ok(created)
}

pub(super) async fn change_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &EditModulatorFeagiRequestMessage,
) -> Result<EditModulatorFeagiRequestMessageResponse, WriteModulatorError> {
    let before = info_of(graph, &request.name.modulator_id);
    let changed = change_modulator(graph, request).await?;
    let write = changed.modulator.clone();
    let after = Some(ChangeSnapshot::Modulator(write.clone()));
    let operation = GenomeChangeOperation::UpdateModulator { modulator_id: request.name.modulator_id.clone(), write };
    changes.record(request.author.change_agent_id.as_ref(), None, operation, before.map(ChangeSnapshot::Modulator), after);
    Ok(changed)
}

pub(super) fn rename_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &EditModulatorRenameFeagiRequestMessage,
) -> Result<EditModulatorRenameFeagiRequestMessageResponse, EditModulatorRenameFeagiRequestMessageError> {
    let before = info_of(graph, &request.old_modulator_id);
    let renamed = rename_modulator(graph, request)?;
    let after = info_of(graph, &renamed.new_modulator_id).map(ChangeSnapshot::Modulator);
    let operation = GenomeChangeOperation::RenameModulator { old_id: renamed.old_modulator_id.clone(), new_id: renamed.new_modulator_id.clone() };
    changes.record(request.change_agent_id.as_ref(), None, operation, before.map(ChangeSnapshot::Modulator), after);
    Ok(renamed)
}

pub(super) async fn delete_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &DeleteModulatorFeagiRequestMessage,
) -> Result<DeleteModulatorFeagiRequestMessageResponse, DeleteModulatorError> {
    let before = info_of(graph, &request.modulator_id);
    let deleted = delete_modulator(graph, &request.modulator_id).await?;
    let operation = GenomeChangeOperation::DeleteModulator { modulator_id: request.modulator_id.clone(), force: request.force.unwrap_or(false) };
    changes.record(request.change_agent_id.as_ref(), None, operation, before.map(ChangeSnapshot::Modulator), None);
    Ok(deleted)
}

fn info_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, name: &str) -> Option<ModulatorInfo> {
    find_modulator(graph, name).map(|(_, modulator)| modulator_info(modulator))
}

fn find_modulator<'a, FIQ: FeagiIndexQuantization>(graph: &'a GenomeDesigner<FIQ>, name: &str) -> Option<(ModulatorID, &'a ModulatorContainer)> {
    let mut modulators = graph.get_modulators().iter();
    modulators
        .find(|(_, modulator)| modulator.get_name() == name)
        .map(|(id, modulator)| (*id, modulator))
}

fn modulator_info(modulator: &ModulatorContainer) -> ModulatorInfo {
    let settings = modulator.get_settings();
    let full_scale_potential = match settings.strength() {
        ModulatorStrength::Fixed => None,
        ModulatorStrength::Graded { full_scale } => Some(shortest_decimal(full_scale)),
    };
    ModulatorInfo {
        modulator_type: kind_name(settings.kind()).to_string(),
        magnitude_percent: shortest_decimal(settings.magnitude_percent()),
        effect_duration_bursts: settings.timing().duration_bursts,
        rest_bursts: settings.timing().pause_bursts,
        graded: full_scale_potential.is_some(),
        full_scale_potential,
        driver_cortical_id: modulator.get_driver().map(|driver| driver.to_base_64()),
        recency_window_bursts: None,
    }
}

fn usage_of(users: Vec<ModulatorUser>) -> ReadModulatorUsageFeagiRequestMessageResponse {
    let mut usage = ReadModulatorUsageFeagiRequestMessageResponse {
        areas: Vec::new(),
        mappings: Vec::new(),
    };
    for user in users {
        match user {
            ModulatorUser::Area(area) => usage.areas.push(area.to_base_64()),
            ModulatorUser::Mapping { source, destination } | ModulatorUser::LearnedMapping { source, destination } => {
                usage.mappings.push(ModulatedConnection {
                    src: source.to_base_64(),
                    dst: destination.to_base_64(),
                });
            }
        }
    }
    usage
}

/// The settings a request asks for
fn asked_settings(asked: &ModulatorInfo) -> Result<ModulatorSettings, WriteModulatorError> {
    use WriteModulatorError as Error;
    let name = asked.modulator_type.as_str();
    if KINDS_TO_COME.contains(&name) {
        return Err(Error::UnsupportedModulatorType);
    }
    let kind = KINDS
        .into_iter()
        .find(|kind| kind_name(*kind) == name)
        .ok_or(Error::UnknownModulatorType)?;
    if asked.recency_window_bursts.is_some() {
        return Err(Error::UnsupportedRecencyWindow);
    }
    let strength = match asked.graded {
        true => ModulatorStrength::Graded {
            full_scale: asked.full_scale_potential.ok_or(Error::InvalidFullScale)? as f32,
        },
        false => ModulatorStrength::Fixed,
    };
    let timing = ModulatorTiming {
        duration_bursts: asked.effect_duration_bursts,
        pause_bursts: asked.rest_bursts,
    };
    ModulatorSettings::new(kind, asked.magnitude_percent as f32, strength, timing).map_err(|error| match error {
        ModulatorSettingsError::MagnitudeNotFinite
        | ModulatorSettingsError::MagnitudeBelowMinus100
        | ModulatorSettingsError::FreezeMagnitudeNotPositive => Error::InvalidMagnitude,
        ModulatorSettingsError::DurationZero => Error::InvalidEffectDuration,
        ModulatorSettingsError::FullScaleNotPositive => Error::InvalidFullScale,
    })
}

async fn create_modulator<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateModulatorFeagiRequestMessage,
    driver_id: Option<CorticalIdentifier>,
) -> Result<CreateModulatorFeagiRequestMessageResponse, WriteModulatorError> {
    let name = request.name.modulator_id.trim();
    if name.is_empty() {
        return Err(WriteModulatorError::BlankName);
    }
    let settings = asked_settings(&request.settings)?;
    let driver = request.settings.driver_cortical_id.map(Into::into);
    let id = graph.create_modulator(name.to_string(), settings, driver, driver_id).await.map_err(write_error)?;
    let modulator = modulator_info(&graph.get_modulators()[&id]);
    Ok(CreateModulatorFeagiRequestMessageResponse { modulator })
}

async fn change_modulator<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditModulatorFeagiRequestMessage,
) -> Result<EditModulatorFeagiRequestMessageResponse, WriteModulatorError> {
    let (id, _) = find_modulator(graph, &request.name.modulator_id).ok_or(WriteModulatorError::ModulatorNotFound)?;
    let settings = asked_settings(&request.settings)?;
    let driver = request.settings.driver_cortical_id.map(Into::into);
    graph.change_modulator(&id, settings, driver).await.map_err(write_error)?;
    let modulator = modulator_info(&graph.get_modulators()[&id]);
    Ok(EditModulatorFeagiRequestMessageResponse { modulator })
}

fn write_error<FIQ: FeagiIndexQuantization>(error: EditModulatorError<FIQ>) -> WriteModulatorError {
    use WriteModulatorError as Error;
    match error {
        EditModulatorError::ModulatorNotFound(_) => Error::ModulatorNotFound,
        EditModulatorError::NameTaken => Error::ModulatorNameTaken,
        EditModulatorError::CorticalAreaNotFound(_) => Error::DriverNotFound,
        EditModulatorError::AreaDrivesAnother(_) => Error::DriverTaken,
        EditModulatorError::HasDriver => Error::DriverCannotChange,
        EditModulatorError::KindInUse { users, first } | EditModulatorError::InUse { users, first } => Error::TypeInUse {
            users: users as u32,
            first_user: modulator_user_info(&first),
        },
        EditModulatorError::LearningIntoRewardDriver(_) => Error::LearningIntoRewardDriver,
        EditModulatorError::Connectome(GenomeConnectomeEditError::TooManyModulators) => Error::TooManyModulators,
        EditModulatorError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
        EditModulatorError::AreaUsedByAgent(_)
        | EditModulatorError::List(_)
        | EditModulatorError::InvalidCorticalID(_)
        | EditModulatorError::CollidingCorticalID(_)
        | EditModulatorError::CollidingModulatorID(_)
        | EditModulatorError::Connectome(_) => Error::ConnectomeEditFailed,
    }
}

fn rename_modulator<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditModulatorRenameFeagiRequestMessage,
) -> Result<EditModulatorRenameFeagiRequestMessageResponse, EditModulatorRenameFeagiRequestMessageError> {
    use EditModulatorRenameFeagiRequestMessageError as Error;
    let (id, _) = find_modulator(graph, &request.old_modulator_id).ok_or(Error::ModulatorNotFound)?;
    let name = request.new_modulator_id.trim();
    if name.is_empty() {
        return Err(Error::BlankName);
    }
    // The modulator is there, so only the name can be refused
    graph.rename_modulator(&id, name.to_string()).map_err(|_| Error::ModulatorNameTaken)?;
    Ok(EditModulatorRenameFeagiRequestMessageResponse {
        status: SUCCESS.to_string(),
        old_modulator_id: request.old_modulator_id.clone(),
        new_modulator_id: name.to_string(),
    })
}

async fn delete_modulator<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    name: &str,
) -> Result<DeleteModulatorFeagiRequestMessageResponse, DeleteModulatorError> {
    use DeleteModulatorError as Error;
    let (id, _) = find_modulator(graph, name).ok_or(Error::ModulatorNotFound)?;
    graph.delete_modulator(&id).await.map_err(|error| match error {
        EditModulatorError::ModulatorNotFound(_) => Error::ModulatorNotFound,
        EditModulatorError::InUse { users, first } => Error::ModulatorInUse {
            users: users as u32,
            first_user: modulator_user_info(&first),
        },
        EditModulatorError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        EditModulatorError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
        _ => Error::ConnectomeEditFailed,
    })?;
    Ok(DeleteModulatorFeagiRequestMessageResponse { status: SUCCESS.to_string() })
}
