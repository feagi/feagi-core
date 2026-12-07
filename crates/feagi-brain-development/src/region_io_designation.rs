// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Declared brain-region IO interface (`designated_inputs` / `designated_outputs`) and the board rule.

Every region is a board: its ports are the areas directly on it, plus ports exported by a direct
child. A mapping crosses a board edge only from an output port to an input port, at every edge
between the source, the lowest common ancestor and the destination ([`crossing_violations_with`]).
Edits are refused only when they add violations; loading never fails on them.
`inputs`/`outputs` in `ConnectomeManager::recompute_brain_region_io_registry` are observed
traffic only.
*/

use crate::connectome_manager::ConnectomeManager;
use crate::types::{BduError, BduResult};
use feagi_structures::genomic::brain_regions::{PortEncoding, PortEncodingSource};
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::BrainRegion;
use std::collections::{HashMap, HashSet};

/// Genome / API property: cortical areas (base64) intended as region inputs (integration contract).
pub const DESIGNATED_INPUTS_KEY: &str = "designated_inputs";
/// Genome / API property: cortical areas (base64) intended as region outputs.
pub const DESIGNATED_OUTPUTS_KEY: &str = "designated_outputs";

/// Parse a JSON array of base64 cortical ID strings from a region property.
pub fn parse_designated_id_list(value: Option<&serde_json::Value>) -> BduResult<Vec<CorticalID>> {
    let Some(v) = value else {
        return Ok(Vec::new());
    };
    let arr = v.as_array().ok_or_else(|| {
        BduError::InvalidArea(
            "designated_inputs/designated_outputs must be JSON arrays of cortical id strings"
                .to_string(),
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            BduError::InvalidArea(
                "designated_inputs/designated_outputs entries must be strings (base64 cortical ids)"
                    .to_string(),
            )
        })?;
        let id = CorticalID::try_from_base_64(s).map_err(|e| {
            BduError::InvalidArea(format!("Invalid cortical id in designated list: {e}"))
        })?;
        out.push(id);
    }
    Ok(out)
}

fn region_designated_lists(region: &BrainRegion) -> BduResult<(Vec<CorticalID>, Vec<CorticalID>)> {
    let inputs = parse_designated_id_list(region.properties.get(DESIGNATED_INPUTS_KEY))?;
    let outputs = parse_designated_id_list(region.properties.get(DESIGNATED_OUTPUTS_KEY))?;
    Ok((inputs, outputs))
}

/// True if `area` appears in the region's `designated_inputs` list.
pub fn area_is_designated_input(region: &BrainRegion, area: &CorticalID) -> BduResult<bool> {
    let (inputs, _) = region_designated_lists(region)?;
    Ok(inputs.iter().any(|a| a == area))
}

/// True if `area` appears in the region's `designated_outputs` list.
pub fn area_is_designated_output(region: &BrainRegion, area: &CorticalID) -> BduResult<bool> {
    let (_, outputs) = region_designated_lists(region)?;
    Ok(outputs.iter().any(|a| a == area))
}

/// Merge current region properties with an incoming PATCH for designated lists only.
pub fn merged_designated_lists(
    region: &BrainRegion,
    patch: &std::collections::HashMap<String, serde_json::Value>,
) -> BduResult<(Vec<CorticalID>, Vec<CorticalID>)> {
    let mut inputs = parse_designated_id_list(region.properties.get(DESIGNATED_INPUTS_KEY))?;
    let mut outputs = parse_designated_id_list(region.properties.get(DESIGNATED_OUTPUTS_KEY))?;

    if let Some(v) = patch.get(DESIGNATED_INPUTS_KEY) {
        inputs = parse_designated_id_list(Some(v))?;
    }
    if let Some(v) = patch.get(DESIGNATED_OUTPUTS_KEY) {
        outputs = parse_designated_id_list(Some(v))?;
    }

    Ok((inputs, outputs))
}

/// One author change to a designated port's encoding: `Some` sets an author entry, `None` clears it.
pub type PortEncodingChange = (CorticalID, Option<PortEncoding>);

/// Parse the `port_encoding` part of a region PATCH into author changes.
///
/// The PATCH value is a delta, not the whole map: `{ "<area id, base64>": <entry> | null }`.
/// An object entry (`kind`, `signed`, `frame`, `positioning`; absent means null) sets an author
/// entry; `null` clears the area's author entry. Returns an empty list when the PATCH has no
/// `port_encoding`.
pub fn parse_port_encoding_patch(
    patch: &std::collections::HashMap<String, serde_json::Value>,
) -> BduResult<Vec<PortEncodingChange>> {
    let Some(value) = patch.get(feagi_structures::genomic::brain_regions::PORT_ENCODING_KEY) else {
        return Ok(Vec::new());
    };
    let object = value.as_object().ok_or_else(|| {
        BduError::InvalidArea(
            "port_encoding must be a JSON object keyed by designated area id".to_string(),
        )
    })?;
    let mut changes = Vec::with_capacity(object.len());
    for (area_id, entry) in object {
        let id = CorticalID::try_from_base_64(area_id).map_err(|e| {
            BduError::InvalidArea(format!(
                "port_encoding key '{area_id}' is not a base64 cortical id: {e}"
            ))
        })?;
        let parsed = if entry.is_null() {
            None
        } else {
            Some(PortEncoding::from_author_value(entry).map_err(|e| {
                BduError::InvalidArea(format!("port_encoding entry for {area_id}: {e}"))
            })?)
        };
        changes.push((id, parsed));
    }
    Ok(changes)
}

/// Parse stored-form `port_encoding` entries (each with a `source`) keyed by base64 area id.
pub fn parse_stored_port_encoding(
    entries: &serde_json::Map<String, serde_json::Value>,
) -> BduResult<std::collections::BTreeMap<String, PortEncoding>> {
    feagi_structures::genomic::brain_regions::parse_port_encoding(&serde_json::Value::Object(
        entries.clone(),
    ))
    .map_err(|e| BduError::InvalidArea(format!("Invalid port_encoding: {e}")))
}

/// Friendly name of a cortical area for messages; falls back to the id when no name is known.
pub fn area_label(manager: &ConnectomeManager, id: &CorticalID) -> String {
    manager
        .get_cortical_area(id)
        .map(|a| a.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.as_base_64())
}

/// Friendly name of a brain region for messages; falls back to the region id.
fn region_label(region: &BrainRegion) -> String {
    if region.name.is_empty() {
        region.region_id.to_string()
    } else {
        region.name.clone()
    }
}

/// A set (not a clear) must name a port that is designated after the same PATCH.
pub fn validate_port_encoding_changes(
    manager: &ConnectomeManager,
    region: &BrainRegion,
    changes: &[PortEncodingChange],
    merged_inputs: &[CorticalID],
    merged_outputs: &[CorticalID],
) -> BduResult<()> {
    for (id, entry) in changes {
        if entry.is_some()
            && !region.contains_area(id)
            && merged_inputs.iter().chain(merged_outputs).any(|d| d == id)
        {
            return Err(BduError::RegionIoPolicyViolation(format!(
                "Cannot set port_encoding for area {}: it is an exported port of brain region {}; set it on the child region that owns it",
                area_label(manager, id),
                region_label(region)
            )));
        }
        if entry.is_some() && !merged_inputs.iter().chain(merged_outputs).any(|d| d == id) {
            return Err(BduError::RegionIoPolicyViolation(format!(
                "Cannot set port_encoding for area {}: it is not a designated input or output of brain region {}",
                area_label(manager, id),
                region_label(region)
            )));
        }
    }
    Ok(())
}

/// Apply author changes to the region's stored `port_encoding`: a set stores an `author` entry,
/// a clear removes the entry only when its source is `author` (wiring entries are not the author's).
pub fn apply_port_encoding_changes(
    region: &mut BrainRegion,
    changes: &[PortEncodingChange],
) -> BduResult<()> {
    let mut entries = feagi_structures::genomic::brain_regions::region_port_encoding(region)
        .map_err(|e| BduError::InvalidArea(format!("Stored port_encoding is invalid: {e}")))?;
    for (id, entry) in changes {
        let key = id.as_base_64();
        match entry {
            Some(author) => {
                entries.insert(key, author.clone());
            }
            None => {
                if entries
                    .get(&key)
                    .is_some_and(|stored| stored.source == PortEncodingSource::Author)
                {
                    entries.remove(&key);
                }
            }
        }
    }
    feagi_structures::genomic::brain_regions::set_region_port_encoding(region, &entries);
    Ok(())
}

/// Which edge of a board a port sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortSide {
    /// Leaving the region: the mapping source must be an output port.
    Output,
    /// Entering the region: the mapping destination must be an input port.
    Input,
}

/// One mapping that crosses a region edge without going through that region's port.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CrossingViolation {
    pub src: CorticalID,
    pub dst: CorticalID,
    /// The region whose edge is crossed.
    pub region_id: String,
    /// `Output`: `src` leaves `region_id` but is not its output port.
    /// `Input`: `dst` enters `region_id` but is not its input port.
    pub side: PortSide,
}

impl CrossingViolation {
    /// Plain-words description naming areas and regions (never ids).
    pub fn message(&self, manager: &ConnectomeManager) -> String {
        let region = manager
            .get_brain_region(&self.region_id)
            .map(region_label)
            .unwrap_or_else(|| self.region_id.clone());
        match self.side {
            PortSide::Output => format!(
                "{} -> {}: source is not an output port of brain region {}",
                area_label(manager, &self.src),
                area_label(manager, &self.dst),
                region
            ),
            PortSide::Input => format!(
                "{} -> {}: destination is not an input port of brain region {}",
                area_label(manager, &self.src),
                area_label(manager, &self.dst),
                region
            ),
        }
    }

    /// JSON form for API replies.
    pub fn to_json(&self, manager: &ConnectomeManager) -> serde_json::Value {
        serde_json::json!({
            "source_area": self.src.as_base_64(),
            "destination_area": self.dst.as_base_64(),
            "region_id": self.region_id,
            "side": match self.side { PortSide::Output => "output", PortSide::Input => "input" },
            "message": self.message(manager),
        })
    }
}

/// A hypothetical designated list for one region, used to test an edit before applying it.
pub struct PortOverride<'a> {
    pub region_id: &'a str,
    pub inputs: &'a [CorticalID],
    pub outputs: &'a [CorticalID],
}

type PortSets = (HashSet<CorticalID>, HashSet<CorticalID>);

/// The effective ports of every region, derived once from the designated lists.
///
/// A region's port is an area directly on it (a member listed on that side), or an exported
/// port: a non-member entry whose owning region is a direct child that has it as a port on the
/// same side (recursively, so exports chain upward).
pub struct PortView {
    ports: HashMap<String, PortSets>,
}

impl PortView {
    pub fn new(manager: &ConnectomeManager, over: Option<&PortOverride>) -> Self {
        let mut ports = HashMap::new();
        let ids: Vec<String> = manager
            .get_brain_region_hierarchy()
            .get_all_region_ids()
            .into_iter()
            .cloned()
            .collect();
        for id in ids {
            Self::fill(manager, over, &id, &mut ports);
        }
        Self { ports }
    }

    fn fill(
        manager: &ConnectomeManager,
        over: Option<&PortOverride>,
        rid: &str,
        cache: &mut HashMap<String, PortSets>,
    ) {
        if cache.contains_key(rid) {
            return;
        }
        let hierarchy = manager.get_brain_region_hierarchy();
        let children: Vec<String> = hierarchy.get_children(rid).into_iter().cloned().collect();
        for child in &children {
            Self::fill(manager, over, child, cache);
        }
        let Some(region) = manager.get_brain_region(rid) else {
            return;
        };
        let (ins, outs) = match over {
            Some(o) if o.region_id == rid => (o.inputs.to_vec(), o.outputs.to_vec()),
            _ => region_designated_lists(region).unwrap_or_default(),
        };
        let resolve = |list: &[CorticalID], input: bool| -> HashSet<CorticalID> {
            list.iter()
                .filter(|id| {
                    region.contains_area(id)
                        || children.iter().any(|c| {
                            cache
                                .get(c)
                                .is_some_and(|p| if input { &p.0 } else { &p.1 }.contains(id))
                        })
                })
                .copied()
                .collect()
        };
        let sets = (resolve(&ins, true), resolve(&outs, false));
        cache.insert(rid.to_string(), sets);
    }

    pub fn is_input(&self, region_id: &str, area: &CorticalID) -> bool {
        self.ports
            .get(region_id)
            .is_some_and(|p| p.0.contains(area))
    }

    pub fn is_output(&self, region_id: &str, area: &CorticalID) -> bool {
        self.ports
            .get(region_id)
            .is_some_and(|p| p.1.contains(area))
    }
}

fn region_chain_up(manager: &ConnectomeManager, region_id: &str) -> Vec<String> {
    let hierarchy = manager.get_brain_region_hierarchy();
    let mut chain = vec![region_id.to_string()];
    let mut current = region_id.to_string();
    while let Some(parent) = hierarchy.get_parent(&current) {
        chain.push(parent.clone());
        current = parent.clone();
    }
    chain
}

/// Regions from the area's own region up to (excluding) the lowest common ancestor with `other`.
fn regions_below_common_ancestor(
    manager: &ConnectomeManager,
    own: &str,
    other: &str,
) -> Vec<String> {
    let other_chain = region_chain_up(manager, other);
    region_chain_up(manager, own)
        .into_iter()
        .take_while(|r| !other_chain.contains(r))
        .collect()
}

/// Board rule: the edges a mapping `src -> dst` crosses, where the area is not a port.
///
/// Leaving every region between the source's region and the lowest common ancestor needs
/// `src` as that region's output port; entering every region between the ancestor and the
/// destination's region needs `dst` as its input port. Areas outside any region are not judged.
pub fn crossing_violations_with(
    manager: &ConnectomeManager,
    view: &PortView,
    src: &CorticalID,
    dst: &CorticalID,
) -> Vec<CrossingViolation> {
    let (Some(src_region), Some(dst_region)) = (
        manager.get_parent_region_id_for_area(src),
        manager.get_parent_region_id_for_area(dst),
    ) else {
        return Vec::new();
    };
    if src_region == dst_region {
        return Vec::new();
    }
    let mut out = Vec::new();
    for region_id in regions_below_common_ancestor(manager, &src_region, &dst_region) {
        if !view.is_output(&region_id, src) {
            out.push(CrossingViolation {
                src: *src,
                dst: *dst,
                region_id,
                side: PortSide::Output,
            });
        }
    }
    for region_id in regions_below_common_ancestor(manager, &dst_region, &src_region) {
        if !view.is_input(&region_id, dst) {
            out.push(CrossingViolation {
                src: *src,
                dst: *dst,
                region_id,
                side: PortSide::Input,
            });
        }
    }
    out
}

/// Every crossing violation among the current mappings (mappings that carry rules).
pub fn all_crossing_violations(
    manager: &ConnectomeManager,
    view: &PortView,
) -> Vec<CrossingViolation> {
    let mut out = Vec::new();
    for src in manager.get_all_cortical_ids() {
        let Some(area) = manager.get_cortical_area(&src) else {
            continue;
        };
        let Some(dstmap) = area
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        for (dst_b64, rules) in dstmap {
            let has_rules = match rules {
                serde_json::Value::Array(a) => !a.is_empty(),
                serde_json::Value::Object(o) => !o.is_empty(),
                _ => false,
            };
            if !has_rules {
                continue;
            }
            let Ok(dst) = CorticalID::try_from_base_64(dst_b64) else {
                continue;
            };
            out.extend(crossing_violations_with(manager, view, &src, &dst));
        }
    }
    out
}

impl ConnectomeManager {
    /// Board rule violations of one proposed or existing mapping `src -> dst`.
    pub fn crossing_violations(
        &self,
        src: &CorticalID,
        dst: &CorticalID,
    ) -> Vec<CrossingViolation> {
        crossing_violations_with(self, &PortView::new(self, None), src, dst)
    }

    /// Every board rule violation among current mappings (lint and live read).
    pub fn all_crossing_violations(&self) -> Vec<CrossingViolation> {
        all_crossing_violations(self, &PortView::new(self, None))
    }
}

/// Violations present in `after` that were not in `before`.
fn new_violations(
    before: &[CrossingViolation],
    after: Vec<CrossingViolation>,
) -> Vec<CrossingViolation> {
    let known: HashSet<&CrossingViolation> = before.iter().collect();
    after.into_iter().filter(|v| !known.contains(v)).collect()
}

/// Refusal text listing violations in plain words.
pub fn violations_error(manager: &ConnectomeManager, found: &[CrossingViolation]) -> BduError {
    let mut lines: Vec<String> = found.iter().take(8).map(|v| v.message(manager)).collect();
    if found.len() > 8 {
        lines.push(format!("... and {} more", found.len() - 8));
    }
    BduError::RegionIoPolicyViolation(format!(
        "Rejected: it would add mappings that cross a brain region edge without going through its ports: {}",
        lines.join("; ")
    ))
}

/// Every designated id must be a port the region can hold: a member, or exported by a direct child.
fn validate_membership(
    manager: &ConnectomeManager,
    region: &BrainRegion,
    inputs: &[CorticalID],
    outputs: &[CorticalID],
) -> BduResult<()> {
    let rid = region.region_id.to_string();
    let over = PortOverride {
        region_id: &rid,
        inputs,
        outputs,
    };
    let view = PortView::new(manager, Some(&over));
    for id in inputs {
        if !view.is_input(&rid, id) {
            return Err(BduError::RegionIoPolicyViolation(format!(
                "Designated area {} is neither in brain region {} nor an input port of one of its direct child regions",
                area_label(manager, id),
                region_label(region)
            )));
        }
    }
    for id in outputs {
        if !view.is_output(&rid, id) {
            return Err(BduError::RegionIoPolicyViolation(format!(
                "Designated area {} is neither in brain region {} nor an output port of one of its direct child regions",
                area_label(manager, id),
                region_label(region)
            )));
        }
    }
    Ok(())
}

/// A designation change is refused only when it adds violations (before/after diff).
pub fn validate_merged_designations_against_connectivity(
    manager: &ConnectomeManager,
    region: &BrainRegion,
    inputs: &[CorticalID],
    outputs: &[CorticalID],
) -> BduResult<()> {
    validate_membership(manager, region, inputs, outputs)?;
    let rid = region.region_id.to_string();
    let before = all_crossing_violations(manager, &PortView::new(manager, None));
    let over = PortOverride {
        region_id: &rid,
        inputs,
        outputs,
    };
    let after = all_crossing_violations(manager, &PortView::new(manager, Some(&over)));
    let added = new_violations(&before, after);
    if added.is_empty() {
        Ok(())
    } else {
        Err(violations_error(manager, &added))
    }
}

/// A new cross-region mapping must go port to port. Editing a mapping that already exists is
/// always allowed (no new violation), and so is removing one (empty rule list).
pub fn validate_cross_region_mapping_proposal(
    manager: &ConnectomeManager,
    src: &CorticalID,
    dst: &CorticalID,
    mapping_data: &[serde_json::Value],
) -> BduResult<()> {
    if mapping_data.is_empty() {
        return Ok(());
    }
    let exists = manager
        .get_cortical_area(src)
        .and_then(|a| a.properties.get("cortical_mapping_dst"))
        .and_then(|v| v.as_object())
        .is_some_and(|m| m.contains_key(&dst.as_base_64()));
    if exists {
        return Ok(());
    }
    let found = manager.crossing_violations(src, dst);
    if found.is_empty() {
        Ok(())
    } else {
        Err(violations_error(manager, &found))
    }
}

/// Fixable violations of a membership change and the designations that fix them.
///
/// A violation is fixable when the area that must be a port is one of the `moved` areas.
/// Returns `(area, side, region_ids to list it on)` entries, region ids ordered from the
/// area's own region upward.
pub fn auto_designation_plan(
    manager: &ConnectomeManager,
    added: &[CrossingViolation],
    moved: &HashSet<CorticalID>,
) -> Vec<(CorticalID, PortSide, Vec<String>)> {
    let mut plan: Vec<(CorticalID, PortSide, Vec<String>)> = Vec::new();
    for v in added {
        let area = match v.side {
            PortSide::Output => v.src,
            PortSide::Input => v.dst,
        };
        if !moved.contains(&area) {
            continue;
        }
        let Some(own) = manager.get_parent_region_id_for_area(&area) else {
            continue;
        };
        let mut chain = Vec::new();
        for r in region_chain_up(manager, &own) {
            let is_top = r == v.region_id;
            chain.push(r);
            if is_top {
                break;
            }
        }
        match plan.iter_mut().find(|(a, s, _)| *a == area && *s == v.side) {
            Some((_, _, existing)) => {
                for r in chain {
                    if !existing.contains(&r) {
                        existing.push(r);
                    }
                }
            }
            None => plan.push((area, v.side, chain)),
        }
    }
    plan
}

/// The label used in notices.
pub fn region_name(manager: &ConnectomeManager, region_id: &str) -> String {
    manager
        .get_brain_region(region_id)
        .map(region_label)
        .unwrap_or_else(|| region_id.to_string())
}

/// Violations added by a state change relative to `before`.
pub fn added_violations(
    manager: &ConnectomeManager,
    before: &[CrossingViolation],
) -> Vec<CrossingViolation> {
    new_violations(
        before,
        all_crossing_violations(manager, &PortView::new(manager, None)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectome_manager::ConnectomeManager;
    use feagi_structures::genomic::brain_regions::RegionID;
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
    };
    use feagi_structures::genomic::{BrainRegion, RegionType};

    fn rule() -> serde_json::Value {
        serde_json::json!({
            "morphology_id": "projector",
            "postSynapticCurrent_multiplier": 1.0,
            "synapse_attractivity": 100
        })
    }

    fn area(m: &mut ConnectomeManager, tag: &str, idx: u32) -> CorticalID {
        let bytes = format!("cst_{tag:0<4}");
        let id = CorticalID::try_from_bytes(bytes.as_bytes().try_into().unwrap()).unwrap();
        let a = CorticalArea::new(
            id,
            idx,
            tag.to_string(),
            CorticalAreaDimensions::new(2, 2, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        m.add_cortical_area(a).unwrap();
        id
    }

    /// Adds a region holding `areas` under `parent`; returns its id.
    fn region(
        m: &mut ConnectomeManager,
        name: &str,
        parent: Option<&str>,
        areas: &[CorticalID],
    ) -> String {
        let rid = RegionID::new();
        let key = rid.to_string();
        let r = BrainRegion::new(rid, name.to_string(), RegionType::Undefined)
            .unwrap()
            .with_areas(areas.iter().copied());
        m.add_brain_region(r, parent.map(String::from)).unwrap();
        key
    }

    fn designate(m: &mut ConnectomeManager, rid: &str, key: &str, ids: &[CorticalID]) {
        let mut patch = std::collections::HashMap::new();
        patch.insert(
            key.to_string(),
            serde_json::json!(ids.iter().map(|i| i.as_base_64()).collect::<Vec<_>>()),
        );
        m.update_brain_region_properties(rid, patch).unwrap();
    }

    fn put_mapping_raw(m: &mut ConnectomeManager, src: &CorticalID, dst: &CorticalID) {
        let a = m.get_cortical_area_mut(src).unwrap();
        let dstmap = a
            .properties
            .entry("cortical_mapping_dst".to_string())
            .or_insert_with(|| serde_json::json!({}));
        dstmap
            .as_object_mut()
            .unwrap()
            .insert(dst.as_base_64(), serde_json::json!([rule()]));
    }

    fn sides(v: &[CrossingViolation]) -> Vec<(PortSide, String)> {
        v.iter().map(|x| (x.side, x.region_id.clone())).collect()
    }

    #[test]
    fn crossing_siblings_and_root_as_ancestor() {
        let mut m = ConnectomeManager::new_for_testing();
        let a = area(&mut m, "a", 0);
        let b = area(&mut m, "b", 1);
        let root = region(&mut m, "Top", None, &[]);
        let r1 = region(&mut m, "R1", Some(&root), &[a]);
        let r2 = region(&mut m, "R2", Some(&root), &[b]);
        let v = m.crossing_violations(&a, &b);
        assert_eq!(
            sides(&v),
            vec![
                (PortSide::Output, r1.clone()),
                (PortSide::Input, r2.clone())
            ]
        );
        designate(&mut m, &r1, DESIGNATED_OUTPUTS_KEY, &[a]);
        designate(&mut m, &r2, DESIGNATED_INPUTS_KEY, &[b]);
        assert!(
            m.crossing_violations(&a, &b).is_empty(),
            "root needs no port"
        );
        m.update_cortical_mapping(&a, &b, vec![rule()]).unwrap();
    }

    #[test]
    fn parent_to_child_internal_is_refused_until_child_port() {
        let mut m = ConnectomeManager::new_for_testing();
        let p = area(&mut m, "p", 0);
        let c = area(&mut m, "c", 1);
        let root = region(&mut m, "Top", None, &[]);
        let parent = region(&mut m, "Parent", Some(&root), &[p]);
        let child = region(&mut m, "Child", Some(&parent), &[c]);
        assert_eq!(
            sides(&m.crossing_violations(&p, &c)),
            vec![(PortSide::Input, child.clone())]
        );
        let err = m.update_cortical_mapping(&p, &c, vec![rule()]).unwrap_err();
        assert!(matches!(err, BduError::RegionIoPolicyViolation(_)));
        designate(&mut m, &child, DESIGNATED_INPUTS_KEY, &[c]);
        m.update_cortical_mapping(&p, &c, vec![rule()]).unwrap();
    }

    #[test]
    fn three_level_chain_needs_every_edge_and_exports_satisfy_it() {
        let mut m = ConnectomeManager::new_for_testing();
        let g = area(&mut m, "g", 0);
        let x = area(&mut m, "x", 1);
        let root = region(&mut m, "Top", None, &[]);
        let child = region(&mut m, "Child", Some(&root), &[]);
        let grand = region(&mut m, "Grand", Some(&child), &[g]);
        let other = region(&mut m, "Other", Some(&root), &[x]);
        designate(&mut m, &other, DESIGNATED_INPUTS_KEY, &[x]);
        designate(&mut m, &grand, DESIGNATED_OUTPUTS_KEY, &[g]);
        // Child does not export g yet.
        assert_eq!(
            sides(&m.crossing_violations(&g, &x)),
            vec![(PortSide::Output, child.clone())]
        );
        // Export: a non-member entry owned by a direct child that lists it on the same side.
        designate(&mut m, &child, DESIGNATED_OUTPUTS_KEY, &[g]);
        assert!(m.crossing_violations(&g, &x).is_empty());
        // A non-member that no direct child lists is refused.
        let mut patch = std::collections::HashMap::new();
        patch.insert(
            DESIGNATED_INPUTS_KEY.to_string(),
            serde_json::json!([g.as_base_64()]),
        );
        assert!(m.update_brain_region_properties(&child, patch).is_err());
    }

    #[test]
    fn exported_entry_survives_recompute_and_is_not_stored_twice() {
        let mut m = ConnectomeManager::new_for_testing();
        let g = area(&mut m, "g", 0);
        let root = region(&mut m, "Top", None, &[]);
        let child = region(&mut m, "Child", Some(&root), &[]);
        let grand = region(&mut m, "Grand", Some(&child), &[g]);
        designate(&mut m, &grand, DESIGNATED_OUTPUTS_KEY, &[g]);
        designate(&mut m, &child, DESIGNATED_OUTPUTS_KEY, &[g]);
        m.recompute_brain_region_io_registry().unwrap();
        let stored = m
            .get_brain_region(&child)
            .unwrap()
            .properties
            .get(DESIGNATED_OUTPUTS_KEY)
            .unwrap()
            .clone();
        assert_eq!(stored, serde_json::json!([g.as_base_64()]));
        // The exported port has no stored port_encoding of its own on the exporter.
        let entries = feagi_structures::genomic::brain_regions::region_port_encoding(
            m.get_brain_region(&child).unwrap(),
        )
        .unwrap();
        assert!(!entries.contains_key(&g.as_base_64()));
        // When the owning child stops listing it, the exported entry is pruned.
        designate(&mut m, &grand, DESIGNATED_OUTPUTS_KEY, &[]);
        m.recompute_brain_region_io_registry().unwrap();
        let stored = m
            .get_brain_region(&child)
            .unwrap()
            .properties
            .get(DESIGNATED_OUTPUTS_KEY)
            .unwrap()
            .clone();
        assert_eq!(stored, serde_json::json!([]));
    }

    #[test]
    fn editing_an_existing_violating_mapping_is_allowed() {
        let mut m = ConnectomeManager::new_for_testing();
        let a = area(&mut m, "a", 0);
        let b = area(&mut m, "b", 1);
        let root = region(&mut m, "Top", None, &[]);
        region(&mut m, "R1", Some(&root), &[a]);
        region(&mut m, "R2", Some(&root), &[b]);
        put_mapping_raw(&mut m, &a, &b); // as loaded from a genome
        assert_eq!(m.all_crossing_violations().len(), 2);
        m.update_cortical_mapping(&a, &b, vec![rule()])
            .expect("editing an existing violating mapping stays allowed");
    }

    #[test]
    fn move_is_rejected_with_violations_and_rolled_back() {
        let mut m = ConnectomeManager::new_for_testing();
        let a = area(&mut m, "a", 0);
        let b = area(&mut m, "b", 1);
        let root = region(&mut m, "Top", None, &[]);
        let r1 = region(&mut m, "R1", Some(&root), &[a, b]);
        let r2 = region(&mut m, "R2", Some(&root), &[]);
        m.update_cortical_mapping(&a, &b, vec![rule()]).unwrap();
        // a moves out; b (which did not move) would need to become an input of R1.
        let err = m.change_membership(&[a], &[], &r2).unwrap_err();
        assert!(matches!(err, BduError::RegionIoPolicyViolation(_)));
        assert!(err.to_string().contains("destination is not an input port"));
        assert_eq!(
            m.get_parent_region_id_for_area(&a).as_deref(),
            Some(r1.as_str())
        );
        assert!(!m
            .get_brain_region(&r2)
            .unwrap()
            .properties
            .contains_key(DESIGNATED_OUTPUTS_KEY));
    }

    #[test]
    fn wrapping_areas_auto_designates_crossing_ports() {
        let mut m = ConnectomeManager::new_for_testing();
        let a = area(&mut m, "a", 0);
        let b = area(&mut m, "b", 1);
        let c = area(&mut m, "c", 2);
        let root = region(&mut m, "Top", None, &[]);
        let r1 = region(&mut m, "R1", Some(&root), &[a, b, c]);
        m.update_cortical_mapping(&a, &b, vec![rule()]).unwrap();
        m.update_cortical_mapping(&c, &a, vec![rule()]).unwrap();
        let wrap = region(&mut m, "Wrap", Some(&r1), &[]);
        let out = m.change_membership(&[a, b], &[], &wrap).unwrap();
        assert!(out.violations.is_empty());
        let w = m.get_brain_region(&wrap).unwrap();
        assert!(area_is_designated_input(w, &a).unwrap(), "c -> a enters");
        assert!(!area_is_designated_output(w, &a).unwrap());
        assert!(!out.notices.is_empty());
        assert!(out
            .notices
            .iter()
            .any(|n| n.contains("designated as an input port")));
    }

    #[test]
    fn moving_a_port_remarks_it_on_the_new_region() {
        let mut m = ConnectomeManager::new_for_testing();
        let a = area(&mut m, "a", 0);
        let x = area(&mut m, "x", 1);
        let root = region(&mut m, "Top", None, &[]);
        let r1 = region(&mut m, "R1", Some(&root), &[a]);
        let r2 = region(&mut m, "R2", Some(&root), &[x]);
        let r3 = region(&mut m, "R3", Some(&root), &[]);
        designate(&mut m, &r1, DESIGNATED_OUTPUTS_KEY, &[a]);
        designate(&mut m, &r2, DESIGNATED_INPUTS_KEY, &[x]);
        m.update_cortical_mapping(&a, &x, vec![rule()]).unwrap();
        let out = m.change_membership(&[a], &[], &r3).unwrap();
        assert!(!area_is_designated_output(m.get_brain_region(&r1).unwrap(), &a).unwrap());
        assert!(area_is_designated_output(m.get_brain_region(&r3).unwrap(), &a).unwrap());
        assert_eq!(out.notices.len(), 2, "{:?}", out.notices);
        assert!(out.violations.is_empty());
    }

    #[test]
    fn moving_a_region_reparents_it_and_refuses_cycles() {
        let mut m = ConnectomeManager::new_for_testing();
        let root = region(&mut m, "Top", None, &[]);
        let r1 = region(&mut m, "R1", Some(&root), &[]);
        let r2 = region(&mut m, "R2", Some(&r1), &[]);
        assert!(m
            .change_membership(&[], std::slice::from_ref(&r1), &r2)
            .is_err());
        m.change_membership(&[], std::slice::from_ref(&r2), &root)
            .unwrap();
        assert_eq!(
            m.get_brain_region_hierarchy()
                .get_parent(&r2)
                .map(String::as_str),
            Some(root.as_str())
        );
    }
}
