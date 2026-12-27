//! Reads what a change needs before and after an edit of areas or mappings, and records it

use super::cortical_area::cortical_area_info;
use super::cortical_mapping::rules_between;
use super::learned_rule::learned_pairs;
use super::memory_rule::memory_input_pairs;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, MoveGroupsError};
use crate::feagi_genome::genome_worker::genome_server::change_log::{
    AreaOrigin, AreaWithIncoming, ChangeLog, ChangeSnapshot, CreatedAreaParams, GenomeChangeID, GenomeChangeOperation,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, GroupMove};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::MappingRule;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{BTreeMap, HashSet};

pub(super) fn area_ids<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> HashSet<CorticalIdentifier> {
    graph.cortical_areas.keys().copied().collect()
}

/// The areas that weren't there `before`, in a fixed order. Also those a call that failed half way left behind
pub(super) fn new_areas<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, before: &HashSet<CorticalIdentifier>) -> Vec<CorticalAreaInfo> {
    let made = graph.cortical_areas.keys().filter(|id| !before.contains(id));
    let mut areas: Vec<CorticalAreaInfo> = made.filter_map(|id| cortical_area_info(graph, id)).collect();
    areas.sort_by(|a, b| a.cortical_id.as_str().cmp(b.cortical_id.as_str()));
    areas
}

fn areas_by_id<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    ids: impl Iterator<Item = CorticalIdentifier>,
) -> BTreeMap<String, CorticalAreaInfo> {
    ids.filter_map(|id| Some((id.to_base_64().as_str().to_string(), cortical_area_info(graph, &id)?)))
        .collect()
}

/// Records the areas made by one request, if there are any
pub(super) fn record_created_areas(
    changes: &mut ChangeLog,
    group_id: Option<GenomeChangeID>,
    areas: Vec<(CorticalAreaInfo, AreaOrigin)>,
) {
    if areas.is_empty() {
        return;
    }
    let params = areas
        .iter()
        .map(|(info, made_as)| CreatedAreaParams {
            cortical_id: info.cortical_id,
            name: info.cortical_name.clone(),
            dimensions: info.cortical_dimensions,
            position: info.coordinates_3d,
            position_2d: info.coordinates_2d,
            region_id: info.parent_region_id.clone(),
            made_as: made_as.clone(),
        })
        .collect();
    let areas: Vec<CorticalAreaInfo> = areas.into_iter().map(|(info, _)| info).collect();
    let after = match <[CorticalAreaInfo; 1]>::try_from(areas) {
        Ok([area]) => ChangeSnapshot::Area(area),
        Err(areas) => ChangeSnapshot::Areas(areas.into_iter().map(|info| (info.cortical_id.as_str().to_string(), info)).collect()),
    };
    changes.record_in(group_id, GenomeChangeOperation::CreateCorticalAreas { params }, None, Some(after));
}

/// Moves areas to other groups and records those that changed
pub(super) fn move_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    group_id: Option<GenomeChangeID>,
    moves: &[(CorticalIdentifier, u16)],
) -> Result<Vec<CorticalIdentifier>, MoveGroupsError> {
    let before = areas_by_id(graph, moves.iter().map(|(id, _)| *id));
    let changed = graph.move_unit_areas_to_groups(moves)?;
    if !changed.is_empty() {
        let moved = moves.iter().filter(|(id, _)| changed.contains(id));
        let moved = moved
            .map(|&(id, group_id)| GroupMove {
                cortical_id: id.to_base_64(),
                group_id,
            })
            .collect();
        let after = areas_by_id(graph, moves.iter().map(|(id, _)| *id));
        let operation = GenomeChangeOperation::MoveIoGroups { moves: moved };
        changes.record_in(
            group_id,
            operation,
            Some(ChangeSnapshot::Areas(before)),
            Some(ChangeSnapshot::Areas(after)),
        );
    }
    Ok(changed)
}

/// The rules from one area to another as they are now
pub(super) fn rules_now<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
) -> Vec<MappingRule> {
    rules_between(graph, source, destination).unwrap_or_default()
}

/// The pairs of areas with a mapping into a wanted destination, in a fixed order
pub(super) fn mapping_pairs<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    wanted: impl Fn(&CorticalIdentifier) -> bool,
) -> Vec<(CorticalIdentifier, CorticalIdentifier)> {
    let voxel = graph.get_mappings_voxel_to_voxel().keys().map(|id| (id.source, id.destination));
    let all = voxel.chain(memory_input_pairs(graph)).chain(learned_pairs(graph));
    let mut pairs: Vec<_> = all.filter(|(_, destination)| wanted(destination)).collect();
    pairs.sort_by_cached_key(|(source, destination)| (source.to_base_64().as_str().to_string(), destination.to_base_64().as_str().to_string()));
    pairs.dedup();
    pairs
}

/// Records what the mapping of a pair is now, unless there was none and there is none
pub(super) fn record_mapping<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    group_id: Option<GenomeChangeID>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    before: Vec<MappingRule>,
) {
    let after = rules_now(graph, source, destination);
    if before.is_empty() && after.is_empty() {
        return;
    }
    let input = graph
        .memory_inputs
        .get(&CorticalMappingMemoryInputIdentifier { source, memory: destination });
    let operation = GenomeChangeOperation::UpdateCorticalMapping {
        src_area_id: source.to_base_64(),
        dst_area_id: destination.to_base_64(),
        mapping_data: after.clone(),
        twin_cortical_id: input.and_then(|input| input.twin).map(|twin| twin.to_base_64()),
    };
    let snapshot = |rules: Vec<MappingRule>| (!rules.is_empty()).then_some(ChangeSnapshot::Rules(rules));
    changes.record_in(group_id, operation, snapshot(before), snapshot(after));
}

/// The areas about to be deleted, as they are with the mappings into them
pub(super) struct AreasToDelete(Vec<(CorticalIdentifier, AreaWithIncoming)>);

impl AreasToDelete {
    pub fn read<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, ids: impl IntoIterator<Item = CorticalIdentifier>) -> Self {
        let ids: Vec<CorticalIdentifier> = ids.into_iter().collect();
        let pairs = mapping_pairs(graph, |destination| ids.contains(destination));
        // A twin goes with its source or memory area, so it is not an edit of its own if one of those is asked for as well
        let goes_along = |id: &CorticalIdentifier| {
            let mut inputs = graph.memory_inputs.iter();
            inputs.any(|(input, made)| made.twin == Some(*id) && (ids.contains(&input.source) || ids.contains(&input.memory)))
        };
        let mut areas: Vec<(CorticalIdentifier, AreaWithIncoming)> = Vec::new();
        for &id in ids.iter().filter(|id| !goes_along(id)) {
            if areas.iter().any(|(known, _)| *known == id) {
                continue;
            }
            let Some(area) = cortical_area_info(graph, &id) else { continue };
            let incoming_mappings = pairs
                .iter()
                .filter(|(_, destination)| *destination == id)
                .map(|&(source, destination)| (source.to_base_64().as_str().to_string(), rules_now(graph, source, destination)))
                .collect();
            areas.push((id, AreaWithIncoming { area, incoming_mappings }));
        }
        Self(areas)
    }

    /// Records those of them that are gone, one entry each, also if only some went
    pub fn record_gone<FIQ: FeagiIndexQuantization>(self, graph: &GenomeDesigner<FIQ>, changes: &mut ChangeLog) {
        let group = (self.0.len() > 1).then(ChangeLog::new_group);
        for (id, area) in self.0 {
            if graph.cortical_areas.contains_key(&id) {
                continue;
            }
            let operation = GenomeChangeOperation::DeleteCorticalArea {
                cortical_id: id.to_base_64(),
            };
            changes.record_in(group, operation, Some(ChangeSnapshot::AreaWithIncoming(area)), None);
        }
    }
}
