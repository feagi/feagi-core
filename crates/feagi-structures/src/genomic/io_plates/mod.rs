// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
IO plates: the per-agent grouping of IPU/OPU cortical areas.

An agent, identified by its UUIDv7, owns at most one plate. A plate is a record under the
top-level genome key `io_plates` (keyed by `plate_id`). An IPU/OPU area belongs to a plate through
its `io_plate_id` area property. An IO area with no `io_plate_id`, or one naming a plate id with no
record, is Unassigned. Only IPU/OPU areas may carry the property.

The plate `anchor` is a position in root-region space used by viewers to lay the plate out. Real
area coordinates are never changed by plate operations.

Everything here is pure: the functions take the plate map and the area map (the live connectome
map or a genome's map) and mutate only those.
*/

use crate::genomic::cortical_area::{CorticalArea, CorticalAreaType, CorticalID};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

/// Area property naming the plate an IO area belongs to.
pub const IO_PLATE_ID_PROPERTY: &str = "io_plate_id";

/// Distance along +X between the anchors of consecutive plates (and between the IO area bounding
/// box and the first plate), in root-region voxel units.
pub const IO_PLATE_SLOT_SPACING: i32 = 100;

/// One assigned plate. The `plate_id` is the key in the plate map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPlate {
    /// UUIDv7 of the owning agent. Required: a record exists only for an assigned agent.
    pub owner_agent_uuid: String,
    /// The agent's display name.
    pub label: String,
    /// Plate position in root-region space.
    pub anchor: [i32; 3],
    /// Opaque scope in which the reservation was made. A plate whose scope is missing or differs
    /// from the current scope is dropped (Unassigned) on genome load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reservation_scope: Option<String>,
    /// The plate's own index map: [`io_index_key`] of a declared `(direction, unit, local index)`
    /// to the cortical unit index FEAGI assigned for it on this plate. The agent keeps
    /// addressing its device by the local index. Omitted when empty; goes away with the plate.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub index_map: BTreeMap<String, u16>,
}

/// Plate map keyed by `plate_id`.
pub type IoPlateMap = HashMap<String, IoPlate>;

/// Why a plate operation was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoPlateError {
    InvalidOwner(String),
    UnknownArea(String),
    NotIoArea(String),
    OwnedByOther { area_id: String, owner: String },
    UnknownPlate(String),
}

impl std::fmt::Display for IoPlateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidOwner(o) => write!(f, "owner agent uuid '{o}' is not a UUIDv7"),
            Self::UnknownArea(a) => write!(f, "cortical area '{a}' does not exist"),
            Self::NotIoArea(a) => write!(
                f,
                "cortical area '{a}' is not an IPU/OPU area and cannot carry io_plate_id"
            ),
            Self::OwnedByOther { area_id, owner } => write!(
                f,
                "cortical area '{area_id}' already sits on the IO plate of agent {owner}"
            ),
            Self::UnknownPlate(p) => write!(f, "IO plate '{p}' does not exist"),
        }
    }
}

impl std::error::Error for IoPlateError {}

/// True for IPU and OPU areas.
pub fn is_io_area(area: &CorticalArea) -> bool {
    matches!(
        area.cortical_type,
        CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
    )
}

/// True when `value` parses as a UUIDv7.
pub fn is_uuid_v7(value: &str) -> bool {
    Uuid::parse_str(value)
        .map(|u| u.get_version_num() == 7)
        .unwrap_or(false)
}

/// The plate id an area names, whether or not a record exists for it.
pub fn raw_io_plate_id(area: &CorticalArea) -> Option<&str> {
    area.properties
        .get(IO_PLATE_ID_PROPERTY)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

/// Plate id of an area when it is Assigned; `None` when Unassigned (no `io_plate_id`, or one
/// pointing to a plate id with no record).
pub fn assigned_plate_id<'a>(plates: &IoPlateMap, area: &'a CorticalArea) -> Option<&'a str> {
    raw_io_plate_id(area).filter(|id| plates.contains_key(*id))
}

/// Set or clear `io_plate_id` on one area. Refused on a non-IO area.
pub fn set_area_io_plate_id(
    area: &mut CorticalArea,
    plate_id: Option<&str>,
) -> Result<(), IoPlateError> {
    if !is_io_area(area) {
        return Err(IoPlateError::NotIoArea(area.cortical_id.as_base_64()));
    }
    match plate_id {
        Some(id) => {
            area.properties
                .insert(IO_PLATE_ID_PROPERTY.to_string(), serde_json::json!(id));
        }
        None => {
            area.properties.remove(IO_PLATE_ID_PROPERTY);
        }
    }
    Ok(())
}

/// The plate owned by `owner_agent_uuid`, if any.
pub fn plate_for_owner<'a>(
    plates: &'a IoPlateMap,
    owner_agent_uuid: &str,
) -> Option<(&'a String, &'a IoPlate)> {
    plates
        .iter()
        .find(|(_, p)| p.owner_agent_uuid == owner_agent_uuid)
}

/// The plate an area is assigned to (`None` when Unassigned).
pub fn plate_for_area<'a>(
    plates: &'a IoPlateMap,
    areas: &HashMap<CorticalID, CorticalArea>,
    area_id: &CorticalID,
) -> Option<(&'a String, &'a IoPlate)> {
    let id = raw_io_plate_id(areas.get(area_id)?)?;
    plates.get_key_value(id)
}

/// Area ids on a plate, sorted by base64 id.
pub fn areas_of_plate(
    areas: &HashMap<CorticalID, CorticalArea>,
    plate_id: &str,
) -> Vec<CorticalID> {
    let mut ids: Vec<CorticalID> = areas
        .values()
        .filter(|a| is_io_area(a) && raw_io_plate_id(a) == Some(plate_id))
        .map(|a| a.cortical_id)
        .collect();
    ids.sort_by_key(|id| id.as_base_64());
    ids
}

/// Plates sorted by plate id, for stable listings.
pub fn sorted_plates(plates: &IoPlateMap) -> Vec<(&String, &IoPlate)> {
    let mut v: Vec<_> = plates.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v
}

/// Anchor for the next new plate. Deterministic, in root-region space.
///
/// * No plates yet: first slot, computed from the bounding box of all IPU/OPU areas:
///   `x = max(area.x + area.width) + IO_PLATE_SLOT_SPACING`, `y = min(area.y)`,
///   `z = min(area.z)`. With no IO areas the first slot is `[0, 0, 0]`.
/// * Otherwise: the slot `IO_PLATE_SLOT_SPACING` along +X after the last plate (the plate with
///   the greatest anchor x, ties broken by greatest plate id), same y and z.
pub fn next_anchor(plates: &IoPlateMap, areas: &HashMap<CorticalID, CorticalArea>) -> [i32; 3] {
    if let Some((_, last)) = plates
        .iter()
        .max_by(|a, b| (a.1.anchor[0], a.0).cmp(&(b.1.anchor[0], b.0)))
    {
        return [
            last.anchor[0].saturating_add(IO_PLATE_SLOT_SPACING),
            last.anchor[1],
            last.anchor[2],
        ];
    }
    let mut max_x_end: Option<i32> = None;
    let mut min_y: Option<i32> = None;
    let mut min_z: Option<i32> = None;
    for area in areas.values().filter(|a| is_io_area(a)) {
        let end = area.position.x.saturating_add(area.dimensions.width as i32);
        max_x_end = Some(max_x_end.map_or(end, |m| m.max(end)));
        min_y = Some(min_y.map_or(area.position.y, |m| m.min(area.position.y)));
        min_z = Some(min_z.map_or(area.position.z, |m| m.min(area.position.z)));
    }
    match max_x_end {
        Some(x) => [
            x.saturating_add(IO_PLATE_SLOT_SPACING),
            min_y.unwrap_or(0),
            min_z.unwrap_or(0),
        ],
        None => [0, 0, 0],
    }
}

/// Result of [`assign_io_areas`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignOutcome {
    pub plate_id: String,
    /// True when the call created the plate record.
    pub created: bool,
    /// True when an existing plate's label was changed.
    pub label_changed: bool,
}

/// Put `area_ids` on the plate of `owner_agent_uuid`, creating the plate when the owner has none.
///
/// All checks run before any write: the owner must be a UUIDv7, every area must exist and be an
/// IPU/OPU area, and no area may sit on another owner's plate (the error names that owner).
/// An existing plate keeps its id and anchor; its label is updated when `label` differs. The
/// plate's `reservation_scope` is set to `current_scope`.
pub fn assign_io_areas(
    plates: &mut IoPlateMap,
    areas: &mut HashMap<CorticalID, CorticalArea>,
    owner_agent_uuid: &str,
    label: &str,
    area_ids: &[CorticalID],
    current_scope: Option<&str>,
) -> Result<AssignOutcome, IoPlateError> {
    if !is_uuid_v7(owner_agent_uuid) {
        return Err(IoPlateError::InvalidOwner(owner_agent_uuid.to_string()));
    }
    let own_plate = plate_for_owner(plates, owner_agent_uuid).map(|(id, _)| id.clone());
    for id in area_ids {
        let area = areas
            .get(id)
            .ok_or_else(|| IoPlateError::UnknownArea(id.as_base_64()))?;
        if !is_io_area(area) {
            return Err(IoPlateError::NotIoArea(id.as_base_64()));
        }
        if let Some(on) = assigned_plate_id(plates, area) {
            if Some(on) != own_plate.as_deref() {
                let owner = plates
                    .get(on)
                    .map(|p| p.owner_agent_uuid.clone())
                    .unwrap_or_default();
                return Err(IoPlateError::OwnedByOther {
                    area_id: id.as_base_64(),
                    owner,
                });
            }
        }
    }
    let (plate_id, created, label_changed) = match own_plate {
        Some(id) => {
            let plate = plates.get_mut(&id).expect("plate found above");
            let changed = plate.label != label;
            plate.label = label.to_string();
            plate.reservation_scope = current_scope.map(str::to_string);
            (id, false, changed)
        }
        None => {
            let id = Uuid::now_v7().to_string();
            let anchor = next_anchor(plates, areas);
            plates.insert(
                id.clone(),
                IoPlate {
                    owner_agent_uuid: owner_agent_uuid.to_string(),
                    label: label.to_string(),
                    anchor,
                    reservation_scope: current_scope.map(str::to_string),
                    index_map: BTreeMap::new(),
                },
            );
            (id, true, false)
        }
    };
    for id in area_ids {
        if let Some(area) = areas.get_mut(id) {
            set_area_io_plate_id(area, Some(&plate_id))?;
        }
    }
    Ok(AssignOutcome {
        plate_id,
        created,
        label_changed,
    })
}

/// Delete the plate record and clear `io_plate_id` on every area that names it (including
/// areas whose property pointed at it). Areas, mappings and neurons are untouched. Returns the
/// ids of the areas that were cleared.
pub fn unlock_io_plate(
    plates: &mut IoPlateMap,
    areas: &mut HashMap<CorticalID, CorticalArea>,
    plate_id: &str,
) -> Result<Vec<CorticalID>, IoPlateError> {
    if plates.remove(plate_id).is_none() {
        return Err(IoPlateError::UnknownPlate(plate_id.to_string()));
    }
    let mut cleared = Vec::new();
    for area in areas.values_mut() {
        if raw_io_plate_id(area) == Some(plate_id) {
            area.properties.remove(IO_PLATE_ID_PROPERTY);
            cleared.push(area.cortical_id);
        }
    }
    cleared.sort_by_key(|id| id.as_base_64());
    Ok(cleared)
}

/// Reservation-scope rule. Drop every plate whose `reservation_scope` is missing, or missing
/// against a missing `current_scope`, or different from it (fail open: anything not provably the
/// same scope is Unassigned), and clear `io_plate_id` on every area naming a dropped plate.
/// Areas, mappings and neurons are untouched. Returns the dropped plate ids, sorted.
pub fn filter_io_plates_for_scope(
    plates: &mut IoPlateMap,
    areas: &mut HashMap<CorticalID, CorticalArea>,
    current_scope: Option<&str>,
) -> Vec<String> {
    filter_io_plates_for_scope_collect(plates, areas, current_scope).0
}

/// [`filter_io_plates_for_scope`] that also returns the areas whose `io_plate_id` was cleared
/// (sorted by base64 id), so the caller can unwire them. Each dropped plate's index map goes
/// with its record.
pub fn filter_io_plates_for_scope_collect(
    plates: &mut IoPlateMap,
    areas: &mut HashMap<CorticalID, CorticalArea>,
    current_scope: Option<&str>,
) -> (Vec<String>, Vec<CorticalID>) {
    let mut dropped: Vec<String> = plates
        .iter()
        .filter(
            |(_, p)| match (p.reservation_scope.as_deref(), current_scope) {
                (Some(plate), Some(now)) => plate != now,
                _ => true,
            },
        )
        .map(|(id, _)| id.clone())
        .collect();
    dropped.sort();
    let mut cleared = Vec::new();
    for id in &dropped {
        plates.remove(id);
        for area in areas.values_mut() {
            if raw_io_plate_id(area) == Some(id.as_str()) {
                area.properties.remove(IO_PLATE_ID_PROPERTY);
                cleared.push(area.cortical_id);
            }
        }
    }
    cleared.sort_by_key(|id| id.as_base_64());
    (dropped, cleared)
}

/// Amalgamation rule: a guest genome never brings ownership. Drops every plate record and clears
/// `io_plate_id` on every area, so guest IO areas arrive Unassigned. Host membership is untouched
/// because only the guest maps are passed in.
///
/// An area that carried an `io_plate_id` also arrives unwired: every `cortical_mapping_dst` entry
/// out of it and into it is removed (see [`unwire_area_properties`]). Areas without an
/// `io_plate_id` keep their wiring. Returns the removed `(src, dst)` pairs.
pub fn strip_io_plate_ownership(
    plates: &mut IoPlateMap,
    areas: &mut HashMap<CorticalID, CorticalArea>,
) -> Vec<(CorticalID, CorticalID)> {
    plates.clear();
    let plated: Vec<CorticalID> = areas
        .values()
        .filter(|a| raw_io_plate_id(a).is_some())
        .map(|a| a.cortical_id)
        .collect();
    for area in areas.values_mut() {
        area.properties.remove(IO_PLATE_ID_PROPERTY);
    }
    unwire_area_properties(areas, &plated)
}

/// Remove every `cortical_mapping_dst` entry out of and into `ids` from the area properties.
/// An emptied `cortical_mapping_dst` object is removed. Returns the removed `(src, dst)` pairs,
/// sorted. Pure data: synapses are the caller's concern.
pub fn unwire_area_properties(
    areas: &mut HashMap<CorticalID, CorticalArea>,
    ids: &[CorticalID],
) -> Vec<(CorticalID, CorticalID)> {
    let set: HashSet<CorticalID> = ids.iter().copied().collect();
    let mut removed = Vec::new();
    if set.is_empty() {
        return removed;
    }
    for area in areas.values_mut() {
        let src = area.cortical_id;
        let Some(map) = area
            .properties
            .get_mut("cortical_mapping_dst")
            .and_then(|v| v.as_object_mut())
        else {
            continue;
        };
        let doomed: Vec<String> = map
            .keys()
            .filter(|k| {
                set.contains(&src)
                    || CorticalID::try_from_base_64(k)
                        .map(|dst| set.contains(&dst))
                        .unwrap_or(false)
            })
            .cloned()
            .collect();
        for key in doomed {
            map.remove(&key);
            if let Ok(dst) = CorticalID::try_from_base_64(&key) {
                removed.push((src, dst));
            }
        }
        if map.is_empty() {
            area.properties.remove("cortical_mapping_dst");
        }
    }
    removed.sort_by_key(|(s, d)| (s.as_base_64(), d.as_base_64()));
    removed
}

/// Move a plate anchor.
pub fn move_io_plate(
    plates: &mut IoPlateMap,
    plate_id: &str,
    anchor: [i32; 3],
) -> Result<(), IoPlateError> {
    plates
        .get_mut(plate_id)
        .map(|p| p.anchor = anchor)
        .ok_or_else(|| IoPlateError::UnknownPlate(plate_id.to_string()))
}

/// Change a plate label.
pub fn set_io_plate_label(
    plates: &mut IoPlateMap,
    plate_id: &str,
    label: &str,
) -> Result<(), IoPlateError> {
    plates
        .get_mut(plate_id)
        .map(|p| p.label = label.to_string())
        .ok_or_else(|| IoPlateError::UnknownPlate(plate_id.to_string()))
}

//region Unit index allocation

/// Largest cortical unit index an IO area can carry (`CorticalUnitIndex` is a `u16`).
pub const MAX_IO_UNIT_INDEX: u16 = u16::MAX;

/// Key of one declared unit in a plate's index map: `"input/<unit>/<local>"` or
/// `"output/<unit>/<local>"`, where `<unit>` is the unit's registration key and `<local>` the
/// index the agent declared (and keeps addressing its device by).
pub fn io_index_key(is_input: bool, unit_key: &str, local_index: u16) -> String {
    format!(
        "{}/{}/{}",
        if is_input { "input" } else { "output" },
        unit_key,
        local_index
    )
}

/// Split an [`io_index_key`] back into `(is_input, unit key, local index)`.
pub fn parse_io_index_key(key: &str) -> Option<(bool, &str, u16)> {
    let (is_input, rest) = if let Some(rest) = key.strip_prefix("input/") {
        (true, rest)
    } else {
        (false, key.strip_prefix("output/")?)
    };
    let (unit, local) = rest.rsplit_once('/')?;
    Some((is_input, unit, local.parse().ok()?))
}

/// First four id bytes (direction letter and 3-byte unit reference) of the cortical unit a
/// registration unit key names (the CamelCase variant name, e.g. `"Servo"`, `"PositionalServo"`).
pub fn unit_key_id_prefix(is_input: bool, unit_key: &str) -> Option<[u8; 4]> {
    let mut snake = String::new();
    for (i, c) in unit_key.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(c);
        }
    }
    let reference = if is_input {
        crate::genomic::SensoryCorticalUnit::from_snake_case_name(&snake)?
            .get_cortical_id_unit_reference()
    } else {
        crate::genomic::MotorCorticalUnit::from_snake_case_name(&snake)?
            .get_cortical_id_unit_reference()
    };
    Some([
        if is_input { b'i' } else { b'o' },
        reference[0],
        reference[1],
        reference[2],
    ])
}

/// The index the agent declared for `area`, when it differs from the unit index FEAGI assigned.
/// Matches the plate's index map exactly: the entry whose unit key names the area's cortical
/// unit and whose assigned index is the area's unit index.
pub fn declared_local_index(index_map: &BTreeMap<String, u16>, area: &CorticalID) -> Option<u16> {
    let prefix = id_prefix(area);
    let assigned = id_unit_index(area);
    index_map.iter().find_map(|(key, a)| {
        let (is_input, unit, local) = parse_io_index_key(key)?;
        (*a == assigned && local != assigned && unit_key_id_prefix(is_input, unit)? == prefix)
            .then_some(local)
    })
}

/// One sub-area of a declared unit, as the agent declared it (cortical id at the local index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredIoSubArea {
    pub cortical_id: CorticalID,
    /// Total dimensions the declaration asks for.
    pub dimensions: (usize, usize, usize),
}

/// One `(direction, unit, local index)` an agent declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredIoUnit {
    pub is_input: bool,
    pub unit_key: String,
    pub local_index: u16,
    pub sub_areas: Vec<DeclaredIoSubArea>,
}

impl DeclaredIoUnit {
    pub fn key(&self) -> String {
        io_index_key(self.is_input, &self.unit_key, self.local_index)
    }
}

/// An existing IO area, as far as allocation needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingIoArea {
    pub cortical_id: CorticalID,
    pub dimensions: (usize, usize, usize),
    /// True when the area sits on a plate (Assigned), whoever owns it.
    pub on_plate: bool,
    /// True when a connected agent feeds or reads it.
    pub in_use: bool,
}

/// Result of [`allocate_unit_indexes`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexAllocation {
    /// The plate's whole index map after allocation (persisted entries kept).
    pub index_map: BTreeMap<String, u16>,
    /// Plain developer messages for declared units that could not take their declared index.
    pub notices: Vec<String>,
}

/// Allocation refused; nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexAllocationError {
    /// Every index `0..=`[`MAX_IO_UNIT_INDEX`] of the unit is taken or in use.
    NoFreeIndex { unit_key: String, is_input: bool },
}

impl std::fmt::Display for IndexAllocationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFreeIndex { unit_key, is_input } => write!(
                f,
                "no free {} unit index left for '{unit_key}' (indexes 0..={MAX_IO_UNIT_INDEX} are all taken or in use)",
                if *is_input { "input" } else { "output" }
            ),
        }
    }
}

impl std::error::Error for IndexAllocationError {}

fn id_prefix(id: &CorticalID) -> [u8; 4] {
    let b = id.as_bytes();
    [b[0], b[1], b[2], b[3]]
}

fn id_unit_index(id: &CorticalID) -> u16 {
    let b = id.as_bytes();
    u16::from_le_bytes([b[6], b[7]])
}

/// The id with its cortical unit index (bytes 6-7) replaced.
pub fn with_unit_index(id: &CorticalID, index: u16) -> CorticalID {
    let mut bytes = *id.as_bytes();
    let le = index.to_le_bytes();
    bytes[6] = le[0];
    bytes[7] = le[1];
    CorticalID::try_from_bytes(&bytes).unwrap_or(*id)
}

/// Decide, for each declared `(direction, unit, local index)`, the unit index its areas get on
/// the plate. Every agent gets its own areas: a declared index held by another agent is not
/// refused, the unit moves to another index. The whole map is computed before anything is
/// written, so a refusal changes nothing.
///
/// Per declared unit, in this order:
/// 1. the plate's persisted entry (`persisted`), if any;
/// 2. the declared index, when no area of that unit sits there, or every area there is
///    Unassigned and unused, and the declared ones among them have matching dimensions;
/// 3. the lowest index with the same property.
///
/// A declared index refused only for different dimensions adds a notice. Persisted entries are
/// kept in the result even when not declared now. `existing` lists the IO areas that exist.
/// "Unit" means the cortical id prefix (direction and unit code, bytes 0-3); areas of one unit
/// with different data-type flags share the index space.
pub fn allocate_unit_indexes(
    persisted: &BTreeMap<String, u16>,
    declared: &[DeclaredIoUnit],
    existing: &[ExistingIoArea],
) -> Result<IndexAllocation, IndexAllocationError> {
    let mut by_slot: HashMap<([u8; 4], u16), Vec<&ExistingIoArea>> = HashMap::new();
    for area in existing {
        by_slot
            .entry((
                id_prefix(&area.cortical_id),
                id_unit_index(&area.cortical_id),
            ))
            .or_default()
            .push(area);
    }
    let mut result = IndexAllocation {
        index_map: persisted.clone(),
        notices: Vec::new(),
    };
    let mut reserved: HashSet<([u8; 4], u16)> = HashSet::new();
    let mut order: Vec<&DeclaredIoUnit> = declared.iter().collect();
    order.sort_by_key(|u| (u.is_input, u.unit_key.clone(), u.local_index));

    // Takeable: nobody holds the slot, or only Unassigned unused areas do and the declared ones
    // among them match. Returns (takeable, only_dimensions_differ).
    let check = |unit: &DeclaredIoUnit, prefix: [u8; 4], index: u16| -> (bool, bool) {
        let Some(held) = by_slot.get(&(prefix, index)) else {
            return (true, false);
        };
        if held.iter().any(|a| a.on_plate || a.in_use) {
            return (false, false);
        }
        for sub in &unit.sub_areas {
            let id = with_unit_index(&sub.cortical_id, index);
            if let Some(area) = held.iter().find(|a| a.cortical_id == id) {
                if area.dimensions != sub.dimensions {
                    return (false, true);
                }
            }
        }
        (true, false)
    };

    // Persisted answers first, then declared indexes, then the lowest free index.
    let mut pending: Vec<&DeclaredIoUnit> = Vec::new();
    for unit in order {
        let Some(first) = unit.sub_areas.first() else {
            continue;
        };
        let prefix = id_prefix(&first.cortical_id);
        if let Some(index) = persisted.get(&unit.key()) {
            reserved.insert((prefix, *index));
        } else {
            pending.push(unit);
        }
    }
    let mut second: Vec<&DeclaredIoUnit> = Vec::new();
    for unit in pending {
        let prefix = id_prefix(&unit.sub_areas[0].cortical_id);
        let wanted = unit.local_index;
        let (ok, dims_only) = check(unit, prefix, wanted);
        if ok && !reserved.contains(&(prefix, wanted)) {
            reserved.insert((prefix, wanted));
            result.index_map.insert(unit.key(), wanted);
        } else {
            if dims_only {
                result.notices.push(format!(
                    "{} {} index {}: an unassigned area there has different dimensions; \
                     the unit was given a fresh index",
                    if unit.is_input { "input" } else { "output" },
                    unit.unit_key,
                    wanted
                ));
            }
            second.push(unit);
        }
    }
    for unit in second {
        let prefix = id_prefix(&unit.sub_areas[0].cortical_id);
        let found = (0..=MAX_IO_UNIT_INDEX)
            .find(|index| !reserved.contains(&(prefix, *index)) && check(unit, prefix, *index).0);
        match found {
            Some(index) => {
                reserved.insert((prefix, index));
                result.index_map.insert(unit.key(), index);
            }
            None => {
                return Err(IndexAllocationError::NoFreeIndex {
                    unit_key: unit.unit_key.clone(),
                    is_input: unit.is_input,
                })
            }
        }
    }
    Ok(result)
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genomic::cortical_area::{
        CorticalAreaDimensions, CustomCorticalType, IOCorticalAreaConfigurationFlag,
    };

    fn io_area(is_input: bool, group: u16, x: i32) -> CorticalArea {
        let id = IOCorticalAreaConfigurationFlag::Boolean.as_io_cortical_id(
            is_input,
            *b"abc",
            group.into(),
            0u8.into(),
        );
        let kind = if is_input {
            CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean)
        } else {
            CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean)
        };
        CorticalArea::new(
            id,
            group as u32,
            format!("io{group}"),
            CorticalAreaDimensions::new(2, 1, 1).unwrap(),
            (x, 5, 7).into(),
            kind,
        )
        .unwrap()
    }

    fn areas_of(list: Vec<CorticalArea>) -> HashMap<CorticalID, CorticalArea> {
        list.into_iter().map(|a| (a.cortical_id, a)).collect()
    }

    #[test]
    fn io_plate_assign_reuse_and_other_owner() {
        let mut areas = areas_of(vec![
            io_area(true, 1, 0),
            io_area(false, 2, 10),
            io_area(true, 3, 4),
        ]);
        let ids: Vec<CorticalID> = {
            let mut v: Vec<_> = areas.keys().copied().collect();
            v.sort_by_key(|i| i.as_base_64());
            v
        };
        let mut plates = IoPlateMap::new();
        let a = Uuid::now_v7().to_string();
        let b = Uuid::now_v7().to_string();
        let first =
            assign_io_areas(&mut plates, &mut areas, &a, "agent a", &ids[..1], None).unwrap();
        assert!(first.created);
        assert_eq!(
            plates[&first.plate_id].anchor,
            [10 + 2 + IO_PLATE_SLOT_SPACING, 5, 7]
        );
        let again =
            assign_io_areas(&mut plates, &mut areas, &a, "agent a2", &ids[1..2], None).unwrap();
        assert_eq!(again.plate_id, first.plate_id);
        assert!(!again.created && again.label_changed);
        assert_eq!(plates.len(), 1);
        assert_eq!(areas_of_plate(&areas, &first.plate_id).len(), 2);
        let other =
            assign_io_areas(&mut plates, &mut areas, &b, "agent b", &ids[2..], None).unwrap();
        assert_ne!(other.plate_id, first.plate_id);
        assert_eq!(
            plates[&other.plate_id].anchor[0],
            plates[&first.plate_id].anchor[0] + IO_PLATE_SLOT_SPACING
        );
        let err =
            assign_io_areas(&mut plates, &mut areas, &b, "agent b", &ids[..1], None).unwrap_err();
        assert_eq!(
            err,
            IoPlateError::OwnedByOther {
                area_id: ids[0].as_base_64(),
                owner: a.clone()
            }
        );
        assert!(err.to_string().contains(&a));
        assert!(matches!(
            assign_io_areas(&mut plates, &mut areas, "not-a-uuid", "x", &[], None),
            Err(IoPlateError::InvalidOwner(_))
        ));
    }

    #[test]
    fn io_plate_unlock_clears_membership_only() {
        let mut areas = areas_of(vec![io_area(true, 1, 0), io_area(false, 2, 10)]);
        let ids: Vec<CorticalID> = areas.keys().copied().collect();
        let mut plates = IoPlateMap::new();
        let a = Uuid::now_v7().to_string();
        let out = assign_io_areas(&mut plates, &mut areas, &a, "a", &ids, None).unwrap();
        let cleared = unlock_io_plate(&mut plates, &mut areas, &out.plate_id).unwrap();
        assert_eq!(cleared.len(), 2);
        assert!(plates.is_empty());
        assert_eq!(areas.len(), 2);
        assert!(areas.values().all(|x| raw_io_plate_id(x).is_none()));
        assert!(unlock_io_plate(&mut plates, &mut areas, &out.plate_id).is_err());
    }

    #[test]
    fn io_plate_missing_record_reads_unassigned() {
        let mut area = io_area(true, 1, 0);
        set_area_io_plate_id(&mut area, Some("no-such-plate")).unwrap();
        let plates = IoPlateMap::new();
        assert_eq!(raw_io_plate_id(&area), Some("no-such-plate"));
        assert_eq!(assigned_plate_id(&plates, &area), None);
    }

    #[test]
    fn io_plate_id_rejected_on_non_io_area() {
        let id = CorticalID::try_from_bytes(b"cvcustom").unwrap();
        let mut area = CorticalArea::new(
            id,
            9,
            "custom".to_string(),
            CorticalAreaDimensions::new(1, 1, 1).unwrap(),
            (0, 0, 0).into(),
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        )
        .unwrap();
        assert!(matches!(
            set_area_io_plate_id(&mut area, Some("p")),
            Err(IoPlateError::NotIoArea(_))
        ));
        let mut areas = areas_of(vec![area]);
        let mut plates = IoPlateMap::new();
        let owner = Uuid::now_v7().to_string();
        let cid = *areas.keys().next().unwrap();
        assert!(matches!(
            assign_io_areas(&mut plates, &mut areas, &owner, "x", &[cid], None),
            Err(IoPlateError::NotIoArea(_))
        ));
        assert!(plates.is_empty());
    }

    #[test]
    fn io_plate_first_anchor_with_no_io_areas_is_origin() {
        assert_eq!(next_anchor(&IoPlateMap::new(), &HashMap::new()), [0, 0, 0]);
    }

    #[test]
    fn io_plate_scope_filter_fails_open() {
        let mut areas = areas_of(vec![io_area(true, 1, 0), io_area(false, 2, 10)]);
        let ids: Vec<CorticalID> = areas.keys().copied().collect();
        let owner = Uuid::now_v7().to_string();
        let mut plates = IoPlateMap::new();
        let out = assign_io_areas(&mut plates, &mut areas, &owner, "a", &ids, Some("S")).unwrap();
        assert_eq!(
            plates[&out.plate_id].reservation_scope.as_deref(),
            Some("S")
        );
        // same scope keeps
        assert!(filter_io_plates_for_scope(&mut plates, &mut areas, Some("S")).is_empty());
        assert_eq!(areas_of_plate(&areas, &out.plate_id).len(), 2);
        // current scope missing drops
        let mut p2 = plates.clone();
        let mut a2 = areas.clone();
        assert_eq!(
            filter_io_plates_for_scope(&mut p2, &mut a2, None),
            vec![out.plate_id.clone()]
        );
        assert!(p2.is_empty() && a2.values().all(|a| raw_io_plate_id(a).is_none()));
        // plate scope missing drops
        let mut p3 = plates.clone();
        p3.get_mut(&out.plate_id).unwrap().reservation_scope = None;
        let mut a3 = areas.clone();
        assert_eq!(
            filter_io_plates_for_scope(&mut p3, &mut a3, Some("S")).len(),
            1
        );
        assert!(a3.values().all(|a| raw_io_plate_id(a).is_none()));
        // different scope drops; areas still exist
        assert_eq!(
            filter_io_plates_for_scope(&mut plates, &mut areas, Some("T")).len(),
            1
        );
        assert_eq!(areas.len(), 2);
        assert!(areas.values().all(|a| raw_io_plate_id(a).is_none()));
    }

    #[test]
    fn strip_ownership_clears_plates_and_membership() {
        let mut areas = areas_of(vec![io_area(true, 1, 0)]);
        let ids: Vec<CorticalID> = areas.keys().copied().collect();
        let mut plates = IoPlateMap::new();
        assign_io_areas(
            &mut plates,
            &mut areas,
            &Uuid::now_v7().to_string(),
            "a",
            &ids,
            None,
        )
        .unwrap();
        strip_io_plate_ownership(&mut plates, &mut areas);
        assert!(plates.is_empty());
        assert!(areas.values().all(|a| raw_io_plate_id(a).is_none()));
    }

    fn unit_id(is_input: bool, index: u16) -> CorticalID {
        IOCorticalAreaConfigurationFlag::Boolean.as_io_cortical_id(
            is_input,
            *b"srv",
            index.into(),
            0u8.into(),
        )
    }

    fn declared(local: u16, dims: (usize, usize, usize)) -> DeclaredIoUnit {
        DeclaredIoUnit {
            is_input: false,
            unit_key: "Servo".to_string(),
            local_index: local,
            sub_areas: vec![DeclaredIoSubArea {
                cortical_id: unit_id(false, local),
                dimensions: dims,
            }],
        }
    }

    fn existing(
        index: u16,
        on_plate: bool,
        in_use: bool,
        dims: (usize, usize, usize),
    ) -> ExistingIoArea {
        ExistingIoArea {
            cortical_id: unit_id(false, index),
            dimensions: dims,
            on_plate,
            in_use,
        }
    }

    #[test]
    fn index_key_round_trips() {
        let key = io_index_key(false, "Positional/Servo", 7);
        assert_eq!(key, "output/Positional/Servo/7");
        assert_eq!(
            parse_io_index_key(&key),
            Some((false, "Positional/Servo", 7))
        );
        assert_eq!(
            parse_io_index_key("input/Vision/0"),
            Some((true, "Vision", 0))
        );
        assert_eq!(parse_io_index_key("bogus/Vision/0"), None);
    }

    #[test]
    fn allocation_follows_persisted_declared_then_lowest_free() {
        let dims = (2, 1, 1);
        // Nothing exists: the declared indexes are used.
        let out = allocate_unit_indexes(
            &BTreeMap::new(),
            &[declared(0, dims), declared(1, dims)],
            &[],
        )
        .unwrap();
        assert_eq!(out.index_map["output/Servo/0"], 0);
        assert_eq!(out.index_map["output/Servo/1"], 1);
        // Index 0 is on another plate: (Servo,0) moves to the lowest free index, and declared
        // (Servo,1) keeps its own index even though 1 is the lowest free one.
        let out = allocate_unit_indexes(
            &BTreeMap::new(),
            &[declared(0, dims), declared(1, dims)],
            &[existing(0, true, false, dims)],
        )
        .unwrap();
        assert_eq!(out.index_map["output/Servo/1"], 1);
        assert_eq!(out.index_map["output/Servo/0"], 2);
        assert!(out.notices.is_empty());
        // A persisted answer wins over everything, even a free declared index.
        let mut persisted = BTreeMap::new();
        persisted.insert("output/Servo/0".to_string(), 5u16);
        let out = allocate_unit_indexes(&persisted, &[declared(0, dims)], &[]).unwrap();
        assert_eq!(out.index_map["output/Servo/0"], 5);
        // Unassigned and unused with matching dimensions is taken; in use is not.
        let out = allocate_unit_indexes(
            &BTreeMap::new(),
            &[declared(0, dims)],
            &[existing(0, false, false, dims)],
        )
        .unwrap();
        assert_eq!(out.index_map["output/Servo/0"], 0);
        let out = allocate_unit_indexes(
            &BTreeMap::new(),
            &[declared(0, dims)],
            &[existing(0, false, true, dims)],
        )
        .unwrap();
        assert_eq!(out.index_map["output/Servo/0"], 1);
        // Different dimensions: fresh index plus a notice.
        let out = allocate_unit_indexes(
            &BTreeMap::new(),
            &[declared(0, (4, 1, 1))],
            &[existing(0, false, false, dims)],
        )
        .unwrap();
        assert_eq!(out.index_map["output/Servo/0"], 1);
        assert_eq!(out.notices.len(), 1);
    }

    #[test]
    fn allocation_refuses_when_every_index_is_taken() {
        let dims = (2, 1, 1);
        let all: Vec<ExistingIoArea> = (0..=MAX_IO_UNIT_INDEX)
            .map(|i| existing(i, true, false, dims))
            .collect();
        let err = allocate_unit_indexes(&BTreeMap::new(), &[declared(0, dims)], &all).unwrap_err();
        assert_eq!(
            err,
            IndexAllocationError::NoFreeIndex {
                unit_key: "Servo".to_string(),
                is_input: false
            }
        );
        assert!(err.to_string().contains("65535"));
        // One free index left: found.
        let mut almost = all;
        almost.pop();
        let out = allocate_unit_indexes(&BTreeMap::new(), &[declared(0, dims)], &almost).unwrap();
        assert_eq!(out.index_map["output/Servo/0"], MAX_IO_UNIT_INDEX);
    }

    #[test]
    fn declared_local_index_is_exact_per_unit() {
        let mut map = BTreeMap::new();
        map.insert("input/Servo/0".to_string(), 5u16);
        map.insert("input/Vision/2".to_string(), 5u16);
        map.insert("output/PositionalServo/5".to_string(), 5u16);
        let servo = crate::genomic::SensoryCorticalUnit::Servo.get_cortical_id_unit_reference();
        let vision = crate::genomic::SensoryCorticalUnit::Vision.get_cortical_id_unit_reference();
        let mk = |is_in: bool, r: [u8; 3], idx: u16| {
            CorticalID::try_from_bytes(&[
                if is_in { b'i' } else { b'o' },
                r[0],
                r[1],
                r[2],
                0,
                0,
                idx.to_le_bytes()[0],
                idx.to_le_bytes()[1],
            ])
            .unwrap()
        };
        assert_eq!(declared_local_index(&map, &mk(true, servo, 5)), Some(0));
        assert_eq!(declared_local_index(&map, &mk(true, vision, 5)), Some(2));
        let pos =
            crate::genomic::MotorCorticalUnit::PositionalServo.get_cortical_id_unit_reference();
        assert_eq!(declared_local_index(&map, &mk(false, pos, 5)), None);
        assert_eq!(declared_local_index(&map, &mk(true, vision, 4)), None);
        assert_eq!(unit_key_id_prefix(true, "NoSuchUnit"), None);
    }

    #[test]
    fn plate_index_map_serializes_only_when_set_and_goes_with_the_plate() {
        let mut areas = areas_of(vec![io_area(true, 1, 0)]);
        let ids: Vec<CorticalID> = areas.keys().copied().collect();
        let mut plates = IoPlateMap::new();
        let out = assign_io_areas(
            &mut plates,
            &mut areas,
            &Uuid::now_v7().to_string(),
            "a",
            &ids,
            None,
        )
        .unwrap();
        let json = serde_json::to_value(&plates[&out.plate_id]).unwrap();
        assert!(json.get("index_map").is_none());
        plates
            .get_mut(&out.plate_id)
            .unwrap()
            .index_map
            .insert("input/Vision/0".to_string(), 3);
        let json = serde_json::to_value(&plates[&out.plate_id]).unwrap();
        assert_eq!(json["index_map"]["input/Vision/0"], 3);
        let back: IoPlate = serde_json::from_value(json).unwrap();
        assert_eq!(back.index_map["input/Vision/0"], 3);
        unlock_io_plate(&mut plates, &mut areas, &out.plate_id).unwrap();
        assert!(plates.is_empty(), "the map goes with the record");
    }

    fn wire(areas: &mut HashMap<CorticalID, CorticalArea>, src: CorticalID, dst: CorticalID) {
        let area = areas.get_mut(&src).unwrap();
        let entry = area
            .properties
            .entry("cortical_mapping_dst".to_string())
            .or_insert_with(|| serde_json::json!({}));
        entry.as_object_mut().unwrap().insert(
            dst.as_base_64(),
            serde_json::json!([{"morphology_id": "x"}]),
        );
    }

    #[test]
    fn strip_unwires_only_areas_that_carried_a_plate() {
        let mut areas = areas_of(vec![
            io_area(true, 1, 0),
            io_area(false, 2, 10),
            io_area(true, 3, 20),
        ]);
        let mut ids: Vec<CorticalID> = areas.keys().copied().collect();
        ids.sort_by_key(|i| i.as_base_64());
        let (plated, free, other) = (ids[0], ids[1], ids[2]);
        // plated -> free, other -> plated, free -> other
        wire(&mut areas, plated, free);
        wire(&mut areas, other, plated);
        wire(&mut areas, free, other);
        set_area_io_plate_id(areas.get_mut(&plated).unwrap(), Some("guest")).unwrap();
        let mut plates = IoPlateMap::new();
        let removed = strip_io_plate_ownership(&mut plates, &mut areas);
        assert_eq!(removed.len(), 2);
        assert!(!areas[&plated]
            .properties
            .contains_key("cortical_mapping_dst"));
        assert!(!areas[&other]
            .properties
            .contains_key("cortical_mapping_dst"));
        assert!(
            areas[&free].properties["cortical_mapping_dst"]
                .as_object()
                .unwrap()
                .contains_key(&other.as_base_64()),
            "wiring between never-plated areas stays"
        );
    }

    #[test]
    fn scope_filter_collect_reports_cleared_areas() {
        let mut areas = areas_of(vec![io_area(true, 1, 0), io_area(false, 2, 10)]);
        let ids: Vec<CorticalID> = areas.keys().copied().collect();
        let mut plates = IoPlateMap::new();
        assign_io_areas(
            &mut plates,
            &mut areas,
            &Uuid::now_v7().to_string(),
            "a",
            &ids[..1],
            Some("S"),
        )
        .unwrap();
        let (dropped, cleared) =
            filter_io_plates_for_scope_collect(&mut plates, &mut areas, Some("T"));
        assert_eq!(dropped.len(), 1);
        assert_eq!(cleared, vec![ids[0]]);
    }
}
