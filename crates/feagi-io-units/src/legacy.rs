//! Reading the eight-byte IDs of the old core. This is the only place that knows them.

use crate::coding::{AreaCoding, Frames, Placement, PoseSchema, ValueCount};
use crate::motors::MotorUnit;
use crate::sensors::SensorUnit;
use crate::unit_area::{Unit, UnitArea, UnitAreaError, UnitAreaRole};
use core::fmt;
use core::num::NonZeroU16;

/// The direction byte of a sensor ID.
const SENSOR: u8 = b'i';
/// The direction byte of a motor ID.
const MOTOR: u8 = b'o';

/// Where an ID keeps the area number and the group. A genome has one layout throughout.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum IdLayout {
    /// The area number is in flag bits 4 to 7, the group in bytes 6 and 7
    Today,
    /// The coding takes flag bits 0 to 7, the area number is byte 6 and the group byte 7
    Earlier,
}

/// Why an old ID could not be read.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LegacyIdError {
    /// The first byte is neither of the two directions
    WrongDirection(u8),
    UnknownUnit([u8; 3]),
    UnknownCoding(u8),
    NoSuchArea(UnitAreaError),
}

impl fmt::Display for LegacyIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongDirection(byte) => write!(f, "the direction byte {byte} is neither sensor nor motor"),
            Self::UnknownUnit(code) => write!(f, "no unit has the code {code:?}"),
            Self::UnknownCoding(number) => write!(f, "no coding has the number {number}"),
            Self::NoSuchArea(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl core::error::Error for LegacyIdError {}

impl From<UnitAreaError> for LegacyIdError {
    fn from(error: UnitAreaError) -> Self {
        Self::NoSuchArea(error)
    }
}

/// The three letters the old IDs use for a unit.
pub const fn code(unit: Unit) -> [u8; 3] {
    match unit {
        Unit::Sensor(unit) => match unit {
            SensorUnit::Infrared => *b"inf",
            SensorUnit::Proximity => *b"pro",
            SensorUnit::Shock => *b"shk",
            SensorUnit::Battery => *b"bat",
            SensorUnit::ServoEncoder => *b"svm",
            SensorUnit::Force => *b"frc",
            SensorUnit::AnalogGpio => *b"agp",
            SensorUnit::DigitalGpio => *b"dgp",
            SensorUnit::CountInput => *b"cnt",
            SensorUnit::RawImu => *b"rim",
            SensorUnit::SmartImu => *b"sim",
            SensorUnit::CartesianPosition => *b"cpo",
            SensorUnit::SimpleVision => *b"img",
            SensorUnit::SegmentedVision => *b"svi",
            SensorUnit::MiscInput => *b"mis",
            SensorUnit::TextInput => *b"ten",
            SensorUnit::DepthMap => *b"dpt",
            SensorUnit::ObjectSegmentationInput => *b"seg",
            SensorUnit::AudioInput => *b"aud",
            SensorUnit::MidiInput => *b"mid",
        },
        Unit::Motor(unit) => match unit {
            MotorUnit::RotaryMotor => *b"mot",
            MotorUnit::PositionalServo => *b"pse",
            MotorUnit::Muscle => *b"mus",
            MotorUnit::Gaze => *b"gaz",
            MotorUnit::CountOutput => *b"cnt",
            MotorUnit::ImageEnhancements => *b"ifs",
            MotorUnit::SpatialPointer => *b"ptr",
            MotorUnit::AngularPointer => *b"ang",
            MotorUnit::SimpleVisionOutput => *b"img",
            MotorUnit::MiscOutput => *b"mis",
            MotorUnit::TextOutput => *b"ten",
            MotorUnit::ObjectSegmentationOutput => *b"seg",
            MotorUnit::PoseEstimation => *b"pos",
            MotorUnit::AudioOutput => *b"aud",
            MotorUnit::MidiOutput => *b"mid",
            MotorUnit::DigitalGpioOutput => *b"dgp",
            MotorUnit::AnalogGpioOutput => *b"agp",
        },
    }
}

/// The unit with this code. `direction` is `b'i'` for sensors and `b'o'` for motors.
pub fn unit_from_code(direction: u8, code_bytes: [u8; 3]) -> Option<Unit> {
    match direction {
        SENSOR => SensorUnit::ALL
            .iter()
            .map(|unit| Unit::Sensor(*unit))
            .find(|unit| code(*unit) == code_bytes),
        MOTOR => MotorUnit::ALL
            .iter()
            .map(|unit| Unit::Motor(*unit))
            .find(|unit| code(*unit) == code_bytes),
        _ => None,
    }
}

fn coding_from_number(number: u8, frames: Frames, placement: Placement, schema: PoseSchema) -> Result<AreaCoding, LegacyIdError> {
    let percentage = |count: u8, signed: bool| {
        let values = match count {
            1 => ValueCount::One,
            2 => ValueCount::Two,
            3 => ValueCount::Three,
            _ => ValueCount::Four,
        };
        AreaCoding::Percentage {
            values,
            signed,
            frames,
            placement,
        }
    };
    match number {
        0 => Ok(AreaCoding::Boolean),
        1..=4 => Ok(percentage(number, false)),
        5..=8 => Ok(percentage(number - 4, true)),
        9 => Ok(AreaCoding::Picture { frames }),
        10 => Ok(AreaCoding::Grid { frames }),
        11 => Ok(AreaCoding::Pose { frames, schema }),
        _ => Err(LegacyIdError::UnknownCoding(number)),
    }
}

/// The body schema from flag bits 10 to 12.
const fn schema_from_bits(bits: u8) -> PoseSchema {
    match bits {
        0 => PoseSchema::HumanBody,
        1 => PoseSchema::HumanHand,
        2 => PoseSchema::HumanFace,
        3 => PoseSchema::Quadruped,
        4 => PoseSchema::Avian,
        5 => PoseSchema::Arthropod,
        6 => PoseSchema::Object6DoF,
        _ => PoseSchema::Custom,
    }
}

/// Reads an old ID. `hold_last_frame` of `None` is the default of the unit.
pub fn unit_area_from_id(
    id: [u8; 8],
    layout: IdLayout,
    channels: Option<NonZeroU16>,
    hold_last_frame: Option<bool>,
) -> Result<UnitArea, LegacyIdError> {
    let [direction, c0, c1, c2, flags_low, flags_high, byte_six, byte_seven] = id;
    if direction != SENSOR && direction != MOTOR {
        return Err(LegacyIdError::WrongDirection(direction));
    }
    let unit = unit_from_code(direction, [c0, c1, c2]).ok_or(LegacyIdError::UnknownUnit([c0, c1, c2]))?;
    let flags = u16::from_le_bytes([flags_low, flags_high]);
    let (coding_number, area, group) = match layout {
        IdLayout::Today => (
            (flags & 0xF) as u8,
            ((flags >> 4) & 0xF) as u8,
            u16::from_le_bytes([byte_six, byte_seven]),
        ),
        IdLayout::Earlier => ((flags & 0xFF) as u8, byte_six, u16::from(byte_seven)),
    };
    let frames = if flags & (1 << 8) == 0 { Frames::Absolute } else { Frames::Incremental };
    let placement = if flags & (1 << 9) == 0 {
        Placement::Linear
    } else {
        Placement::Fractional
    };
    let schema = schema_from_bits(((flags >> 10) & 0b111) as u8);
    let coding = coding_from_number(coding_number, frames, placement, schema)?;
    let role = match unit {
        Unit::Sensor(unit) => UnitAreaRole::Sensor {
            unit,
            hold_last_frame: hold_last_frame.unwrap_or(unit.definition().holds_last_frame),
        },
        Unit::Motor(unit) => UnitAreaRole::Motor { unit },
    };
    Ok(UnitArea::new(role, area, group, channels, coding)?)
}
