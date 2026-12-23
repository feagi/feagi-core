//! Makes a change recorded on another brain. Each goes through the function its REST call uses, with the IDs rolled there

// A reason is kept in place, without an allocation of its own
#![allow(clippy::result_large_err)]

use super::region::{find_region, region_entries};
use super::{burst_engine, cortical_area, cortical_mapping, modulator, morphology, region_recording};
use crate::basis::brain_region_ports::{PortSignal, PortSignalSource};
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::basis::cortical_area::CorticalSubType;
use crate::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::genome_worker::genome_server::change_log::{
    AreaOrigin, ChangeLog, ChangeSnapshot, CreatedAreaParams, GenomeChangeOperation, RecordedRule, ReplayedChange,
};
use crate::data::genomes::designer::{GenomeDesigner, RegionPortsEdit};
use crate::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, CreateCloneFeagiRequestMessage, WrittenNumber};
use crate::genome_worker::genome_server::requests::categories::genome::{
    ApplyChangeError, ChangeApplyStatus, ChangeConflictReason, CreateChangesApplyFeagiRequestMessage, CreateChangesApplyFeagiRequestMessageResponse,
};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{BTreeMap, HashMap};

/// Longest ID of a change or of a group
const MAX_CHANGE_ID_BYTES: usize = 128;

/// What a create calls a memory area
const MEMORY_SUB_GROUP: &str = "MEMORY";

/// Why a change doesn't fit this brain
struct Misfit(ChangeConflictReason);

impl Misfit {
    fn new(reason: impl core::fmt::Display) -> Self {
        let mut kept = ChangeConflictReason::new();
        for letter in reason.to_string().chars() {
            if kept.push(letter).is_err() {
                break;
            }
        }
        Self(kept)
    }
}

pub(super) async fn apply_change<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateChangesApplyFeagiRequestMessage,
) -> Result<CreateChangesApplyFeagiRequestMessageResponse, ApplyChangeError> {
    use ApplyChangeError as Error;
    let is_id = |id: &str| !id.trim().is_empty() && id.len() <= MAX_CHANGE_ID_BYTES;
    if !is_id(&request.change_id) || !is_id(&request.group_id) {
        return Err(Error::InvalidId);
    }
    if request.replayable == Some(false) || matches!(request.operation, GenomeChangeOperation::GenomeLoaded { .. }) {
        return Err(Error::NotReplayable);
    }
    if changes.contains(&request.change_id) {
        return Ok(CreateChangesApplyFeagiRequestMessageResponse {
            status: ChangeApplyStatus::AlreadyApplied,
            sequence: None,
        });
    }
    changes.begin_replay(ReplayedChange {
        change_id: request.change_id.clone(),
        group_id: request.group_id.clone(),
        timestamp_ms: request.timestamp_ms,
        agent_id: request.agent_id.as_ref().map(|agent| agent.as_str().to_string()),
        source: request.source.unwrap_or_default(),
    });
    let result = replay(graph, changes, &request.operation, request.after.as_ref()).await;
    let sequence = changes.finish_replay(result.is_ok());
    result.map_err(|misfit| Error::Conflict(misfit.0))?;
    match sequence {
        Some(sequence) => Ok(CreateChangesApplyFeagiRequestMessageResponse {
            status: ChangeApplyStatus::Applied,
            sequence: Some(sequence),
        }),
        None => Err(Error::Conflict(Misfit::new("There is nothing to change").0)),
    }
}

async fn replay<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    operation: &GenomeChangeOperation,
    after: Option<&ChangeSnapshot>,
) -> Result<(), Misfit> {
    use GenomeChangeOperation as Op;
    match operation {
        Op::CreateCorticalAreas { params } => create_areas(graph, changes, params, after).await,
        Op::UpdateCorticalArea { cortical_id, changes: asked } => {
            let id = existing(graph, cortical_id)?;
            cortical_area::change_and_record(graph, changes, None, None, &id, asked)
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::DeleteCorticalArea { cortical_id } => cortical_area::delete_and_record(graph, changes, None, cortical_id)
            .await
            .map(drop)
            .map_err(Misfit::new),
        Op::MoveIoGroups { moves } => {
            let request = CreateMoveGroupsFeagiRequestMessage {
                change_agent_id: None,
                moves: moves.clone(),
                requester_agent_id: None,
            };
            cortical_area::move_groups(graph, changes, &request).map(drop).map_err(Misfit::new)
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
            region_recording::create_and_record(graph, changes, None, &new, Some(ports))
                .map(drop)
                .map_err(Misfit::new)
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
                    let id = find_region(region_id).map_err(Misfit::new)?.to_uuid_string();
                    let held = region_entries(graph)
                        .remove(&id)
                        .ok_or_else(|| Misfit::new("The brain region does not exist"))?;
                    let taken_back = held
                        .port_encoding
                        .into_iter()
                        .filter(|(area, entry)| entry.source == PortEncodingSource::Author && !asked.contains_key(area))
                        .map(|(area, _)| Ok((area_id(&area)?, None)))
                        .collect::<Result<Vec<_>, Misfit>>()?;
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
            region_recording::edit_and_record(graph, changes, None, &edit, Some(ports))
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::DeleteBrainRegion { region_id } => region_recording::delete_with_members_and_record(graph, changes, None, region_id)
            .await
            .map(drop)
            .map_err(Misfit::new),
        Op::DeleteBrainRegionRaiseMembers { region_id } => {
            region_recording::delete_raising_and_record(graph, changes, None, region_id).map_err(Misfit::new)
        }
        Op::ChangeRegionMembership { areas, regions, to_region } => {
            let into = RegionRelocation {
                coordinate_2d: None,
                coordinate_3d: None,
                parent_region_id: Some(to_region.clone()),
            };
            let members = areas.iter().map(|area| area.as_str().to_string()).chain(regions.iter().cloned());
            let relocations = members.map(|member| (member, into.clone())).collect();
            region_recording::relocate_and_record(graph, changes, None, &relocations)
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::CreateMorphology { morphology_id, morphology } => {
            let (morphology_type, morphology_parameters) = rule_request(morphology);
            let request = CreateMorphologyFeagiRequestMessage {
                change_agent_id: None,
                morphology_name: morphology_id.clone(),
                morphology_type,
                morphology_parameters,
            };
            morphology::create_and_record(graph, changes, &request).map(drop).map_err(Misfit::new)
        }
        Op::UpdateMorphology { morphology_id, morphology } => {
            let (morphology_type, morphology_parameters) = rule_request(morphology);
            let request = EditMorphologyFeagiRequestMessage {
                change_agent_id: None,
                morphology_name: morphology_id.clone(),
                morphology_type,
                morphology_parameters,
            };
            morphology::edit_morphology(graph, changes, &request).await.map(drop).map_err(Misfit::new)
        }
        Op::DeleteMorphology { morphology_id } => {
            let request = DeleteMorphologyFeagiRequestMessage {
                change_agent_id: None,
                morphology_name: morphology_id.clone(),
            };
            morphology::delete_and_record(graph, changes, &request).map(drop).map_err(Misfit::new)
        }
        Op::RenameMorphology { old_id, new_id } => {
            let request = EditRenameFeagiRequestMessage {
                change_agent_id: None,
                old_morphology_id: old_id.clone(),
                new_morphology_id: new_id.clone(),
            };
            morphology::rename_and_record(graph, changes, &request).map(drop).map_err(Misfit::new)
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
                    change_agent_id: None,
                    src_cortical_area: *src_area_id,
                    dst_cortical_area: *dst_area_id,
                };
                return cortical_mapping::delete_and_record(graph, changes, &request)
                    .await
                    .map(drop)
                    .map_err(Misfit::new);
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
                    return Err(Misfit::new("The ID of the twin is taken, or the connection has another twin"));
                }
            }
            let request = EditMappingPropertiesFeagiRequestMessage {
                change_agent_id: None,
                src_cortical_area: *src_area_id,
                dst_cortical_area: *dst_area_id,
                mapping_string: mapping_data.clone(),
            };
            cortical_mapping::edit_and_record(graph, changes, &request, twin)
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::CreateModulator {
            modulator_id,
            write,
            driver_cortical_id,
            made_driver,
        } => {
            let driver = CorticalIdentifier::from(*driver_cortical_id);
            if *made_driver && (graph.cortical_areas.contains_key(&driver) || !CSTProcessingModulatorDriver::owns_cortical_identifier(&driver)) {
                return Err(Misfit::new("The ID of the driver is taken, or is not that of a driver"));
            }
            let mut settings = write.clone();
            settings.driver_cortical_id = (!*made_driver).then_some(*driver_cortical_id);
            let request = CreateModulatorFeagiRequestMessage {
                author: Default::default(),
                name: ModulatorName {
                    modulator_id: modulator_id.clone(),
                },
                settings,
            };
            modulator::create_and_record(graph, changes, &request, made_driver.then_some(driver))
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::UpdateModulator { modulator_id, write } => {
            let request = EditModulatorFeagiRequestMessage {
                author: Default::default(),
                name: ModulatorName {
                    modulator_id: modulator_id.clone(),
                },
                settings: write.clone(),
            };
            modulator::change_and_record(graph, changes, &request)
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::RenameModulator { old_id, new_id } => {
            let request = EditModulatorRenameFeagiRequestMessage {
                change_agent_id: None,
                old_modulator_id: old_id.clone(),
                new_modulator_id: new_id.clone(),
            };
            modulator::rename_and_record(graph, changes, &request).map(drop).map_err(Misfit::new)
        }
        Op::DeleteModulator { modulator_id, force } => {
            let request = DeleteModulatorFeagiRequestMessage {
                change_agent_id: None,
                modulator_id: modulator_id.clone(),
                force: Some(*force),
            };
            modulator::delete_and_record(graph, changes, &request)
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        Op::GenomeLoaded { .. } => Err(Misfit::new("A load of a genome can't be replayed")),
        Op::SetSimulationTimestep { timestep_s } => {
            let request = CreateSimulationTimestepFeagiRequestMessage {
                change_agent_id: None,
                simulation_timestep: *timestep_s,
            };
            burst_engine::set_timestep_and_record(graph, changes, &request)
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
    }
}

fn existing<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifierBase64) -> Result<CorticalIdentifier, Misfit> {
    let id = CorticalIdentifier::from(*id);
    graph
        .cortical_areas
        .contains_key(&id)
        .then_some(id)
        .ok_or_else(|| Misfit::new("The cortical area does not exist"))
}

fn area_id(text: &str) -> Result<CorticalIdentifier, Misfit> {
    text.parse::<CorticalIdentifierBase64>()
        .map(CorticalIdentifier::from)
        .map_err(|_| Misfit::new("A port is not a cortical area ID"))
}

fn area_ids(texts: &[String]) -> Result<Vec<CorticalIdentifier>, Misfit> {
    texts.iter().map(|text| area_id(text)).collect()
}

/// The signal types a person stated. Those found from the wiring are found again
fn stated(entries: &BTreeMap<String, PortEncodingEntry>) -> Result<Vec<(CorticalIdentifier, Option<PortSignal>)>, Misfit> {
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
) -> Result<(), Misfit> {
    let Some(first) = params.first() else {
        return Err(Misfit::new("No area is given"));
    };
    if params
        .iter()
        .any(|area| graph.cortical_areas.contains_key(&CorticalIdentifier::from(area.cortical_id)))
    {
        return Err(Misfit::new("The ID of a cortical area is taken"));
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
                return Err(Misfit::new("This is not the create of one area of its kind"));
            }
            let request = CreateCustomCorticalAreaFeagiRequestMessage {
                change_agent_id: None,
                cortical_name: first.name.clone(),
                cortical_dimensions: first.dimensions,
                coordinates_3d: first.position,
                coordinates_2d,
                brain_region_id: first.region_id.clone(),
                cortical_sub_group: made.and_then(|area| area.cortical_sub_group.clone()),
                sub_group_id: is_memory.then(|| MEMORY_SUB_GROUP.to_string()),
                cortical_group: None,
                psp_uniform_distribution: is_uniform,
                neuron_psp_uniform_distribution: None,
            };
            cortical_area::create_custom_cortical_area(graph, changes, &request, Some(id))
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
        AreaOrigin::Clone { source_id } => {
            if params.len() != 1 || !(CSTProcessingInterconnect::owns_cortical_identifier(&id) || CSTProcessingMemory::owns_cortical_identifier(&id))
            {
                return Err(Misfit::new("This is not the copy of one custom or memory area"));
            }
            let request = CreateCloneFeagiRequestMessage {
                change_agent_id: None,
                source_area_id: *source_id,
                new_name: first.name.clone(),
                coordinates_3d: first.position,
                coordinates_2d: first.position_2d,
                parent_region_id: Some(first.region_id.clone()),
                // They are changes of their own
                clone_cortical_mapping: false,
            };
            cortical_area::clone_and_record(graph, changes, &request, Some(id))
                .await
                .map(drop)
                .map_err(Misfit::new)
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
                    return Err(Misfit::new("The areas are not all of one unit"));
                };
                ids.push((*subunit, CorticalIdentifier::from(area.cortical_id)));
                codings.insert(*subunit, WrittenNumber(u32::from(*data_type_config)));
                if let Some(size) = per_device_dimensions {
                    sizes.insert(*subunit, *size);
                }
            }
            let request = CreateCorticalAreaFeagiRequestMessage {
                change_agent_id: None,
                cortical_id: unit_key.clone(),
                cortical_type: first.area_type.clone(),
                device_count: WrittenNumber(*device_count),
                coordinates_3d: *unit_position,
                coordinates_2d,
                cortical_name: unit_name.clone(),
                data_type_configs_by_subunit: codings,
                group_id: Some(*group_id),
                unit_id: None,
                neurons_per_voxel: None,
                per_device_dimensions: None,
                per_device_dimensions_by_subunit: Some(sizes),
                forget_memories: None,
                psp_uniform_distribution: is_uniform,
                neuron_psp_uniform_distribution: None,
            };
            cortical_area::create_unit_areas(graph, changes, &request, Some(&ids))
                .await
                .map(drop)
                .map_err(Misfit::new)
        }
    }
}
