use super::cortical_area::modulators_without_driver;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use super::cortical_mapping::find_cortical_id;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::data::containers::brain_region::BrainRegionContainerUniversalMut;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::data::genomes::designer::{DeleteBrainRegionAndMembersError, DeleteCorticalAreasError, EditBrainRegionError, GenomeDesigner, MemberRelocation, RegionMember};

pub(crate) async fn region_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<RegionRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>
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
                            }))
                        }
                        None => RegionResponses::ReadRegion(Err(ReadRegionFeagiRequestMessageError::RegionNotFound)),
                    }
                }
                RegionRequests::CreateRegion(m) => {
                    RegionResponses::CreateRegion(create_region(graph, &m.region).map(|region| CreateRegionFeagiRequestMessageResponse { region }))
                }
                RegionRequests::CreateClone(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditRegion(m) => {
                    RegionResponses::EditRegion(edit_region(graph, &m.edit).map(|edited| EditRegionFeagiRequestMessageResponse { edited }))
                }
                RegionRequests::EditRelocateMembers(m) => {
                    RegionResponses::EditRelocateMembers(
                        relocate_members(graph, m.relocations.by_id()).map(|relocated| EditRelocateMembersFeagiRequestMessageResponse { relocated }),
                    )
                }
                RegionRequests::EditChangeRegionParent(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditChangeCorticalAreaRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::DeleteRegion(m) => {
                    let result = match find_region(&m.region.region_id) {
                        Err(error) => Err(error),
                        Ok(id) => graph.delete_brain_region(&id).map_err(region_error),
                    }
                    .map_err(of_delete);
                    RegionResponses::DeleteRegion(result.map(|()| DeleteRegionFeagiRequestMessageResponse {
                        deleted: RegionChanged { message: "Brain region deleted".to_string(), region_id: m.region.region_id.clone() },
                    }))
                }
                RegionRequests::DeleteRegionAndMembers(m) => {
                    let result = match find_region(&m.region.region_id) {
                        Err(error) => Err(error),
                        Ok(id) => graph.delete_brain_region_and_members(&id).await.map_err(region_and_members_error),
                    }
                    .map_err(of_delete);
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
    let root_region = &graph.root_brain_region;
    let root_region_entry = RegionMembersEntry {
        title: root_region.0.metadata.name.clone(),
        description: root_region.0.metadata.description.clone(),
        parent_region_id: None,
        coordinate_2d: [0, 0],
        coordinate_3d: [0, 0, 0], // Required even though the container here doesnt have em
        areas: root_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
        regions: root_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect() ,
        inputs: vec![], // TODO
        outputs: vec![],
        designated_inputs: vec![],
        designated_outputs: vec![],
    };

    let mut regions = HashMap::from([(root_region.0.hierarchy.root_id.to_uuid_string(), root_region_entry)]);

    for (id, inner_region) in &graph.inner_brain_regions {
        let positioning = inner_region.0.get_positioning();
        let entry = RegionMembersEntry {
            title: inner_region.0.metadata.name.clone(),
            description: inner_region.0.metadata.description.clone(),
            parent_region_id: Some(inner_region.0.hierarchy.parent_region.to_uuid_string()),
            coordinate_2d: coord_2d_to_array(&positioning.position_2d),
            coordinate_3d: coord_3d_to_array(&positioning.position_3d),
            areas: inner_region.1.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
            regions: inner_region.1.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
            inputs: vec![], // TODO
            outputs: vec![],
            designated_inputs: vec![],
            designated_outputs: vec![],
        };

        regions.insert(id.to_uuid_string(), entry);
    }

    regions
}

/// Text that isn't even a region ID can't be the ID of any region
fn find_region(id: &str) -> Result<BrainRegionID, EditRegionError> {
    BrainRegionID::try_from_uuid_str(id).map_err(|_| EditRegionError::RegionNotFound)
}

fn create_region<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, new: &NewRegion) -> Result<CreatedRegion, EditRegionError> {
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
    graph
        .create_brain_region(id, GenomeObjectMetadata::new(title.to_string(), String::new()), positioning, parent, &members)
        .map_err(region_error)?;
    let (_, context) = &graph.inner_brain_regions[&id];
    Ok(CreatedRegion {
        region_id: id.to_uuid_string(),
        title: title.to_string(),
        parent_region_id: parent.to_uuid_string(),
        coordinate_2d: new.coordinate_2d,
        coordinate_3d: new.coordinate_3d,
        areas: context.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
        regions: context.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
    })
}

/// Changes what was given. A blank title is as if not given, as in the old core
fn edit_region<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, edit: &RegionEdit) -> Result<RegionChanged, EditRegionError> {
    if let Some(key) = edit.others.iter().filter(|(_, value)| !value.is_null()).map(|(key, _)| key.as_str()).min() {
        return Err(EditRegionError::FieldNotSupported(match key {
            "designated_inputs" => UnsupportedRegionField::DesignatedInputs,
            "designated_outputs" => UnsupportedRegionField::DesignatedOutputs,
            "port_encoding" => UnsupportedRegionField::PortEncoding,
            _ => UnsupportedRegionField::Other,
        }));
    }
    let id = find_region(&edit.region_id)?;
    let is_root = graph.is_root_region_id(&id).ok_or(EditRegionError::RegionNotFound)?;
    if is_root && (edit.coordinate_2d.is_some() || edit.coordinate_3d.is_some()) {
        return Err(EditRegionError::RootRegion);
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

/// Moves regions and cortical areas. The connectome isn't involved
fn relocate_members<FIQ: FeagiIndexQuantization>(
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
    graph.relocate_members(&relocations).map_err(region_error)?;
    let mut ids: Vec<&str> = asked.keys().map(String::as_str).collect();
    ids.sort_unstable();
    Ok(MembersRelocated { message: format!("Updated {} objects", ids.len()), region_ids: ids.join(", ") })
}

/// The region something is to go into
fn find_parent<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &str) -> Result<BrainRegionID, EditRegionError> {
    BrainRegionID::try_from_uuid_str(id).ok().filter(|id| graph.contains_brain_region_id(id)).ok_or(EditRegionError::ParentRegionNotFound)
}

fn region_error(error: EditBrainRegionError) -> EditRegionError {
    match error {
        EditBrainRegionError::RegionNotFound(_) => EditRegionError::RegionNotFound,
        EditBrainRegionError::RegionIdTaken(_) => EditRegionError::RegionIdTaken,
        EditBrainRegionError::RootRegion => EditRegionError::RootRegion,
        EditBrainRegionError::CorticalAreaNotFound(_) => EditRegionError::CorticalAreaNotFound,
        EditBrainRegionError::AreaNotAllowed(area, allowed) if allowed.is_inner_allowed() => EditRegionError::AreaNotAllowedInRoot(area.to_base_64()),
        EditBrainRegionError::AreaNotAllowed(area, _) => EditRegionError::AreaOnlyAllowedInRoot(area.to_base_64()),
        EditBrainRegionError::RegionInsideItself(_) => EditRegionError::RegionInsideItself,
    }
}

fn region_and_members_error<FIQ: FeagiIndexQuantization>(error: DeleteBrainRegionAndMembersError<FIQ>) -> EditRegionError {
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
