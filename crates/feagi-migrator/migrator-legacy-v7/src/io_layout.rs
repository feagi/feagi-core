//! Which of the two ID layouts a genome was written in. The old core moved the area number from
//! byte 6 into the flags and left the files as they were, and an ID alone does not tell. All sensor
//! and motor IDs of a genome together do, as a genome has one layout throughout.

use crate::io_ids::{IdLayout, unit_from_code};
use core::fmt;
use feagi_io_units::Unit;
use std::collections::{BTreeMap, BTreeSet};

/// The length of an old ID
const ID_BYTES: usize = 8;

/// The direction bytes of sensor and motor IDs
const DIRECTIONS: [u8; 2] = *b"io";

/// A group this high is a real one only with at least as many units of the kind. Below that it is
/// the earlier layout's group, read two bytes wide
const HIGH_GROUP: u16 = 256;

/// The coding numbers, in flag bits 0 to 3, that the areas of some units had
const UNSIGNED_PERCENTAGE: u8 = 1;
const SIGNED_PERCENTAGE: u8 = 5;
const GAZE_CENTRE: u8 = 2;
const GRID: u8 = 10;

/// What told the layout of a genome, or why nothing did.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FoundLayout {
    /// Every ID has group 0 and area 0 in both layouts, so both read the same
    NothingToDecide,
    /// An area cannot be what it says in the other layout
    OtherLayoutRuledOut(IdLayout),
    /// A group of 256 or more without that many units of the kind: the earlier layout
    HighGroup,
    /// In this layout, units with several areas lack fewer of them
    FewerAreasMissing {
        layout: IdLayout,
        missing: usize,
        other_missing: usize,
    },
    Undecided(Undecided),
}

/// Why the layout of a genome could not be found.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Undecided {
    /// In both layouts some area cannot be what it says
    NeitherLayoutFits,
    /// A high group says earlier, and an area cannot be what it says there
    SignsContradict,
    /// Both layouts lack the same number of areas
    SameAreasMissing(usize),
}

impl FoundLayout {
    /// The layout to read the genome's IDs in. Today's where the two read the same or nothing decides
    pub const fn layout(self) -> IdLayout {
        match self {
            Self::OtherLayoutRuledOut(layout) | Self::FewerAreasMissing { layout, .. } => layout,
            Self::HighGroup => IdLayout::Earlier,
            Self::NothingToDecide | Self::Undecided(_) => IdLayout::Today,
        }
    }
}

/// Why the bytes given are not the ID of a sensor or a motor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    NotEightBytes {
        length: usize,
    },
    /// The first byte is neither of the two directions
    WrongDirection(u8),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotEightBytes { length } => write!(f, "an old ID has {ID_BYTES} bytes, not {length}"),
            Self::WrongDirection(byte) => write!(f, "the direction byte {byte} is neither sensor nor motor"),
        }
    }
}

impl core::error::Error for LayoutError {}

/// The layout of a genome, from all its sensor and motor IDs.
///
/// An ID of a unit that does not exist counts as a unit of one area, and is refused later, when it
/// is read with `unit_area_from_id`.
pub fn find_layout<I: AsRef<[u8]>>(ids: &[I]) -> Result<FoundLayout, LayoutError> {
    let ids = ids.iter().map(|id| checked(id.as_ref())).collect::<Result<Vec<_>, _>>()?;

    // 1. Nothing to decide
    if ids
        .iter()
        .all(|&[.., flags_low, _, byte_six, byte_seven]| flags_low >> 4 == 0 && byte_six == 0 && byte_seven == 0)
    {
        return Ok(FoundLayout::NothingToDecide);
    }

    // 2. A layout is out if an area cannot be what it says there
    let today = missing_areas(&ids, IdLayout::Today);
    let earlier = missing_areas(&ids, IdLayout::Earlier);
    let high = has_high_group(&ids);
    let (today, earlier) = match (today, earlier) {
        (None, None) => return Ok(FoundLayout::Undecided(Undecided::NeitherLayoutFits)),
        (Some(_), None) if high => return Ok(FoundLayout::Undecided(Undecided::SignsContradict)),
        (Some(_), None) => return Ok(FoundLayout::OtherLayoutRuledOut(IdLayout::Today)),
        (None, Some(_)) => return Ok(FoundLayout::OtherLayoutRuledOut(IdLayout::Earlier)),
        (Some(today), Some(earlier)) => (today, earlier),
    };

    // 3. A group that today's layout cannot mean
    if high {
        return Ok(FoundLayout::HighGroup);
    }

    // 4 and 5. The layout in which the units are more complete, if either is
    Ok(match earlier.cmp(&today) {
        core::cmp::Ordering::Less => FoundLayout::FewerAreasMissing {
            layout: IdLayout::Earlier,
            missing: earlier,
            other_missing: today,
        },
        core::cmp::Ordering::Greater => FoundLayout::FewerAreasMissing {
            layout: IdLayout::Today,
            missing: today,
            other_missing: earlier,
        },
        core::cmp::Ordering::Equal => FoundLayout::Undecided(Undecided::SameAreasMissing(today)),
    })
}

fn checked(id: &[u8]) -> Result<[u8; ID_BYTES], LayoutError> {
    let id: [u8; ID_BYTES] = id.try_into().map_err(|_| LayoutError::NotEightBytes { length: id.len() })?;
    if !DIRECTIONS.contains(&id[0]) {
        return Err(LayoutError::WrongDirection(id[0]));
    }
    Ok(id)
}

/// The direction and the three letters: what tells one kind of unit from another
fn kind(id: [u8; ID_BYTES]) -> [u8; 4] {
    [id[0], id[1], id[2], id[3]]
}

/// How many areas the units of this genome lack, read in this layout. None if an area cannot be
/// what it says there
fn missing_areas(ids: &[[u8; ID_BYTES]], layout: IdLayout) -> Option<usize> {
    // The areas seen of each unit that has several, and how many it has
    let mut units: BTreeMap<([u8; 4], u16), (usize, BTreeSet<u8>)> = BTreeMap::new();
    for &id in ids {
        let [direction, c0, c1, c2, flags_low, flags_high, byte_six, byte_seven] = id;
        let (area, group) = match layout {
            IdLayout::Today => (flags_low >> 4, u16::from_le_bytes([byte_six, byte_seven])),
            // The coding takes the whole low byte, so no area number is left in the flags
            IdLayout::Earlier if flags_low >> 4 != 0 => return None,
            IdLayout::Earlier => (byte_six, u16::from(byte_seven)),
        };
        let unit = unit_from_code(direction, [c0, c1, c2]);
        let areas = unit.map_or(1, |unit| unit.definition().areas.len());
        let incremental = flags_high & 1 != 0;
        if usize::from(area) >= areas || !area_can_have(unit, area, flags_low & 0xF, incremental) {
            return None;
        }
        if areas > 1 {
            units.entry((kind(id), group)).or_insert_with(|| (areas, BTreeSet::new())).1.insert(area);
        }
    }
    Some(units.values().map(|(areas, seen)| areas - seen.len()).sum())
}

/// Whether this area of the unit ever had this coding. The speed and position areas of a servo were
/// signed once, and its first area could be incremental. Units not named here say nothing by their coding
fn area_can_have(unit: Option<Unit>, area: u8, coding: u8, incremental: bool) -> bool {
    use feagi_io_units::{MotorUnit, SensorUnit};
    match unit {
        Some(Unit::Motor(MotorUnit::PositionalServo)) => {
            let either_sign = coding == UNSIGNED_PERCENTAGE || coding == SIGNED_PERCENTAGE;
            match area {
                0 => either_sign,
                1 => either_sign && incremental,
                _ => coding == UNSIGNED_PERCENTAGE && !incremental,
            }
        }
        Some(Unit::Motor(MotorUnit::Gaze)) => coding == if area == 0 { GAZE_CENTRE } else { UNSIGNED_PERCENTAGE },
        Some(Unit::Sensor(SensorUnit::MidiInput) | Unit::Motor(MotorUnit::MidiOutput)) => {
            coding == if area == 0 { GRID } else { UNSIGNED_PERCENTAGE }
        }
        _ => true,
    }
}

/// Whether some kind of unit has a group of 256 or more, as today's layout reads it, without
/// having that many groups
fn has_high_group(ids: &[[u8; ID_BYTES]]) -> bool {
    let mut groups: BTreeMap<[u8; 4], BTreeSet<u16>> = BTreeMap::new();
    for &id in ids {
        groups.entry(kind(id)).or_default().insert(u16::from_le_bytes([id[6], id[7]]));
    }
    groups
        .values()
        .any(|groups| groups.len() < usize::from(HIGH_GROUP) && groups.last().is_some_and(|&highest| highest >= HIGH_GROUP))
}
