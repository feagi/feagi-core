//! IO plates: which sensor and motor areas each agent holds.
//!
//! An agent, known by its UUIDv7, owns at most one plate. The plate holds the ids of its areas. A sensor or motor area on no plate
//! is unassigned. The anchor is where viewers lay the plate out, the areas themselves never move.
//!
//! Each agent numbers its own units from any index. Where that index is taken, the plate keeps which group of the unit it was given
//! instead, and the agent goes on addressing the device by its own index.
//!
//! Everything here is pure: nothing reads or changes a genome or a connectome.

use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_io_units::{Unit, UnitArea};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Distance along x between the anchors of plates, and from the sensor and motor areas to the first plate
pub const IO_PLATE_SLOT_SPACING: i64 = 100;

/// Largest group a unit can have
pub const MAX_IO_UNIT_INDEX: u16 = u16::MAX;

/// Which group of a unit stands for the index an agent declared
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoIndexEntry {
    pub unit: Unit,
    pub declared: u16,
    pub assigned: u16,
}

/// The plate of one agent
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPlate {
    pub id: Uuid,
    pub owner: Uuid,
    /// The name of the agent
    pub label: String,
    pub anchor: [i64; 3],
    /// Where the reservation was made. A plate is dropped when it is loaded anywhere else
    pub reservation_scope: Option<String>,
    /// Goes away with the plate
    pub index_map: Vec<IoIndexEntry>,
    /// Sorted by their text, without repeats
    members: Vec<CorticalIdentifier>,
}

impl IoPlate {
    pub fn members(&self) -> &[CorticalIdentifier] {
        &self.members
    }

    /// The index the agent declared for a group of a unit, if it was given another
    pub fn declared_index(&self, unit: Unit, group: u16) -> Option<u16> {
        self.index_map
            .iter()
            .find(|entry| entry.unit == unit && entry.assigned == group && entry.declared != group)
            .map(|entry| entry.declared)
    }
}

/// Why a plate operation was refused. Nothing was changed
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IoPlateError {
    #[error("Owner agent uuid {0} is not a UUIDv7")]
    InvalidOwner(Uuid),
    #[error("Cortical area {0} does not exist")]
    UnknownArea(CorticalIdentifier),
    #[error("Cortical area {0} is not a sensor or motor area and cannot be on a plate")]
    NotIoArea(CorticalIdentifier),
    #[error("Cortical area {area} already sits on the plate of agent {owner}")]
    OwnedByOther { area: CorticalIdentifier, owner: Uuid },
    #[error("Plate {0} does not exist")]
    UnknownPlate(Uuid),
}

pub fn is_io_area(area: &CorticalIdentifier) -> bool {
    matches!(area, CorticalIdentifier::Sensor(_) | CorticalIdentifier::Motor(_))
}

/// The anchor of the first plate: past the sensor and motor areas, each given as its position and width
pub fn first_anchor(io_areas: impl IntoIterator<Item = ([i64; 3], u32)>) -> [i64; 3] {
    io_areas
        .into_iter()
        .map(|([x, y, z], width)| (x.saturating_add(i64::from(width)), y, z))
        .reduce(|a, b| (a.0.max(b.0), a.1.min(b.1), a.2.min(b.2)))
        .map_or([0, 0, 0], |(x, y, z)| [x.saturating_add(IO_PLATE_SLOT_SPACING), y, z])
}

/// What an assignment did
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssignOutcome {
    pub plate_id: Uuid,
    pub created: bool,
    pub label_changed: bool,
}

/// All plates of a genome
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoPlates {
    /// In the order of their ids
    plates: Vec<IoPlate>,
}

impl IoPlates {
    pub fn iter(&self) -> impl Iterator<Item = &IoPlate> {
        self.plates.iter()
    }

    pub fn len(&self) -> usize {
        self.plates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plates.is_empty()
    }

    pub fn get(&self, plate_id: Uuid) -> Option<&IoPlate> {
        self.plates.iter().find(|plate| plate.id == plate_id)
    }

    pub fn of_owner(&self, owner: Uuid) -> Option<&IoPlate> {
        self.plates.iter().find(|plate| plate.owner == owner)
    }

    /// The plate an area is on. None if it is unassigned
    pub fn of_area(&self, area: &CorticalIdentifier) -> Option<&IoPlate> {
        self.plates.iter().find(|plate| plate.members.contains(area))
    }

    fn get_mut(&mut self, plate_id: Uuid) -> Result<&mut IoPlate, IoPlateError> {
        self.plates
            .iter_mut()
            .find(|plate| plate.id == plate_id)
            .ok_or(IoPlateError::UnknownPlate(plate_id))
    }

    /// Puts areas on the plate of `owner`, making the plate if the owner has none. `new_plate_id` and `new_anchor` are those of a
    /// plate made now, except that the anchor of any plate after the first follows the last one. An existing plate keeps its id and
    /// anchor, and takes the label and scope given. All is checked before anything is changed
    #[allow(clippy::too_many_arguments)]
    pub fn assign(
        &mut self,
        owner: Uuid,
        label: &str,
        areas: &[CorticalIdentifier],
        exists: impl Fn(&CorticalIdentifier) -> bool,
        current_scope: Option<&str>,
        new_plate_id: Uuid,
        new_anchor: [i64; 3],
    ) -> Result<AssignOutcome, IoPlateError> {
        if owner.get_version_num() != 7 {
            return Err(IoPlateError::InvalidOwner(owner));
        }
        for &area in areas {
            if !exists(&area) {
                return Err(IoPlateError::UnknownArea(area));
            }
            if !is_io_area(&area) {
                return Err(IoPlateError::NotIoArea(area));
            }
            if let Some(plate) = self.of_area(&area).filter(|plate| plate.owner != owner) {
                return Err(IoPlateError::OwnedByOther { area, owner: plate.owner });
            }
        }
        let (at, created, label_changed) = match self.plates.iter().position(|plate| plate.owner == owner) {
            Some(at) => (at, false, self.plates[at].label != label),
            None => {
                let anchor = self
                    .plates
                    .iter()
                    .max_by_key(|plate| (plate.anchor[0], plate.id))
                    .map_or(new_anchor, |last| {
                        let [x, y, z] = last.anchor;
                        [x.saturating_add(IO_PLATE_SLOT_SPACING), y, z]
                    });
                let at = self.plates.partition_point(|plate| plate.id < new_plate_id);
                let plate = IoPlate {
                    id: new_plate_id,
                    owner,
                    label: String::new(),
                    anchor,
                    reservation_scope: None,
                    index_map: Vec::new(),
                    members: Vec::new(),
                };
                self.plates.insert(at, plate);
                (at, true, false)
            }
        };
        let plate = &mut self.plates[at];
        plate.label = label.to_string();
        plate.reservation_scope = current_scope.map(str::to_string);
        plate.members.extend_from_slice(areas);
        plate.members.sort_by_cached_key(CorticalIdentifier::to_string);
        plate.members.dedup();
        Ok(AssignOutcome {
            plate_id: plate.id,
            created,
            label_changed,
        })
    }

    /// Removes a plate, and gives the areas that are unassigned by it
    pub fn unlock(&mut self, plate_id: Uuid) -> Result<Vec<CorticalIdentifier>, IoPlateError> {
        let at = self
            .plates
            .iter()
            .position(|plate| plate.id == plate_id)
            .ok_or(IoPlateError::UnknownPlate(plate_id))?;
        Ok(self.plates.remove(at).members)
    }

    pub fn move_plate(&mut self, plate_id: Uuid, anchor: [i64; 3]) -> Result<(), IoPlateError> {
        self.get_mut(plate_id)?.anchor = anchor;
        Ok(())
    }

    pub fn set_index_map(&mut self, plate_id: Uuid, index_map: Vec<IoIndexEntry>) -> Result<(), IoPlateError> {
        self.get_mut(plate_id)?.index_map = index_map;
        Ok(())
    }

    /// Takes an area off whichever plate it is on, such as when it is deleted
    pub fn remove_area(&mut self, area: &CorticalIdentifier) {
        for plate in &mut self.plates {
            plate.members.retain(|member| member != area);
        }
    }

    /// Drops every plate that was not provably reserved in `current_scope`: one with no scope, any if there is no current scope,
    /// and one of another scope. Gives the ids of the dropped plates and the areas that are unassigned by it
    pub fn filter_for_scope(&mut self, current_scope: Option<&str>) -> (Vec<Uuid>, Vec<CorticalIdentifier>) {
        let mut dropped = Vec::new();
        let mut cleared = Vec::new();
        self.plates.retain_mut(|plate| {
            let kept = current_scope.is_some() && plate.reservation_scope.as_deref() == current_scope;
            if !kept {
                dropped.push(plate.id);
                cleared.append(&mut plate.members);
            }
            kept
        });
        cleared.sort_by_cached_key(CorticalIdentifier::to_string);
        (dropped, cleared)
    }
}

//region Unit index allocation

/// One area of a unit an agent declares, with the size it asks for. Its group is not read, the index of the unit is
#[derive(Clone, Copy, Debug)]
pub struct DeclaredIoArea {
    pub unit_area: UnitArea,
    pub size: [u32; 3],
}

/// One unit and index an agent declares
#[derive(Clone, Debug)]
pub struct DeclaredIoUnit {
    pub unit: Unit,
    pub index: u16,
    pub areas: Vec<DeclaredIoArea>,
}

/// A sensor or motor area that exists, as far as allocation needs to know it
#[derive(Clone, Copy, Debug)]
pub struct ExistingIoArea {
    pub unit_area: UnitArea,
    pub size: [u32; 3],
    /// Whoever owns the plate
    pub on_plate: bool,
    /// A connected agent feeds or reads it
    pub in_use: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexAllocation {
    /// The whole index map of the plate, the kept entries included
    pub index_map: Vec<IoIndexEntry>,
    /// Messages for units that could not take their declared index because of a size
    pub notices: Vec<String>,
}

/// Allocation refused, nothing was changed
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexAllocationError {
    #[error("No free index left for {name} (indexes 0..={MAX_IO_UNIT_INDEX} are all taken or in use)", name = .unit.definition().name)]
    NoFreeIndex { unit: Unit },
}

/// Whether a unit can have a group, and if not, whether only sizes are in the way
enum Slot {
    Free,
    Taken,
    OtherSize,
}

fn slot(unit: &DeclaredIoUnit, held: Option<&Vec<&ExistingIoArea>>) -> Slot {
    let Some(held) = held else { return Slot::Free };
    if held.iter().any(|area| area.on_plate || area.in_use) {
        return Slot::Taken;
    }
    let differs = unit.areas.iter().any(|asked| {
        held.iter().any(|area| {
            area.unit_area.area() == asked.unit_area.area() && area.unit_area.coding() == asked.unit_area.coding() && area.size != asked.size
        })
    });
    if differs {
        Slot::OtherSize
    } else {
        Slot::Free
    }
}

/// Decides the group each declared unit and index gets on a plate. Per unit, in this order:
///
/// 1. the entry the plate already has (`kept`);
/// 2. the declared index, if no area of the unit is in that group, or every area there is unassigned and unused and those also
///    declared have the size asked for;
/// 3. the lowest such group.
///
/// All areas of a unit share its groups, whatever their coding. Declared indexes are all given out before any unit moves to another
pub fn allocate_unit_indexes(
    kept: &[IoIndexEntry],
    declared: &[DeclaredIoUnit],
    existing: &[ExistingIoArea],
) -> Result<IndexAllocation, IndexAllocationError> {
    let mut held: HashMap<(Unit, u16), Vec<&ExistingIoArea>> = HashMap::new();
    for area in existing {
        held.entry((area.unit_area.unit(), area.unit_area.group())).or_default().push(area);
    }
    let mut result = IndexAllocation {
        index_map: kept.to_vec(),
        notices: Vec::new(),
    };
    let mut reserved: HashSet<(Unit, u16)> = HashSet::new();
    let mut order: Vec<&DeclaredIoUnit> = declared.iter().filter(|unit| !unit.areas.is_empty()).collect();
    order.sort_by_key(|unit| (matches!(unit.unit, Unit::Sensor(_)), unit.unit.definition().name, unit.index));

    let mut pending = Vec::new();
    for unit in order {
        match kept.iter().find(|entry| entry.unit == unit.unit && entry.declared == unit.index) {
            Some(entry) => {
                reserved.insert((unit.unit, entry.assigned));
            }
            None => pending.push(unit),
        }
    }
    let mut moved = Vec::new();
    for unit in pending {
        let key = (unit.unit, unit.index);
        let found = slot(unit, held.get(&key));
        if matches!(found, Slot::Free) && reserved.insert(key) {
            result.index_map.push(IoIndexEntry {
                unit: unit.unit,
                declared: unit.index,
                assigned: unit.index,
            });
            continue;
        }
        if matches!(found, Slot::OtherSize) {
            result.notices.push(format!(
                "{} index {}: an unassigned area there has another size; the unit was given a fresh index",
                unit.unit.definition().name,
                unit.index
            ));
        }
        moved.push(unit);
    }
    for unit in moved {
        let assigned = (0..=MAX_IO_UNIT_INDEX)
            .find(|&group| {
                let key = (unit.unit, group);
                !reserved.contains(&key) && matches!(slot(unit, held.get(&key)), Slot::Free)
            })
            .ok_or(IndexAllocationError::NoFreeIndex { unit: unit.unit })?;
        reserved.insert((unit.unit, assigned));
        result.index_map.push(IoIndexEntry {
            unit: unit.unit,
            declared: unit.index,
            assigned,
        });
    }
    Ok(result)
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_io_units::{AreaCoding, Frames, MotorUnit, UnitAreaRole};

    const SERVO: Unit = Unit::Motor(MotorUnit::PositionalServo);
    const SIZE: [u32; 3] = [2, 1, 1];

    fn id(sensor: bool, number: u8) -> CorticalIdentifier {
        let mut bytes = [0; 8];
        bytes[0] = if sensor { 2 } else { 3 };
        bytes[7] = number;
        CorticalIdentifier::try_from_bytes(bytes).unwrap()
    }

    fn unit_area(group: u16) -> UnitArea {
        let role = UnitAreaRole::Motor {
            unit: MotorUnit::PositionalServo,
        };
        UnitArea::new(role, 0, group, None, AreaCoding::Picture { frames: Frames::Absolute }).unwrap()
    }

    fn declared(index: u16, size: [u32; 3]) -> DeclaredIoUnit {
        DeclaredIoUnit {
            unit: SERVO,
            index,
            areas: vec![DeclaredIoArea {
                unit_area: unit_area(index),
                size,
            }],
        }
    }

    fn existing(group: u16, on_plate: bool, in_use: bool) -> ExistingIoArea {
        ExistingIoArea {
            unit_area: unit_area(group),
            size: SIZE,
            on_plate,
            in_use,
        }
    }

    fn assigned(out: &IndexAllocation, index: u16) -> u16 {
        out.index_map.iter().find(|entry| entry.declared == index).unwrap().assigned
    }

    fn assign(plates: &mut IoPlates, owner: Uuid, label: &str, areas: &[CorticalIdentifier]) -> Result<AssignOutcome, IoPlateError> {
        plates.assign(owner, label, areas, |_| true, Some("S"), Uuid::now_v7(), [112, 5, 7])
    }

    #[test]
    fn assign_reuses_the_plate_and_refuses_another_owner() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let mut plates = IoPlates::default();
        let first = assign(&mut plates, a, "agent a", &[id(true, 1)]).unwrap();
        assert!(first.created);
        let again = assign(&mut plates, a, "agent a2", &[id(false, 2)]).unwrap();
        assert_eq!(again.plate_id, first.plate_id);
        assert!(!again.created && again.label_changed);
        assert_eq!(plates.get(first.plate_id).unwrap().members().len(), 2);
        let other = assign(&mut plates, b, "agent b", &[id(true, 3)]).unwrap();
        assert_eq!(plates.get(other.plate_id).unwrap().anchor, [112 + IO_PLATE_SLOT_SPACING, 5, 7]);
        assert_eq!(
            assign(&mut plates, b, "agent b", &[id(true, 1)]),
            Err(IoPlateError::OwnedByOther { area: id(true, 1), owner: a })
        );
        assert_eq!(assign(&mut plates, Uuid::nil(), "x", &[]), Err(IoPlateError::InvalidOwner(Uuid::nil())));
        let processing = CorticalIdentifier::try_from_bytes([1, 0, 0, 0, 0, 0, 0, 1]).unwrap();
        assert_eq!(assign(&mut plates, b, "agent b", &[processing]), Err(IoPlateError::NotIoArea(processing)));
        assert_eq!(plates.unlock(first.plate_id).unwrap().len(), 2);
        assert!(plates.of_area(&id(true, 1)).is_none());
        assert!(plates.unlock(first.plate_id).is_err());
    }

    #[test]
    fn first_anchor_is_past_the_io_areas() {
        assert_eq!(first_anchor([]), [0, 0, 0]);
        assert_eq!(first_anchor([([0, 5, 9], 2), ([10, 8, 7], 2)]), [12 + IO_PLATE_SLOT_SPACING, 5, 7]);
    }

    #[test]
    fn scope_filter_fails_open() {
        let mut plates = IoPlates::default();
        let out = assign(&mut plates, Uuid::now_v7(), "a", &[id(true, 1)]).unwrap();
        assert!(plates.filter_for_scope(Some("S")).0.is_empty());
        for current in [None, Some("T")] {
            let mut copy = plates.clone();
            assert_eq!(copy.filter_for_scope(current), (vec![out.plate_id], vec![id(true, 1)]));
            assert!(copy.is_empty());
        }
        plates.plates[0].reservation_scope = None;
        assert_eq!(plates.filter_for_scope(Some("S")).0, vec![out.plate_id]);
    }

    #[test]
    fn allocation_takes_the_stored_then_declared_then_lowest_free() {
        let both = [declared(0, SIZE), declared(1, SIZE)];
        let out = allocate_unit_indexes(&[], &both, &[]).unwrap();
        assert_eq!((assigned(&out, 0), assigned(&out, 1)), (0, 1));
        // Group 0 is on another plate: index 0 moves, and index 1 keeps its own though it is the lowest free
        let out = allocate_unit_indexes(&[], &both, &[existing(0, true, false)]).unwrap();
        assert_eq!((assigned(&out, 0), assigned(&out, 1)), (2, 1));
        assert!(out.notices.is_empty());
        let stored = [IoIndexEntry {
            unit: SERVO,
            declared: 0,
            assigned: 5,
        }];
        let out = allocate_unit_indexes(&stored, &[declared(0, SIZE)], &[]).unwrap();
        assert_eq!(out.index_map, stored);
    }

    #[test]
    fn allocation_reuses_only_an_unassigned_unused_area_of_the_same_size() {
        let taken = |area, size| {
            let out = allocate_unit_indexes(&[], &[declared(0, size)], &[area]).unwrap();
            (assigned(&out, 0), out.notices.len())
        };
        assert_eq!(taken(existing(0, false, false), SIZE), (0, 0));
        assert_eq!(taken(existing(0, false, true), SIZE), (1, 0));
        assert_eq!(taken(existing(0, false, false), [4, 1, 1]), (1, 1));
    }

    #[test]
    fn allocation_refuses_when_every_index_is_taken() {
        let mut all: Vec<ExistingIoArea> = (0..=MAX_IO_UNIT_INDEX).map(|group| existing(group, true, false)).collect();
        assert_eq!(
            allocate_unit_indexes(&[], &[declared(0, SIZE)], &all),
            Err(IndexAllocationError::NoFreeIndex { unit: SERVO })
        );
        all.pop();
        let out = allocate_unit_indexes(&[], &[declared(0, SIZE)], &all).unwrap();
        assert_eq!(assigned(&out, 0), MAX_IO_UNIT_INDEX);
    }

    #[test]
    fn index_map_answers_the_declared_index_and_goes_with_the_plate() {
        let mut plates = IoPlates::default();
        let out = assign(&mut plates, Uuid::now_v7(), "a", &[id(false, 1)]).unwrap();
        let map = vec![IoIndexEntry {
            unit: SERVO,
            declared: 0,
            assigned: 5,
        }];
        plates.set_index_map(out.plate_id, map).unwrap();
        let plate = plates.get(out.plate_id).unwrap();
        assert_eq!(plate.declared_index(SERVO, 5), Some(0));
        assert_eq!(plate.declared_index(SERVO, 4), None);
        let saved = serde_json::to_value(&plates).unwrap();
        assert_eq!(serde_json::from_value::<IoPlates>(saved).unwrap(), plates);
        plates.unlock(out.plate_id).unwrap();
        assert!(plates.is_empty());
    }
}
