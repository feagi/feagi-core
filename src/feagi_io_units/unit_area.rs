//! What a sensor or motor area is for, kept with the area in the genome.

use crate::feagi_io_units::coding::AreaCoding;
use crate::feagi_io_units::definition::UnitDefinition;
use crate::feagi_io_units::motors::MotorUnit;
use crate::feagi_io_units::sensors::SensorUnit;
use core::fmt;
use core::num::NonZeroU16;
use serde::{Deserialize, Serialize};

/// A sensor or a motor.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unit {
    Sensor(SensorUnit),
    Motor(MotorUnit),
}

impl Unit {
    /// The table entry of the unit.
    pub const fn definition(self) -> &'static UnitDefinition {
        match self {
            Self::Sensor(unit) => unit.definition(),
            Self::Motor(unit) => unit.definition(),
        }
    }
}

/// Which unit an area belongs to, and what only sensors have.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnitAreaRole {
    Sensor { unit: SensorUnit, hold_last_frame: bool },
    Motor { unit: MotorUnit },
}

impl UnitAreaRole {
    /// The unit, whether sensor or motor.
    pub const fn unit(self) -> Unit {
        match self {
            Self::Sensor { unit, .. } => Unit::Sensor(unit),
            Self::Motor { unit } => Unit::Motor(unit),
        }
    }
}

/// The unit has no area with this number.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnitAreaError {
    NoSuchArea { unit: Unit, area: u8, areas_of_unit: u8 },
}

impl fmt::Display for UnitAreaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchArea { area, areas_of_unit, .. } => write!(f, "the unit has no area {area}, it has {areas_of_unit}"),
        }
    }
}

impl core::error::Error for UnitAreaError {}

/// What a sensor or motor area is for
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "UnitAreaRaw")]
pub struct UnitArea {
    role: UnitAreaRole,
    /// Which area of the unit, such as 4 for the centre of Segmented Vision
    area: u8,
    /// Tells two units of the same kind apart
    group: u16,
    /// None if the genome does not say
    channels: Option<NonZeroU16>,
    coding: AreaCoding,
}

/// The saved form of a `UnitArea`, checked when it is read.
#[derive(Deserialize)]
struct UnitAreaRaw {
    role: UnitAreaRole,
    area: u8,
    group: u16,
    channels: Option<NonZeroU16>,
    coding: AreaCoding,
}

impl TryFrom<UnitAreaRaw> for UnitArea {
    type Error = UnitAreaError;

    fn try_from(raw: UnitAreaRaw) -> Result<Self, Self::Error> {
        Self::new(raw.role, raw.area, raw.group, raw.channels, raw.coding)
    }
}

impl UnitArea {
    /// Only checks that the unit has this area. The coding is not checked against the table,
    /// because old genomes hold codings that a unit no longer allows. A sensor of changes never
    /// holds its last frame, whatever `role` says: old genomes hold that too.
    pub fn new(role: UnitAreaRole, area: u8, group: u16, channels: Option<NonZeroU16>, coding: AreaCoding) -> Result<Self, UnitAreaError> {
        let unit = role.unit();
        let areas = unit.definition().areas;
        if usize::from(area) >= areas.len() {
            return Err(UnitAreaError::NoSuchArea {
                unit,
                area,
                areas_of_unit: areas.len() as u8,
            });
        }
        let role = match role {
            UnitAreaRole::Sensor { unit, .. } if coding.is_change() => UnitAreaRole::Sensor { unit, hold_last_frame: false },
            role => role,
        };
        Ok(Self {
            role,
            area,
            group,
            channels,
            coding,
        })
    }

    pub const fn role(&self) -> UnitAreaRole {
        self.role
    }

    pub const fn unit(&self) -> Unit {
        self.role.unit()
    }

    pub const fn area(&self) -> u8 {
        self.area
    }

    pub const fn group(&self) -> u16 {
        self.group
    }

    pub const fn channels(&self) -> Option<NonZeroU16> {
        self.channels
    }

    pub const fn coding(&self) -> AreaCoding {
        self.coding
    }

    /// Whether the values say what changed since the last frame, so that two of them add up.
    pub const fn is_change(&self) -> bool {
        self.coding.is_change()
    }

    /// Whether this area keeps its last frame. Always false for motors.
    pub const fn hold_last_frame(&self) -> bool {
        match self.role {
            UnitAreaRole::Sensor { hold_last_frame, .. } => hold_last_frame,
            UnitAreaRole::Motor { .. } => false,
        }
    }

    /// The place the area takes in a genome: unit, area, group and coding. Holding the last
    /// frame and the number of channels do not count. No two areas of a genome share one.
    pub fn place(&self) -> (Unit, u8, u16, AreaCoding) {
        (self.unit(), self.area, self.group, self.coding)
    }

    /// Whether two areas take the same place in a genome.
    pub fn occupies_same_place(&self, other: &Self) -> bool {
        self.place() == other.place()
    }
}
