//! Records the edits of brain regions

use super::cortical_area::cortical_area_info;
use super::cortical_mapping::find_cortical_id;
use super::recording::AreasToDelete;
use super::region::{
    change_area_region, change_region_parent, create_region, edit_region, find_region, region_and_members_error, region_entries, region_error,
    relocate_members,
};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::basis::modulator::ModulatorID;
use crate::genome_worker::genome_server::change_log::{ChangeLog, ChangeSnapshot, CreatedRegionParams, GenomeChangeOperation, RegionProperties};
use crate::data::genomes::designer::{GenomeDesigner, RegionPortsEdit};
use crate::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaChanges, CorticalPosition3d};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::genome_worker::genome_server::requests::change_author::ChangeAuthorId;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

/// The region of an ID as reading it gives it, with its ID as it is written
fn region_entry<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &str) -> Option<(String, RegionMembersEntry)> {
    let id = find_region(id).ok()?.to_uuid_string();
    region_entries(graph).remove(&id).map(|entry| (id, entry))
}

pub(super) fn create_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    new: &NewRegion,
    ports: Option<RegionPortsEdit>,
) -> Result<CreatedRegion, EditRegionError> {
    let created = create_region(graph, new, ports)?;
    let Some((region_id, entry)) = region_entry(graph, &created.region_id) else {
        return Ok(created);
    };
    let params = CreatedRegionParams {
        region_id,
        name: entry.title.clone(),
        region_type: new.region_type,
        parent_id: entry.parent_region_id.clone(),
        coordinate_2d: entry.coordinate_2d,
        coordinate_3d: entry.coordinate_3d,
        areas: entry.areas.clone(),
        regions: entry.regions.clone(),
        designated_inputs: entry.designated_inputs.clone(),
        designated_outputs: entry.designated_outputs.clone(),
        port_encoding: entry.port_encoding.clone(),
    };
    changes.record(
        by,
        None,
        GenomeChangeOperation::CreateBrainRegion { params },
        None,
        Some(ChangeSnapshot::Region(entry)),
    );
    Ok(created)
}

pub(super) fn edit_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    edit: &RegionEdit,
    ports: Option<RegionPortsEdit>,
) -> Result<RegionChanged, EditRegionError> {
    let before = region_entry(graph, &edit.region_id);
    let asked = match &ports {
        Some(ports) => (ports.inputs.is_some(), ports.outputs.is_some(), !ports.signals.is_empty()),
        None => (
            edit.designated_inputs.is_some(),
            edit.designated_outputs.is_some(),
            edit.port_encoding.is_some(),
        ),
    };
    let changed = edit_region(graph, edit, ports)?;
    let Some((region_id, before)) = before else { return Ok(changed) };
    let Some((_, after)) = region_entry(graph, &region_id) else {
        return Ok(changed);
    };
    // Ports are recorded as they are after the edit
    let properties = RegionProperties {
        title: edit.title.as_deref().map(str::trim).filter(|title| !title.is_empty()).map(str::to_string),
        description: edit.description.clone(),
        coordinate_2d: edit.coordinate_2d,
        coordinate_3d: edit.coordinate_3d,
        designated_inputs: asked.0.then(|| after.designated_inputs.clone()),
        designated_outputs: asked.1.then(|| after.designated_outputs.clone()),
        port_encoding: asked.2.then(|| after.port_encoding.clone()),
    };
    // An edit that asks for no change makes no entry
    let asks_nothing = properties.title.is_none()
        && properties.description.is_none()
        && properties.coordinate_2d.is_none()
        && properties.coordinate_3d.is_none()
        && properties.designated_inputs.is_none()
        && properties.designated_outputs.is_none()
        && properties.port_encoding.is_none();
    if !asks_nothing {
        let operation = GenomeChangeOperation::UpdateBrainRegion { region_id, properties };
        changes.record(
            by,
            None,
            operation,
            Some(ChangeSnapshot::Region(before)),
            Some(ChangeSnapshot::Region(after)),
        );
    }
    Ok(changed)
}

/// Deletes a region, raising what is in it, and records that
pub(super) fn delete_raising_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    region_id: &str,
) -> Result<(), EditRegionError> {
    let before = region_entry(graph, region_id);
    graph.delete_brain_region(&find_region(region_id)?).map_err(region_error)?;
    if let Some((region_id, before)) = before {
        let operation = GenomeChangeOperation::DeleteBrainRegionRaiseMembers { region_id };
        changes.record(by, None, operation, Some(ChangeSnapshot::Region(before)), None);
    }
    Ok(())
}

/// The areas of a region and of the regions inside it
fn areas_inside<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: BrainRegionID) -> Vec<CorticalIdentifier> {
    let entries = region_entries(graph);
    let mut regions = vec![id.to_uuid_string()];
    let mut areas = Vec::new();
    while let Some(entry) = regions.pop().and_then(|region| entries.get(&region)) {
        areas.extend(entry.areas.iter().map(|area| CorticalIdentifier::from(*area)));
        regions.extend(entry.regions.iter().cloned());
    }
    areas
}

/// Deletes a region with all that is in it, and records what went
pub(super) async fn delete_with_members_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    region_id: &str,
) -> Result<Vec<ModulatorID>, EditRegionError> {
    let id = find_region(region_id)?;
    let before = region_entry(graph, region_id);
    let areas = AreasToDelete::read(graph, areas_inside(graph, id));
    let result = graph.delete_brain_region_and_members(&id).await.map_err(region_and_members_error);
    match before {
        // The region is gone, and with it all that was in it
        Some((region_id, before)) if region_entry(graph, &region_id).is_none() => {
            let operation = GenomeChangeOperation::DeleteBrainRegion { region_id };
            changes.record(by, None, operation, Some(ChangeSnapshot::Region(before)), None);
        }
        // It failed half way, after some areas
        _ => areas.record_gone(graph, changes, by),
    }
    result
}

/// Records one entry for each region that got other members since `before`
fn record_membership<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    group_id: Option<&str>,
    before: &HashMap<String, RegionMembersEntry>,
) {
    let mut after: Vec<(String, RegionMembersEntry)> = region_entries(graph).into_iter().collect();
    after.sort_by(|a, b| a.0.cmp(&b.0));
    for (to_region, entry) in after {
        let old = before.get(&to_region);
        let areas: Vec<CorticalIdentifierBase64> = entry
            .areas
            .into_iter()
            .filter(|area| !old.is_some_and(|old| old.areas.contains(area)))
            .collect();
        let regions: Vec<String> = entry
            .regions
            .into_iter()
            .filter(|region| !old.is_some_and(|old| old.regions.contains(region)))
            .collect();
        if !areas.is_empty() || !regions.is_empty() {
            let operation = GenomeChangeOperation::ChangeRegionMembership { areas, regions, to_region };
            changes.record(by, group_id, operation, None, None);
        }
    }
}

pub(super) fn change_parent_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    change: &RegionParentChange,
) -> Result<MembershipChanged, EditRegionError> {
    let before = region_entries(graph);
    let moved = change_region_parent(graph, change)?;
    record_membership(graph, changes, by, None, &before);
    Ok(moved)
}

pub(super) fn change_area_region_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    change: &AreaRegionChange,
) -> Result<MembershipChanged, EditRegionError> {
    let before = region_entries(graph);
    let moved = change_area_region(graph, change)?;
    record_membership(graph, changes, by, None, &before);
    Ok(moved)
}

/// Recorded as one entry for each region that things went into, and one for each thing that got another position
pub(super) fn relocate_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    by: Option<&ChangeAuthorId>,
    asked: &HashMap<String, RegionRelocation>,
) -> Result<MembersRelocated, EditRegionError> {
    let before = region_entries(graph);
    let mut ids: Vec<&String> = asked
        .keys()
        .filter(|id| asked[*id].coordinate_2d.is_some() || asked[*id].coordinate_3d.is_some())
        .collect();
    ids.sort_unstable();
    let area_of = |graph: &GenomeDesigner<FIQ>, id: &str| {
        let id = id.parse::<CorticalIdentifierBase64>().ok().and_then(|id| find_cortical_id(graph, &id))?;
        cortical_area_info(graph, &id)
    };
    let areas_before: HashMap<&String, _> = ids.iter().filter_map(|id| Some((*id, area_of(graph, id)?))).collect();
    let moved = relocate_members(graph, asked)?;
    let group = ChangeLog::new_group();
    record_membership(graph, changes, by, Some(&group), &before);
    for id in ids {
        let relocation = &asked[id];
        if let Some((region_id, after)) = region_entry(graph, id) {
            let was = before.get(&region_id).cloned().map(ChangeSnapshot::Region);
            let properties = RegionProperties {
                coordinate_2d: relocation.coordinate_2d,
                coordinate_3d: relocation.coordinate_3d,
                ..RegionProperties::default()
            };
            let operation = GenomeChangeOperation::UpdateBrainRegion { region_id, properties };
            changes.record(by, Some(&group), operation, was, Some(ChangeSnapshot::Region(after)));
        } else if let Some(after) = area_of(graph, id) {
            let placed = CorticalAreaChanges {
                coordinates_3d: relocation.coordinate_3d.map(CorticalPosition3d::Array),
                coordinates_2d: relocation.coordinate_2d.map(|position| position.map(Some)),
                ..CorticalAreaChanges::default()
            };
            let operation = GenomeChangeOperation::UpdateCorticalArea {
                cortical_id: after.cortical_id,
                changes: placed,
            };
            let was = areas_before.get(id).cloned().map(ChangeSnapshot::Area);
            changes.record(by, Some(&group), operation, was, Some(ChangeSnapshot::Area(after)));
        }
    }
    Ok(moved)
}
