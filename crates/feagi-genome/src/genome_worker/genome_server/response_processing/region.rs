use crate::genome_worker::genome_server::requests::unread::Unread;
use super::cortical_area::modulators_without_driver;
use super::region_recording::{
    change_area_region_and_record, change_parent_and_record, create_and_record, delete_raising_and_record, delete_with_members_and_record, edit_and_record,
    relocate_and_record,
};
use crate::genome_worker::genome_server::change_log::ChangeLog;
use super::region_ports::{area_texts, board_violations, encoding_entries, ports_edit, EntryForm};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::{BTreeMap, HashMap};
use super::cortical_mapping::find_cortical_id;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::data::containers::brain_region::BrainRegionContainerUniversalMut;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::data::genomes::designer::{DeleteBrainRegionAndMembersError, DeleteCorticalAreasError, EditBrainRegionError, GenomeDesigner, EditRegionPortsError, MemberRelocation, MoveReport, RegionMember, RegionPortsEdit};

pub(crate) async fn region_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<RegionRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
) -> bool {

    responder.try_process_next(
        async | request: RegionRequests | {
           match &request {
                RegionRequests::Nothing => {
                    RegionResponses::Nothing
                }
                RegionRequests::ReadRegionsMembers(_) => {
                    RegionResponses::ReadRegionsMembers(Ok(ReadRegionsMembersFeagiRequestMessageResponse {
                        regions: region_entries(graph),
                    }))
                }
                RegionRequests::ReadRegions(_) => {

                    let mut region_ids: Vec<String> = Vec::with_capacity(graph.inner_brain_regions.len() + 1);
                    region_ids.push(graph.root_brain_region.0.hierarchy.root_id.to_uuid_string());
                    for id in graph.inner_brain_regions.keys() {
                        region_ids.push(id.to_uuid_string());
                    }

                    RegionResponses::ReadRegions(Ok(ReadRegionsFeagiRequestMessageResponse {
                        region_ids,
                    }))
                }
                RegionRequests::ReadRegionTitles(_) => {

                    let root_region = &graph.root_brain_region;
                    let mut titles: HashMap<String, String> = HashMap::with_capacity(graph.inner_brain_regions.len() + 1);
                    titles.insert(root_region.0.hierarchy.root_id.to_uuid_string(), root_region.0.metadata.name.clone());
                    for (id, inner_region) in &graph.inner_brain_regions {
                        titles.insert(id.to_uuid_string(), inner_region.0.metadata.name.clone());
                    }

                    RegionResponses::ReadRegionTitles(Ok(ReadRegionTitlesFeagiRequestMessageResponse {
                        titles,
                    }))
                }
                RegionRequests::ReadRegion(m) => {

                    // Text that isn't even a region ID can't be the ID of any region
                    let Ok(region_id) = BrainRegionID::try_from_uuid_str(&m.region_id) else {
                        return RegionResponses::ReadRegion(Err(ReadRegionFeagiRequestMessageError::RegionNotFound));
                    };

                    let root_region = &graph.root_brain_region;
                    if region_id == root_region.0.hierarchy.root_id {
                        return RegionResponses::ReadRegion(Ok(ReadRegionFeagiRequestMessageResponse {
                            title: root_region.0.metadata.name.clone(),
                            description: root_region.0.metadata.description.clone(),
                            coordinate_2d: [0, 0], // The root region has no positioning
                            coordinate_3d: [0, 0, 0],
                            areas: root_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64().to_string()).collect(),
                            regions: root_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
                            parent_region_id: None,
                            port_encoding: port_encoding_of(graph, &region_id),
                        }));
                    }

                    match graph.inner_brain_regions.get(&region_id) {
                        Some(inner_region) => {
                            let positioning = inner_region.0.get_positioning();
                            RegionResponses::ReadRegion(Ok(ReadRegionFeagiRequestMessageResponse {
                                title: inner_region.0.metadata.name.clone(),
                                description: inner_region.0.metadata.description.clone(),
                                coordinate_2d: coord_2d_to_array(&positioning.position_2d),
                                coordinate_3d: coord_3d_to_array(&positioning.position_3d),
                                areas: inner_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64().to_string()).collect(),
                                regions: inner_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
                                parent_region_id: Some(inner_region.0.hierarchy.parent_region.to_uuid_string()),
                                port_encoding: port_encoding_of(graph, &region_id),
                            }))
                        }
                        None => RegionResponses::ReadRegion(Err(ReadRegionFeagiRequestMessageError::RegionNotFound)),
                    }
                }
                RegionRequests::CreateRegion(m) => {
                    RegionResponses::CreateRegion(create_and_record(graph, changes, m.author.change_agent_id.as_ref(), &m.region, None).map(|region| CreateRegionFeagiRequestMessageResponse { region }))
                }
                RegionRequests::CreateClone(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditRegion(m) => {
                    RegionResponses::EditRegion(edit_and_record(graph, changes, m.author.change_agent_id.as_ref(), &m.edit, None).map(|edited| EditRegionFeagiRequestMessageResponse { edited }))
                }
                RegionRequests::EditRelocateMembers(m) => {
                    RegionResponses::EditRelocateMembers(
                        relocate_and_record(graph, changes, m.author.change_agent_id.as_ref(), m.relocations.by_id()).map(|relocated| EditRelocateMembersFeagiRequestMessageResponse { relocated }),
                    )
                }
                RegionRequests::EditChangeRegionParent(m) => {
                    RegionResponses::EditChangeRegionParent(
                        change_parent_and_record(graph, changes, m.author.change_agent_id.as_ref(), &m.change).map(|moved| EditChangeRegionParentFeagiRequestMessageResponse { moved }),
                    )
                }
                RegionRequests::EditChangeCorticalAreaRegion(m) => {
                    RegionResponses::EditChangeCorticalAreaRegion(
                        change_area_region_and_record(graph, changes, m.author.change_agent_id.as_ref(), &m.change).map(|moved| EditChangeCorticalAreaRegionFeagiRequestMessageResponse { moved }),
                    )
                }
                RegionRequests::DeleteRegion(m) => {
                    let by = m.author.change_agent_id.as_ref();
                    let result = delete_raising_and_record(graph, changes, by, &m.region.region_id).map_err(of_delete);
                    RegionResponses::DeleteRegion(result.map(|()| DeleteRegionFeagiRequestMessageResponse {
                        deleted: RegionChanged { message: "Brain region deleted".to_string(), region_id: m.region.region_id.clone() },
                    }))
                }
                RegionRequests::DeleteRegionAndMembers(m) => {
                    let by = m.author.change_agent_id.as_ref();
                    let result = delete_with_members_and_record(graph, changes, by, &m.region.region_id).await.map_err(of_delete);
                    RegionResponses::DeleteRegionAndMembers(result.map(|without_driver| DeleteRegionAndMembersFeagiRequestMessageResponse {
                        deleted: RegionAndMembersDeleted {
                            message: "Brain region and its members deleted".to_string(),
                            region_id: m.region.region_id.clone(),
                            modulators_without_driver: modulators_without_driver(graph, &without_driver),
                        },
                    }))
                }
            }
        }
    ).await.is_ok()
}

/// A region that a call deletes and isn't there is its own error, as the old core answered it otherwise
fn of_delete(error: EditRegionError) -> EditRegionError {
    match error {
        EditRegionError::RegionNotFound => EditRegionError::NoRegionToDelete,
        other => other,
    }
}

/// Every brain region by its ID, with what it holds
pub(crate) fn region_entries<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> HashMap<String, RegionMembersEntry> {
    // Worked out once, for all regions
    let mut views = graph.region_port_views();
    let mut entry = |id: &BrainRegionID| {
        let view = views.remove(id).unwrap_or_default();
        RegionMembersEntry {
            title: String::new(),
            description: String::new(),
            parent_region_id: None,
            coordinate_2d: [0, 0],
            coordinate_3d: [0, 0, 0],
            areas: Vec::new(),
            regions: Vec::new(),
            inputs: area_texts(&view.inputs),
            outputs: area_texts(&view.outputs),
            designated_inputs: area_texts(&view.designated_inputs),
            designated_outputs: area_texts(&view.designated_outputs),
            port_encoding: encoding_entries(&view),
            classifier_circuit: false,
        }
    };

    let root_region = &graph.root_brain_region;
    let root_id = root_region.0.hierarchy.root_id;
    // The root region has no positioning, but the reply needs it
    let root_region_entry = RegionMembersEntry {
        title: root_region.0.metadata.name.clone(),
        description: root_region.0.metadata.description.clone(),
        areas: root_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
        regions: root_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
        ..entry(&root_id)
    };

    let mut regions = HashMap::from([(root_id.to_uuid_string(), root_region_entry)]);

    for (id, inner_region) in &graph.inner_brain_regions {
        let positioning = inner_region.0.get_positioning();
        let inner_entry = RegionMembersEntry {
            title: inner_region.0.metadata.name.clone(),
            description: inner_region.0.metadata.description.clone(),
            parent_region_id: Some(inner_region.0.hierarchy.parent_region.to_uuid_string()),
            coordinate_2d: coord_2d_to_array(&positioning.position_2d),
            coordinate_3d: coord_3d_to_array(&positioning.position_3d),
            areas: inner_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
            regions: inner_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
            ..entry(id)
        };

        regions.insert(id.to_uuid_string(), inner_entry);
    }

    regions
}

fn port_encoding_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &BrainRegionID) -> BTreeMap<String, PortEncodingEntry> {
    graph.region_port_views().get(id).map(encoding_entries).unwrap_or_default()
}

/// Text that isn't even a region ID can't be the ID of any region
pub(super) fn find_region(id: &str) -> Result<BrainRegionID, EditRegionError> {
    BrainRegionID::try_from_uuid_str(id).map_err(|_| EditRegionError::RegionNotFound)
}

pub(super) fn create_region<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, new: &NewRegion, given: Option<RegionPortsEdit>) -> Result<CreatedRegion, EditRegionError> {
    let title = new.title.trim();
    if title.is_empty() {
        return Err(EditRegionError::BlankTitle);
    }
    let id = match &new.region_id {
        Some(id) => BrainRegionID::try_from_uuid_str(id).map_err(|_| EditRegionError::InvalidRegionId)?,
        None => BrainRegionID::new_now(),
    };
    let parent = match &new.parent_region_id {
        Some(parent) => find_parent(graph, parent)?,
        None => *graph.get_root_brain_region_id(),
    };
    let mut members: Vec<RegionMember> = Vec::with_capacity(new.areas.len() + new.regions.len());
    for area in &new.areas {
        members.push(RegionMember::Area(find_cortical_id(graph, area).ok_or(EditRegionError::CorticalAreaNotFound)?));
    }
    for region in &new.regions {
        members.push(RegionMember::Region(find_region(region)?));
    }
    let positioning = GenomeObjectPositioning { position_2d: position_2d(new.coordinate_2d), position_3d: position_3d(new.coordinate_3d) };
    // Read first, so that a value that can't be read makes nothing
    let ports = match given {
        Some(ports) => ports,
        None => ports_edit(new.designated_inputs.as_ref(), new.designated_outputs.as_ref(), new.port_encoding.as_ref(), EntryForm::Stored)?,
    };
    let report = graph
        .create_brain_region(id, GenomeObjectMetadata::new(title.to_string(), String::new()), positioning, parent, &members, ports)
        .map_err(region_error)?;
    let view = graph.region_port_views().remove(&id).unwrap_or_default();
    let (_, context) = &graph.inner_brain_regions[&id];
    Ok(CreatedRegion {
        notices: report.notices,
        inputs: area_texts(&view.inputs),
        outputs: area_texts(&view.outputs),
        region_id: id.to_uuid_string(),
        title: title.to_string(),
        parent_region_id: parent.to_uuid_string(),
        coordinate_2d: new.coordinate_2d,
        coordinate_3d: new.coordinate_3d,
        areas: context.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
        regions: context.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
    })
}

/// Changes what was given. A blank title is as if not given, as in the old core. All or nothing: only the ports can be refused once
/// the request was read, and they are changed first
pub(super) fn edit_region<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, edit: &RegionEdit, given: Option<RegionPortsEdit>) -> Result<RegionChanged, EditRegionError> {
    if edit.others.0.values().any(|value| *value == Unread::Given) {
        return Err(EditRegionError::FieldNotSupported(UnsupportedRegionField::Other));
    }
    let asks_ports = given.is_some() || edit.designated_inputs.is_some() || edit.designated_outputs.is_some() || edit.port_encoding.is_some();
    let ports = match given {
        Some(ports) => ports,
        None => ports_edit(edit.designated_inputs.as_ref(), edit.designated_outputs.as_ref(), edit.port_encoding.as_ref(), EntryForm::Stated)?,
    };
    let id = find_region(&edit.region_id)?;
    let is_root = graph.is_root_region_id(&id).ok_or(EditRegionError::RegionNotFound)?;
    if is_root && (edit.coordinate_2d.is_some() || edit.coordinate_3d.is_some()) {
        return Err(EditRegionError::RootRegion);
    }
    if asks_ports {
        change_ports(graph, &id, ports)?;
    }
    let metadata = match graph.inner_brain_regions.get_mut(&id) {
        Some((region, _)) => {
            let positioning = region.get_positioning_mut();
            if let Some(position) = edit.coordinate_2d {
                positioning.position_2d = position_2d(position);
            }
            if let Some(position) = edit.coordinate_3d {
                positioning.position_3d = position_3d(position);
            }
            region.get_metadata_mut()
        }
        None => graph.root_brain_region.0.get_metadata_mut(),
    };
    if let Some(title) = edit.title.as_deref().map(str::trim).filter(|title| !title.is_empty()) {
        metadata.name = title.to_string();
    }
    if let Some(description) = &edit.description {
        metadata.description = description.clone();
    }
    Ok(RegionChanged { message: "Brain region updated".to_string(), region_id: edit.region_id.clone() })
}

fn change_ports<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, id: &BrainRegionID, ports: RegionPortsEdit) -> Result<(), EditRegionError> {
    graph.edit_region_ports(id, ports).map_err(|error| match error {
        EditRegionPortsError::RegionNotFound(_) => EditRegionError::RegionNotFound,
        EditRegionPortsError::NotAPort(words) | EditRegionPortsError::ExportedPort(words) | EditRegionPortsError::NotDesignated(words) => {
            EditRegionError::PortRefused(words)
        }
        EditRegionPortsError::BoardRule(refused) => EditRegionError::BoardRule(refused.0),
    })
}

/// The first of the names of a field that is given, as the old interface read them. A blank one is as if not given
fn first_given(names: &[&Option<String>], field: RequiredRegionField) -> Result<String, EditRegionError> {
    let given = names.iter().find_map(|name| name.as_deref()).map(str::trim).filter(|value| !value.is_empty());
    given.map(str::to_string).ok_or(EditRegionError::FieldRequired(field))
}

pub(super) fn change_region_parent<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, change: &RegionParentChange) -> Result<MembershipChanged, EditRegionError> {
    let region = first_given(&[&change.region_id, &change.id], RequiredRegionField::RegionId)?;
    let parent = first_given(
        &[&change.parent_region_id, &change.new_parent_region_id, &change.new_parent_id],
        RequiredRegionField::ParentRegionId,
    )?;
    let region = find_region(&region)?;
    if !graph.contains_brain_region_id(&region) {
        return Err(EditRegionError::RegionNotFound);
    }
    let parent = find_parent(graph, &parent)?;
    move_member(graph, RegionMember::Region(region), parent, "Region parent changed")
}

pub(super) fn change_area_region<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, change: &AreaRegionChange) -> Result<MembershipChanged, EditRegionError> {
    let area = first_given(&[&change.cortical_area_id, &change.cortical_id, &change.area_id, &change.id], RequiredRegionField::CorticalAreaId)?;
    let region = first_given(&[&change.region_id, &change.new_region_id, &change.parent_region_id], RequiredRegionField::RegionId)?;
    let region = find_region(&region)?;
    if !graph.contains_brain_region_id(&region) {
        return Err(EditRegionError::RegionNotFound);
    }
    let area = area.parse::<CorticalIdentifierBase64>().ok().and_then(|id| find_cortical_id(graph, &id));
    move_member(graph, RegionMember::Area(area.ok_or(EditRegionError::CorticalAreaNotFound)?), region, "Cortical area moved")
}

fn move_member<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    member: RegionMember,
    to: BrainRegionID,
    message: &str,
) -> Result<MembershipChanged, EditRegionError> {
    let relocation = MemberRelocation { parent: Some(to), position_2d: None, position_3d: None };
    let report = graph.relocate_members(&HashMap::from([(member, relocation)])).map_err(region_error)?;
    Ok(MembershipChanged { message: message.to_string(), violations: board_violations(&report.violations), notices: report.notices })
}

/// Moves regions and cortical areas. The connectome isn't involved
pub(super) fn relocate_members<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    asked: &HashMap<String, RegionRelocation>,
) -> Result<MembersRelocated, EditRegionError> {
    if asked.is_empty() {
        return Err(EditRegionError::EmptyRequest);
    }
    let mut relocations: HashMap<RegionMember, MemberRelocation> = HashMap::with_capacity(asked.len());
    for (id, relocation) in asked {
        let member = match BrainRegionID::try_from_uuid_str(id) {
            Ok(region) if graph.contains_brain_region_id(&region) => RegionMember::Region(region),
            _ => {
                let area = id.parse::<CorticalIdentifierBase64>().ok().and_then(|id| find_cortical_id(graph, &id));
                RegionMember::Area(area.ok_or(EditRegionError::MemberNotFound)?)
            }
        };
        if relocation.parent_region_id.is_none() && relocation.coordinate_2d.is_none() && relocation.coordinate_3d.is_none() {
            return Err(EditRegionError::NothingToChange);
        }
        let parent = match &relocation.parent_region_id {
            Some(parent) => Some(find_parent(graph, parent)?),
            None => None,
        };
        let position_2d = relocation.coordinate_2d.map(position_2d);
        let position_3d = relocation.coordinate_3d.map(position_3d);
        relocations.insert(member, MemberRelocation { parent, position_2d, position_3d });
    }
    let moves = relocations.values().any(|relocation| relocation.parent.is_some());
    let report = graph.relocate_members(&relocations).map_err(region_error)?;
    // A request that only places things says nothing about ports
    let report = if moves { report } else { MoveReport::default() };
    let mut ids: Vec<&str> = asked.keys().map(String::as_str).collect();
    ids.sort_unstable();
    Ok(MembersRelocated {
        message: format!("Updated {} objects", ids.len()),
        region_ids: ids.join(", "),
        violations: board_violations(&report.violations),
        notices: report.notices,
    })
}

/// The region something is to go into
fn find_parent<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &str) -> Result<BrainRegionID, EditRegionError> {
    BrainRegionID::try_from_uuid_str(id).ok().filter(|id| graph.contains_brain_region_id(id)).ok_or(EditRegionError::ParentRegionNotFound)
}

pub(super) fn region_error(error: EditBrainRegionError) -> EditRegionError {
    match error {
        EditBrainRegionError::RegionNotFound(_) => EditRegionError::RegionNotFound,
        EditBrainRegionError::RegionIdTaken(_) => EditRegionError::RegionIdTaken,
        EditBrainRegionError::RootRegion => EditRegionError::RootRegion,
        EditBrainRegionError::CorticalAreaNotFound(_) => EditRegionError::CorticalAreaNotFound,
        EditBrainRegionError::AreaNotAllowed(area, allowed) if allowed.is_inner_allowed() => EditRegionError::AreaNotAllowedInRoot(area.to_base_64()),
        EditBrainRegionError::AreaNotAllowed(area, _) => EditRegionError::AreaOnlyAllowedInRoot(area.to_base_64()),
        EditBrainRegionError::RegionInsideItself(_) => EditRegionError::RegionInsideItself,
        EditBrainRegionError::BoardRule(refused) => EditRegionError::BoardRule(refused.0),
    }
}

pub(super) fn region_and_members_error<FIQ: FeagiIndexQuantization>(error: DeleteBrainRegionAndMembersError<FIQ>) -> EditRegionError {
    match error {
        DeleteBrainRegionAndMembersError::Region(error) => region_error(error),
        DeleteBrainRegionAndMembersError::Areas(error) => match error {
            DeleteCorticalAreasError::EmptyList | DeleteCorticalAreasError::CorticalAreaNotFound(_) => EditRegionError::CorticalAreaNotFound,
            DeleteCorticalAreasError::CoreAreaNotDeletable(area) => EditRegionError::AreaOnlyAllowedInRoot(area.to_base_64()),
            DeleteCorticalAreasError::TwinBelongsToMemory(_) => EditRegionError::TwinBelongsToMemory,
            DeleteCorticalAreasError::ModulatorUsedElsewhere { area, users } => EditRegionError::ModulatorUsedOutside { area: area.to_base_64(), users: users as u32 },
            // Only asked of areas that are deleted by themselves
            DeleteCorticalAreasError::AreaBelongsToModulator { area, .. } => EditRegionError::ModulatorUsedOutside { area: area.to_base_64(), users: 0 },
            DeleteCorticalAreasError::AreaUsedByAgent(_) => EditRegionError::AreaUsedByAgent,
            DeleteCorticalAreasError::EngineRefusedRemoval(_) => EditRegionError::EngineRefusedRemoval,
            DeleteCorticalAreasError::EngineDamaged => EditRegionError::EngineDamaged,
            DeleteCorticalAreasError::Connectome(_) => EditRegionError::ConnectomeEditFailed,
        },
    }
}

fn position_2d([x, y]: [i32; 2]) -> GenomeObjectCoordinate2D {
    GenomeObjectCoordinate2D::new_from_array([i64::from(x), i64::from(y)])
}

fn position_3d([x, y, z]: [i32; 3]) -> GenomeObjectCoordinate3D {
    GenomeObjectCoordinate3D::new_from_array([i64::from(x), i64::from(y), i64::from(z)])
}

fn coord_2d_to_array(coord: &GenomeObjectCoordinate2D) -> [i32; 2] {
    let slice = coord.as_slice();
    [slice[0] as i32, slice[1] as i32]
}

fn coord_3d_to_array(coord: &GenomeObjectCoordinate3D) -> [i32; 3] {
    let slice = coord.as_slice();
    [slice[0] as i32, slice[1] as i32, slice[2] as i32]
}
