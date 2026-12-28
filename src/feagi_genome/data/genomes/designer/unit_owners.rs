//! Which connecting program owns which sensor and motor areas. Owned areas are locked against being deleted, resized or moved
//! to another group by hand, until the owner is forgotten. Registrations will make the records, which is why most of this has
//! no caller yet

use super::units::area_size;
use super::GenomeDesigner;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::{NewArea, Unit, UnitArea, MAX_AREAS};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_io_units::CheckedUnit;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Most bytes of an owner's label
pub(in crate::feagi_genome) const OWNER_LABEL_BYTES: usize = 64;

/// What an owner calls itself. Only shown, never matched
pub(in crate::feagi_genome) type OwnerLabel = heapless::String<OWNER_LABEL_BYTES>;

/// The label of a name, cut at the last character that fits
pub(in crate::feagi_genome) fn owner_label(name: &str) -> OwnerLabel {
    let mut label = OwnerLabel::new();
    for character in name.chars() {
        if label.push(character).is_err() {
            break;
        }
    }
    label
}

/// One unit of an owner
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::feagi_genome) struct OwnedUnit {
    pub kind: Unit,
    /// The group the owner asked for, which is what its units are found by
    pub asked_group: u16,
    /// The group the unit is in
    pub group: u16,
    pub areas: heapless::Vec<CorticalIdentifier, MAX_AREAS>,
}

/// What the brain keeps of one owner
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct OwnerRecord {
    pub label: OwnerLabel,
    pub units: Vec<OwnedUnit>,
}

/// Why a brain can't keep a record
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(in crate::feagi_genome) enum WrongOwnerRecord {
    #[error("A unit has no cortical area")]
    NoAreas,
    #[error("Cortical area {0} does not exist")]
    AreaMissing(CorticalIdentifier),
    #[error("Cortical area {0} is not of a sensor or motor unit")]
    NotOfAUnit(CorticalIdentifier),
    #[error("Cortical area {0} is of another kind of unit")]
    OtherKind(CorticalIdentifier),
    #[error("Cortical area {0} is in another group")]
    OtherGroup(CorticalIdentifier),
    #[error("Cortical area {0} would have more than one owner")]
    AreaOwnedTwice(CorticalIdentifier),
    #[error("A unit is listed twice")]
    UnitListedTwice,
}

/// What a record has to be, when it is set and when it is loaded. `unit_area_of` gives None for an area that does not exist,
/// and `is_owned_by_another` says whether another owner has it
pub(in crate::feagi_genome) fn check_owner_record(
    record: &OwnerRecord,
    unit_area_of: impl Fn(&CorticalIdentifier) -> Option<Option<UnitArea>>,
    is_owned_by_another: impl Fn(&CorticalIdentifier) -> bool,
) -> Result<(), WrongOwnerRecord> {
    use WrongOwnerRecord as Wrong;
    let mut units = HashSet::new();
    let mut areas = HashSet::new();
    for unit in &record.units {
        if !units.insert((unit.kind, unit.asked_group)) {
            return Err(Wrong::UnitListedTwice);
        }
        if unit.areas.is_empty() {
            return Err(Wrong::NoAreas);
        }
        for id in &unit.areas {
            let area = unit_area_of(id).ok_or(Wrong::AreaMissing(*id))?.ok_or(Wrong::NotOfAUnit(*id))?;
            if area.unit() != unit.kind {
                return Err(Wrong::OtherKind(*id));
            }
            if area.group() != unit.group {
                return Err(Wrong::OtherGroup(*id));
            }
            if !areas.insert(*id) || is_owned_by_another(id) {
                return Err(Wrong::AreaOwnedTwice(*id));
            }
        }
    }
    Ok(())
}

pub(in crate::feagi_genome) type OwnerRecords = HashMap<AgentUuidBytes, OwnerRecord>;

/// What a genome has of a unit that is asked for, in its group
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) enum UnitFound {
    /// No area of this kind is in the group
    Nothing,
    /// There are areas of this kind in the group, and none of them was to be counted
    LeftOut,
    /// Only areas with another coding
    OtherCodingOnly,
    /// Every area of the unit, with the asked coding, sizes and channels
    Fits(Vec<CorticalIdentifier>),
    /// Areas with the asked coding, of which some are missing or have another size or number of channels
    Differs(Vec<CorticalIdentifier>),
    /// Every area of the unit with the asked coding and size, but an area doesn't know its number of channels and its size
    /// allows others than the one asked for. The whole size is the one asked for, so a registration takes it and writes the
    /// number into the area, as design 107 D says
    ChannelsNotTold(Vec<CorticalIdentifier>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) struct UnitMatch {
    pub found: UnitFound,
    /// The areas of the unit in the group that have another coding, which makes them part of another unit
    pub other_coding: Vec<CorticalIdentifier>,
}

/// The size asked for, and the number of channels if the area knows its own
pub(super) fn area_fits<FIQ: FeagiIndexQuantization>(
    area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>,
    new: &NewArea,
) -> bool {
    let channels = area.unit_area.and_then(|there| there.channels());
    area_size(area) == Some(new.size()) && channels.is_none_or(|channels| Some(channels) == new.unit_area().channels())
}

/// Who asks to change areas. The owner's own areas are not locked against it, nor are areas in use by the sessions that
/// will have ended when it is done
#[derive(Debug, Clone, Copy)]
pub(super) struct Locks<'a> {
    /// The numbers of the questions whose areas are released first
    pub ending: &'a [u32],
    pub owner: Option<AgentUuidBytes>,
}

impl Locks<'_> {
    /// A person: every owned and every used area is locked
    pub const BY_HAND: Self = Self { ending: &[], owner: None };
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Whether an owner other than this one has the area
    pub(super) fn is_owned_by_another(&self, area: &CorticalIdentifier, owner: Option<AgentUuidBytes>) -> bool {
        self.owner_of(area).is_some_and(|other| Some(other) != owner)
    }

    /// Keeps the record of an owner, in the place of the one it had. A record the brain can't keep changes nothing
    pub(in crate::feagi_genome) fn set_unit_owner(&mut self, owner: AgentUuidBytes, record: OwnerRecord) -> Result<(), WrongOwnerRecord> {
        check_owner_record(
            &record,
            |id| self.cortical_areas.get(id).map(|(area, _)| area.unit_area),
            |id| self.owner_of(id).is_some_and(|other| other != owner),
        )?;
        self.unit_owners.insert(owner, record);
        Ok(())
    }

    /// Drops the record of an owner. Its areas and their connections stay. False if it had none
    pub(in crate::feagi_genome) fn forget_unit_owner(&mut self, owner: &AgentUuidBytes) -> bool {
        self.unit_owners.remove(owner).is_some()
    }

    /// The owner's own unit of this kind that it asked for under this group, whichever group the unit is in
    pub(in crate::feagi_genome) fn own_unit(&self, owner: &AgentUuidBytes, kind: Unit, asked_group: u16) -> Option<&OwnedUnit> {
        self.unit_owners.get(owner)?.units.iter().find(|unit| unit.kind == kind && unit.asked_group == asked_group)
    }

    pub(in crate::feagi_genome) fn owner_of(&self, area: &CorticalIdentifier) -> Option<AgentUuidBytes> {
        self.unit_owners
            .iter()
            .find(|(_, record)| record.units.iter().any(|unit| unit.areas.contains(area)))
            .map(|(owner, _)| *owner)
    }

    /// Compares the unit with those areas of its kind and group that `counts` takes
    pub(in crate::feagi_genome) fn compare_unit(&self, asked: &CheckedUnit, counts: impl Fn(&CorticalIdentifier) -> bool) -> UnitMatch {
        let there: Vec<_> = self
            .cortical_areas
            .iter()
            .filter(|(_, (area, _))| area.unit_area.is_some_and(|there| there.unit() == asked.unit() && there.group() == asked.group()))
            .collect();
        let of_unit: Vec<_> = there.iter().copied().filter(|(id, _)| counts(id)).collect();
        if of_unit.is_empty() {
            let found = if there.is_empty() { UnitFound::Nothing } else { UnitFound::LeftOut };
            return UnitMatch { found, other_coding: Vec::new() };
        }
        let mut matching = Vec::new();
        let (mut is_complete, mut are_channels_told) = (true, true);
        for new in asked.areas(0) {
            let wanted = new.unit_area();
            let same_place = of_unit.iter().find(|(_, (area, _))| area.unit_area.is_some_and(|there| there.occupies_same_place(&wanted)));
            let Some((id, (area, _))) = same_place else {
                is_complete = false;
                continue;
            };
            is_complete &= area_fits(area, &new);
            if area.unit_area.and_then(|there| there.channels()).is_none() {
                are_channels_told &= !asked.width_allows_other_channels(wanted.area());
            }
            matching.push(**id);
        }
        let mut other_coding: Vec<CorticalIdentifier> = of_unit.iter().map(|(id, _)| **id).filter(|id| !matching.contains(id)).collect();
        other_coding.sort_by_key(|id| id.to_bytes());
        let found = match (matching.is_empty(), is_complete, are_channels_told) {
            (true, ..) => UnitFound::OtherCodingOnly,
            (false, false, _) => UnitFound::Differs(matching),
            (false, true, false) => UnitFound::ChannelsNotTold(matching),
            (false, true, true) => UnitFound::Fits(matching),
        };
        UnitMatch { found, other_coding }
    }
}
