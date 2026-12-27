//! Repeats a change recorded on another brain. Each goes through the function its own call uses, with the IDs rolled there

use super::region::{find_region, region_entries};
use super::{burst_engine, cortical_area, cortical_mapping, modulator, morphology, region_recording};
use crate::feagi_genome::basis::brain_region_ports::{PortSignal, PortSignalSource};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, RegionPortsEdit};
use crate::feagi_genome::genome_worker::genome_server::change_log::{
    AreaOrigin, ChangeLog, ChangeSnapshot, CreatedAreaParams, GenomeChangeOperation, RecordedRule,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaInfo, CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, WrittenNumber,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    ApplyChangeError, ChangeApplyStatus, CreateChangesApplyFeagiRequestMessage, CreateChangesApplyFeagiRequestMessageResponse,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::unit_codes;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{BTreeMap, HashMap};

/// What a create calls a memory area
const MEMORY_SUB_GROUP: &str = "MEMORY";

pub(super) async fn apply_change<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateChangesApplyFeagiRequestMessage,
) -> Result<CreateChangesApplyFeagiRequestMessageResponse, ApplyChangeError> {
    if changes.contains(request.change_id) {
        return Ok(CreateChangesApplyFeagiRequestMessageResponse {
            status: ChangeApplyStatus::AlreadyApplied,
            sequence: None,
        });
    }
    let latest = changes.latest();
    let result = replay(graph, changes, &request.operation, request.after.as_ref()).await;
    let made_any = changes.latest() != latest;
    let sequence = changes.mark_replayed(latest, request.change_id, request.group_id, request.time, result.is_ok());
    match result {
        Err(_) if made_any => Err(ApplyChangeError::PartlyMade),
        Err(_) if graph.is_engine_damaged() => Err(ApplyChangeError::EngineFailed),
        Err(error) => Err(error),
        Ok(()) if !made_any => Err(ApplyChangeError::NothingToChange),
        Ok(()) => Ok(CreateChangesApplyFeagiRequestMessageResponse {
            status: ChangeApplyStatus::Applied,
            sequence,
        }),
    }
}

async fn replay<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    operation: &GenomeChangeOperation,
    after: Option<&ChangeSnapshot>,
) -> Result<(), ApplyChangeError> {
    use GenomeChangeOperation as Op;
    match operation {
        Op::CreateCorticalAreas { params } => create_areas(graph, changes, params, after).await,
        Op::UpdateCorticalArea { cortical_id, changes: asked } => {
            let id = existing(graph, cortical_id)?;
            cortical_area::refuse_other_fields(graph, &id, &asked.changes, cortical_area::given_keys(&asked.others)).map_err(|error| match error {
                EditCorticalAreaFeagiRequestMessageError::FieldsNotSupported(names) => ApplyChangeError::FieldsNotSupported(names),
                other => refused(other),
            })?;
            cortical_area::change_and_record(graph, changes, None, &id, &asked.changes)
                .await
                .map(drop)
                .map_err(refused)
        }
        Op::DeleteCorticalArea { cortical_id } => cortical_area::delete_and_record(graph, changes, cortical_id)
            .await
            .map(drop)
            .map_err(refused),
        Op::MoveIoGroups { moves } => {
            let request = CreateMoveGroupsFeagiRequestMessage {
                moves: moves.clone(),
                requester_agent_id: None,
            };
            cortical_area::move_groups(graph, changes, &request).map(drop).map_err(refused)
        }
        Op::CreateBrainRegion { params } => {
            let new = NewRegion {
                title: params.name.clone(),
                region_id: Some(params.region_id.clone()),
                parent_region_id: params.parent_id.clone(),
                region_type: params.region_type,
                coordinate_2d: params.coordinate_2d,
                coordinate_3d: params.coordinate_3d,
                areas: params.areas.clone(),
                regions: params.regions.clone(),
                designated_inputs: None,
                designated_outputs: None,
                port_encoding: None,
            };
            let ports = RegionPortsEdit {
                inputs: Some(area_ids(&params.designated_inputs)?),
                outputs: Some(area_ids(&params.designated_outputs)?),
                signals: stated(&params.port_encoding)?,
            };
            region_recording::create_and_record(graph, changes, &new, Some(ports))
                .map(drop)
                .map_err(refused)
        }
        Op::UpdateBrainRegion { region_id, properties } => {
            let edit = RegionEdit {
                region_id: region_id.clone(),
                title: properties.title.clone(),
                description: properties.description.clone(),
                coordinate_2d: properties.coordinate_2d,
                coordinate_3d: properties.coordinate_3d,
                region_type: None,
                designated_inputs: None,
                designated_outputs: None,
                port_encoding: None,
                others: Default::default(),
            };
            let signals = match &properties.port_encoding {
                None => Vec::new(),
                Some(asked) => {
                    // Those stated here and not in the change are taken back
                    let id = find_region(region_id).map_err(refused)?.to_uuid_string();
                    let held = region_entries(graph).remove(&id).ok_or(ApplyChangeError::NotFound)?;
                    let taken_back = held
                        .port_encoding
                        .into_iter()
                        .filter(|(area, entry)| entry.source == PortEncodingSource::Author && !asked.contains_key(area))
                        .map(|(area, _)| Ok((area_id(&area)?, None)))
                        .collect::<Result<Vec<_>, ApplyChangeError>>()?;
                    let mut signals = stated(asked)?;
                    signals.extend(taken_back);
                    signals
                }
            };
            let ports = RegionPortsEdit {
                inputs: properties.designated_inputs.as_deref().map(area_ids).transpose()?,
                outputs: properties.designated_outputs.as_deref().map(area_ids).transpose()?,
                signals,
            };
            region_recording::edit_and_record(graph, changes, &edit, Some(ports))
                .map(drop)
                .map_err(refused)
        }
        Op::DeleteBrainRegion { region_id } => region_recording::delete_with_members_and_record(graph, changes, region_id)
            .await
            .map(drop)
            .map_err(refused),
        Op::DeleteBrainRegionRaiseMembers { region_id } => region_recording::delete_raising_and_record(graph, changes, region_id).map_err(refused),
        Op::ChangeRegionMembership { areas, regions, to_region } => {
            let into = RegionRelocation {
                coordinate_2d: None,
                coordinate_3d: None,
                parent_region_id: Some(to_region.clone()),
            };
            let members = areas.iter().map(|area| area.as_str().to_string()).chain(regions.iter().cloned());
            let relocations = members.map(|member| (member, into.clone())).collect();
            region_recording::relocate_and_record(graph, changes, &relocations)
                .map(drop)
                .map_err(refused)
        }
        Op::CreateMorphology { morphology_id, morphology } => {
            let (morphology_type, morphology_parameters) = rule_request(morphology);
            let request = CreateMorphologyFeagiRequestMessage {
                morphology_name: morphology_id.clone(),
                morphology_type,
                morphology_parameters,
            };
            morphology::create_and_record(graph, changes, &request).map(drop).map_err(refused)
        }
        Op::UpdateMorphology { morphology_id, morphology } => {
            let (morphology_type, morphology_parameters) = rule_request(morphology);
            let request = EditMorphologyFeagiRequestMessage {
                morphology_name: morphology_id.clone(),
                morphology_type,
                morphology_parameters,
            };
            morphology::edit_morphology(graph, changes, &request).await.map(drop).map_err(refused)
        }
        Op::DeleteMorphology { morphology_id } => {
            let request = DeleteMorphologyFeagiRequestMessage {
                morphology_name: morphology_id.clone(),
            };
            morphology::delete_and_record(graph, changes, &request).map(drop).map_err(refused)
        }
        Op::RenameMorphology { old_id, new_id } => {
            let request = EditRenameFeagiRequestMessage {
                old_morphology_id: old_id.clone(),
                new_morphology_id: new_id.clone(),
            };
            morphology::rename_and_record(graph, changes, &request).map(drop).map_err(refused)
        }
        Op::UpdateCorticalMapping {
            src_area_id,
            dst_area_id,
            mapping_data,
            twin_cortical_id,
        } => {
            let (source, destination) = (existing(graph, src_area_id)?, existing(graph, dst_area_id)?);
            if mapping_data.is_empty() {
                let request = DeleteMappingFeagiRequestMessage {
                    src_cortical_area: *src_area_id,
                    dst_cortical_area: *dst_area_id,
                };
                return cortical_mapping::delete_and_record(graph, changes, &request)
                    .await
                    .map(drop)
                    .map_err(refused);
            }
            let twin = twin_cortical_id.map(CorticalIdentifier::from);
            if let Some(twin) = twin {
                let has = graph
                    .memory_inputs
                    .get(&CorticalMappingMemoryInputIdentifier { source, memory: destination })
                    .map(|input| input.twin);
                let fits = match has {
                    Some(has) => has == Some(twin),
                    None => !graph.cortical_areas.contains_key(&twin) && CSTProcessingInterconnect::owns_cortical_identifier(&twin),
                };
                if !fits {
                    return Err(ApplyChangeError::Taken);
                }
            }
            let request = EditMappingPropertiesFeagiRequestMessage {
                src_cortical_area: *src_area_id,
                dst_cortical_area: *dst_area_id,
                mapping_string: mapping_data.clone(),
            };
            cortical_mapping::edit_and_record(graph, changes, &request, twin)
                .await
                .map(drop)
                .map_err(refused)
        }
        Op::CreateModulator {
            modulator_id,
            write,
            driver_cortical_id,
            made_driver,
        } => {
            let driver = CorticalIdentifier::from(*driver_cortical_id);
            if *made_driver && (graph.cortical_areas.contains_key(&driver) || !CSTProcessingModulatorDriver::owns_cortical_identifier(&driver)) {
                return Err(ApplyChangeError::Taken);
            }
            let mut settings = write.clone();
            settings.driver_cortical_id = (!*made_driver).then_some(*driver_cortical_id);
            let request = CreateModulatorFeagiRequestMessage {
                name: ModulatorName {
                    modulator_id: modulator_id.clone(),
                },
                settings,
            };
            modulator::create_and_record(graph, changes, &request, made_driver.then_some(driver))
                .await
                .map(drop)
                .map_err(refused)
        }
        Op::UpdateModulator { modulator_id, write } => {
            let request = EditModulatorFeagiRequestMessage {
                name: ModulatorName {
                    modulator_id: modulator_id.clone(),
                },
                settings: write.clone(),
            };
            modulator::change_and_record(graph, changes, &request).await.map(drop).map_err(refused)
        }
        Op::RenameModulator { old_id, new_id } => {
            let request = EditModulatorRenameFeagiRequestMessage {
                old_modulator_id: old_id.clone(),
                new_modulator_id: new_id.clone(),
            };
            modulator::rename_and_record(graph, changes, &request).map(drop).map_err(refused)
        }
        Op::DeleteModulator { modulator_id, force } => {
            let request = DeleteModulatorFeagiRequestMessage {
                modulator_id: modulator_id.clone(),
                force: Some(*force),
            };
            modulator::delete_and_record(graph, changes, &request).await.map(drop).map_err(refused)
        }
        Op::SetSimulationTimestep { timestep_s } => {
            let request = CreateSimulationTimestepFeagiRequestMessage {
                simulation_timestep: *timestep_s,
            };
            burst_engine::set_timestep_and_record(graph, changes, &request)
                .await
                .map(drop)
                .map_err(refused)
        }
    }
}

/// The error of a call that a repeat goes through
trait CallError {
    /// The connectome failed it, which isn't found before something may have been changed
    fn is_of_engine(&self) -> bool;
}

macro_rules! call_errors {
    ($($error:ident: $engine:pat),* $(,)?) => {
        $(impl CallError for $error {
            fn is_of_engine(&self) -> bool {
                matches!(self, $engine)
            }
        })*
    };
}

call_errors!(
    CreateCustomCorticalAreaFeagiRequestMessageError: Self::EngineDamaged | Self::CreationFailed,
    CreateCloneFeagiRequestMessageError: Self::EngineDamaged | Self::CreationFailed,
    CreateCorticalAreaFeagiRequestMessageError: Self::EngineDamaged | Self::CreationFailed,
    EditCorticalAreaFeagiRequestMessageError: Self::EngineDamaged | Self::ConnectomeEditFailed,
    DeleteCorticalAreaFeagiRequestMessageError: Self::EngineDamaged | Self::ConnectomeEditFailed,
    // The one conflict a mapping's calls declare stands for the connectome too
    EditMappingPropertiesFeagiRequestMessageError: Self::MappingConflict,
    DeleteMappingFeagiRequestMessageError: Self::MappingConflict,
    EditMorphologyFeagiRequestMessageError: Self::MappingConflict,
    WriteModulatorError: Self::EngineDamaged | Self::ConnectomeEditFailed,
    DeleteModulatorError: Self::EngineDamaged | Self::ConnectomeEditFailed,
    EditRegionError: Self::EngineDamaged | Self::ConnectomeEditFailed,
    CreateSimulationTimestepFeagiRequestMessageError: Self::ConnectomeNotResponding,
);

/// For the errors of calls that change no connectome
macro_rules! never_of_engine {
    ($($error:ident),*) => {
        $(impl CallError for $error {
            fn is_of_engine(&self) -> bool {
                false
            }
        })*
    };
}

never_of_engine!(
    CreateMoveGroupsFeagiRequestMessageError,
    CreateMorphologyFeagiRequestMessageError,
    DeleteMorphologyFeagiRequestMessageError,
    EditRenameFeagiRequestMessageError,
    EditModulatorRenameFeagiRequestMessageError
);

/// The reason a call gives for refusing stays in that call's own words, which may not be meant for this one
fn refused<E: CallError>(error: E) -> ApplyChangeError {
    match error.is_of_engine() {
        true => ApplyChangeError::EngineFailed,
        false => ApplyChangeError::Refused,
    }
}

fn existing<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifierBase64) -> Result<CorticalIdentifier, ApplyChangeError> {
    let id = CorticalIdentifier::from(*id);
    graph.cortical_areas.contains_key(&id).then_some(id).ok_or(ApplyChangeError::NotFound)
}

fn area_id(text: &str) -> Result<CorticalIdentifier, ApplyChangeError> {
    text.parse::<CorticalIdentifierBase64>()
        .map(CorticalIdentifier::from)
        .map_err(|_| ApplyChangeError::Refused)
}

fn area_ids(texts: &[String]) -> Result<Vec<CorticalIdentifier>, ApplyChangeError> {
    texts.iter().map(|text| area_id(text)).collect()
}

/// The signal types a person stated. Those found from the wiring are found again
fn stated(entries: &BTreeMap<String, PortEncodingEntry>) -> Result<Vec<(CorticalIdentifier, Option<PortSignal>)>, ApplyChangeError> {
    entries
        .iter()
        .filter(|(_, entry)| entry.source == PortEncodingSource::Author)
        .map(|(area, entry)| {
            let signal = PortSignal {
                kind: entry.kind,
                signed: entry.signed,
                frame: entry.frame,
                positioning: entry.positioning,
                source: PortSignalSource::Author,
            };
            Ok((area_id(area)?, Some(signal)))
        })
        .collect()
}

/// The type and parameters of a create or update of a morphology that make this rule
fn rule_request(rule: &RecordedRule) -> (String, MorphologyParameters) {
    let (morphology_type, parameters) = match rule {
        RecordedRule::Vectors(vectors) => (
            "vectors",
            MorphologyParameters::BareVectors(vectors.iter().map(|vector| vector.map(i64::from)).collect()),
        ),
        RecordedRule::Patterns(patterns) => ("patterns", MorphologyParameters::Patterns(PatternsOnly::Patterns(patterns.clone()))),
        RecordedRule::Randomizer { seed } => ("randomizer", MorphologyParameters::Randomizer(RandomizerParameters { seed: Some(*seed) })),
    };
    (morphology_type.to_string(), parameters)
}

/// The settings of a made area that the entry's params don't hold
fn made_area<'a>(after: Option<&'a ChangeSnapshot>, id: &CorticalIdentifierBase64) -> Option<&'a CorticalAreaInfo> {
    match after? {
        ChangeSnapshot::Area(area) => Some(area).filter(|area| area.cortical_id == *id),
        ChangeSnapshot::Areas(areas) => areas.get(id.as_str()),
        _ => None,
    }
}

/// The areas one create entry made: one custom, memory or copied area, or those of one unit
async fn create_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    params: &[CreatedAreaParams],
    after: Option<&ChangeSnapshot>,
) -> Result<(), ApplyChangeError> {
    let Some(first) = params.first() else {
        return Err(ApplyChangeError::Refused);
    };
    if params
        .iter()
        .any(|area| graph.cortical_areas.contains_key(&CorticalIdentifier::from(area.cortical_id)))
    {
        return Err(ApplyChangeError::Taken);
    }
    let id = CorticalIdentifier::from(first.cortical_id);
    let made = made_area(after, &first.cortical_id);
    let is_uniform = made.map(|area| area.neuron_psp_uniform_distribution);
    let [x, y] = first.position_2d;
    let coordinates_2d = Some([Some(x), Some(y)]);
    match &first.made_as {
        AreaOrigin::Custom | AreaOrigin::Memory => {
            let is_memory = matches!(first.made_as, AreaOrigin::Memory);
            let is_of_kind = match is_memory {
                true => CSTProcessingMemory::owns_cortical_identifier(&id),
                false => CSTProcessingInterconnect::owns_cortical_identifier(&id),
            };
            if params.len() != 1 || !is_of_kind {
                return Err(ApplyChangeError::Refused);
            }
            let request = CreateCustomCorticalAreaFeagiRequestMessage {
                cortical_name: first.name.clone(),
                cortical_dimensions: first.dimensions,
                coordinates_3d: first.position,
                coordinates_2d,
                brain_region_id: first.region_id.clone().ok_or(ApplyChangeError::Refused)?,
                cortical_sub_group: made.and_then(|area| area.cortical_sub_group.clone()),
                sub_group_id: is_memory.then(|| MEMORY_SUB_GROUP.to_string()),
                cortical_group: None,
                psp_uniform_distribution: is_uniform,
                neuron_psp_uniform_distribution: None,
            };
            cortical_area::create_custom_cortical_area(graph, changes, &request, Some(id))
                .await
                .map(drop)
                .map_err(refused)
        }
        AreaOrigin::Clone { source_id } => {
            if params.len() != 1 || !(CSTProcessingInterconnect::owns_cortical_identifier(&id) || CSTProcessingMemory::owns_cortical_identifier(&id))
            {
                return Err(ApplyChangeError::Refused);
            }
            let request = CreateCloneFeagiRequestMessage {
                source_area_id: *source_id,
                new_name: first.name.clone(),
                coordinates_3d: first.position,
                coordinates_2d: first.position_2d,
                parent_region_id: first.region_id.clone(),
                // They are changes of their own
                clone_cortical_mapping: false,
            };
            cortical_area::clone_and_record(graph, changes, &request, Some(id))
                .await
                .map(drop)
                .map_err(refused)
        }
        AreaOrigin::Unit {
            unit_key,
            group_id,
            device_count,
            unit_position,
            unit_name,
            ..
        } => {
            let mut ids = Vec::with_capacity(params.len());
            let mut codings = HashMap::new();
            let mut sizes = HashMap::new();
            for area in params {
                let AreaOrigin::Unit {
                    subunit,
                    data_type_config,
                    per_device_dimensions,
                    ..
                } = &area.made_as
                else {
                    return Err(ApplyChangeError::Refused);
                };
                ids.push((*subunit, CorticalIdentifier::from(area.cortical_id)));
                codings.insert(*subunit, WrittenNumber(u32::from(*data_type_config)));
                if let Some(size) = per_device_dimensions {
                    sizes.insert(*subunit, *size);
                }
            }
            let unit = unit_codes::sensors()
                .chain(unit_codes::motors())
                .find(|&unit| unit_codes::unit_key(unit) == *unit_key)
                .ok_or(ApplyChangeError::Refused)?;
            let wanted = cortical_area::UnitWanted {
                device_count: *device_count,
                coordinates_3d: *unit_position,
                coordinates_2d,
                name: unit_name.as_deref(),
                data_type_configs_by_subunit: &codings,
                group: *group_id,
                neurons_per_voxel: None,
                per_device_dimensions: None,
                per_device_dimensions_by_subunit: Some(&sizes),
                forget_memories: None,
                psp_uniform_distribution: is_uniform,
            };
            cortical_area::create_unit_areas(graph, changes, unit, &wanted, Some(&ids))
                .await
                .map(drop)
                .map_err(refused)
        }
    }
}
