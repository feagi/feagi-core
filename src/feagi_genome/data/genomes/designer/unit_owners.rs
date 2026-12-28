//! Which connecting program owns which sensor and motor areas. Owned areas are locked against being deleted, resized or moved
//! to another group by hand, until the owner is forgotten. Registrations will make the records, which is why most of this has
//! no caller yet

use super::units::area_size;
use super::GenomeDesigner;
use crate::basis::feagi_id::feagi_id;
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::{Unit, MAX_AREAS};
use crate::feagi_io_units::CheckedUnit;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Text is not the hyphenated form of a UUID, or all of its bytes are zero
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Not a UUID, or a UUID of zeros only")]
pub struct NotAnOwnerUuid;

fn refuse_zeros(bytes: [u8; 16]) -> Result<OwnerUuidBytes, NotAnOwnerUuid> {
    if bytes == [0; 16] {
        return Err(NotAnOwnerUuid);
    }
    Ok(OwnerUuidBytes(bytes))
}

feagi_id! {
    /// The lasting UUID of a program that owns areas, of any version. `Display` writes plain bytes: for texts and REST use
    /// [`OwnerUuidBytes::to_uuid_text`] and [`OwnerUuidBytes::from_uuid_text`]
    pub OwnerUuidBytes: 16,
    try_from = (NotAnOwnerUuid, refuse_zeros),
}

/// How long the text of a UUID with hyphens is
const UUID_TEXT_LENGTH: usize = 36;

impl OwnerUuidBytes {
    /// The usual text with hyphens, in lower case
    pub(in crate::feagi_genome) fn to_uuid_text(self) -> heapless::String<UUID_TEXT_LENGTH> {
        let mut buffer = [0; UUID_TEXT_LENGTH];
        let text = uuid::Uuid::from_bytes(*self.get_id_bytes()).hyphenated().encode_lower(&mut buffer);
        heapless::String::try_from(&*text).expect("a hyphenated UUID is 36 characters")
    }

    /// Reads the text with hyphens, in either case. No other way of writing a UUID is taken
    pub(in crate::feagi_genome) fn from_uuid_text(text: &str) -> Result<Self, NotAnOwnerUuid> {
        if text.len() != UUID_TEXT_LENGTH {
            return Err(NotAnOwnerUuid);
        }
        let uuid = uuid::Uuid::try_parse(text).map_err(|_| NotAnOwnerUuid)?;
        refuse_zeros(uuid.into_bytes())
    }
}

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

pub(in crate::feagi_genome) type OwnerRecords = HashMap<OwnerUuidBytes, OwnerRecord>;

/// How the areas in a genome compare with a unit that is asked for
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) enum UnitMatch {
    /// No area of this kind is in the group
    Nothing,
    /// Every area of the unit, with the asked coding, sizes and channels
    Fits(Vec<CorticalIdentifier>),
    /// Areas with the asked coding, of which some are missing or have another size or number of channels
    Differs(Vec<CorticalIdentifier>),
    /// Only areas with another coding, which makes it another unit
    OtherCoding(Vec<CorticalIdentifier>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Keeps the record of an owner, in the place of the one it had
    pub(in crate::feagi_genome) fn set_unit_owner(&mut self, owner: OwnerUuidBytes, record: OwnerRecord) {
        self.unit_owners.insert(owner, record);
    }

    /// Drops the record of an owner. Its areas and their connections stay. False if it had none
    pub(in crate::feagi_genome) fn forget_unit_owner(&mut self, owner: &OwnerUuidBytes) -> bool {
        self.unit_owners.remove(owner).is_some()
    }

    /// The owner's own unit of this kind that it asked for under this group, whichever group the unit is in
    pub(in crate::feagi_genome) fn own_unit(&self, owner: &OwnerUuidBytes, kind: Unit, asked_group: u16) -> Option<&OwnedUnit> {
        self.unit_owners.get(owner)?.units.iter().find(|unit| unit.kind == kind && unit.asked_group == asked_group)
    }

    pub(in crate::feagi_genome) fn owner_of(&self, area: &CorticalIdentifier) -> Option<OwnerUuidBytes> {
        self.unit_owners
            .iter()
            .find(|(_, record)| record.units.iter().any(|unit| unit.areas.contains(area)))
            .map(|(owner, _)| *owner)
    }

    /// Compares the unit with those areas of its kind and group that `counts` takes. Channels that aren't known can't be
    /// said to differ, as when a unit is created
    pub(in crate::feagi_genome) fn compare_unit(&self, asked: &CheckedUnit, counts: impl Fn(&CorticalIdentifier) -> bool) -> UnitMatch {
        let of_unit: Vec<_> = self
            .cortical_areas
            .iter()
            .filter(|(id, (area, _))| {
                counts(id) && area.unit_area.is_some_and(|there| there.unit() == asked.unit() && there.group() == asked.group())
            })
            .collect();
        if of_unit.is_empty() {
            return UnitMatch::Nothing;
        }
        let mut found = Vec::new();
        let mut is_complete = true;
        for new in asked.areas(0) {
            let wanted = new.unit_area();
            let same_place = of_unit.iter().find(|(_, (area, _))| area.unit_area.is_some_and(|there| there.occupies_same_place(&wanted)));
            let Some((id, (area, _))) = same_place else {
                is_complete = false;
                continue;
            };
            let channels = area.unit_area.and_then(|there| there.channels());
            is_complete &= area_size(area) == Some(new.size()) && (channels.is_none() || channels == wanted.channels());
            found.push(**id);
        }
        match (found.is_empty(), is_complete) {
            (true, _) => {
                let mut others: Vec<_> = of_unit.iter().map(|(id, _)| **id).collect();
                others.sort_by_key(|id| id.to_bytes());
                UnitMatch::OtherCoding(others)
            }
            (false, true) => UnitMatch::Fits(found),
            (false, false) => UnitMatch::Differs(found),
        }
    }
}
