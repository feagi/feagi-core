//! How sensor and motor units are written in the JSON of the REST API: a key of four letters for a unit, such as `isvi`, a number for a
//! coding, and the texts for each part of a coding. These come from the old core, whose cortical IDs were made of them. Inside the core, a
//! unit is always a [`Unit`] and a coding an [`AreaCoding`].
//!
//! The migrator has a table of the same letters and numbers for reading old IDs. A test of the migrator compares the two

use crate::basis::cortical_unit::{choices_that_fit, AreaCoding, Frames, MotorUnit, Placement, SensorUnit, Unit, ValueCount};
use feagi_io_units::PoseSchema;

/// The number of a coding has the frames in this bit, set if incremental
const FRAMES_BIT: u16 = 1 << 8;
/// And the placement of a percentage in this one, set if fractional
const PLACEMENT_BIT: u16 = 1 << 9;
/// And the kind of body of a pose from this bit on
const POSE_SCHEMA_SHIFT: u32 = 10;

/// A percentage of one value. Those of two, three and four values follow, here and after `SIGNED_PERCENTAGE`
const UNSIGNED_PERCENTAGE: u16 = 1;
const SIGNED_PERCENTAGE: u16 = 5;
const PICTURE: u16 = 9;
const GRID: u16 = 10;
const POSE: u16 = 11;

/// The text for what a coding has no choice of
pub const NOT_APPLICABLE: &str = "Not Applicable";

/// The key of a unit: `i` for a sensor or `o` for a motor, and its three letters
pub const fn unit_key(unit: Unit) -> &'static str {
    match unit {
        Unit::Sensor(unit) => match unit {
            SensorUnit::Infrared => "iinf",
            SensorUnit::Proximity => "ipro",
            SensorUnit::Shock => "ishk",
            SensorUnit::Battery => "ibat",
            SensorUnit::ServoEncoder => "isvm",
            SensorUnit::Force => "ifrc",
            SensorUnit::AnalogGpio => "iagp",
            SensorUnit::DigitalGpio => "idgp",
            SensorUnit::CountInput => "icnt",
            SensorUnit::RawImu => "irim",
            SensorUnit::SmartImu => "isim",
            SensorUnit::CartesianPosition => "icpo",
            SensorUnit::SimpleVision => "iimg",
            SensorUnit::SegmentedVision => "isvi",
            SensorUnit::MiscInput => "imis",
            SensorUnit::TextInput => "iten",
            SensorUnit::DepthMap => "idpt",
            SensorUnit::ObjectSegmentationInput => "iseg",
            SensorUnit::AudioInput => "iaud",
            SensorUnit::MidiInput => "imid",
        },
        Unit::Motor(unit) => match unit {
            MotorUnit::RotaryMotor => "omot",
            MotorUnit::PositionalServo => "opse",
            MotorUnit::Muscle => "omus",
            MotorUnit::Gaze => "ogaz",
            MotorUnit::CountOutput => "ocnt",
            MotorUnit::ImageEnhancements => "oifs",
            MotorUnit::SpatialPointer => "optr",
            MotorUnit::AngularPointer => "oang",
            MotorUnit::SimpleVisionOutput => "oimg",
            MotorUnit::MiscOutput => "omis",
            MotorUnit::TextOutput => "oten",
            MotorUnit::ObjectSegmentationOutput => "oseg",
            MotorUnit::PoseEstimation => "opos",
            MotorUnit::AudioOutput => "oaud",
            MotorUnit::MidiOutput => "omid",
            MotorUnit::DigitalGpioOutput => "odgp",
            MotorUnit::AnalogGpioOutput => "oagp",
        },
    }
}

/// Every sensor unit
pub fn sensors() -> impl Iterator<Item = Unit> {
    SensorUnit::ALL.iter().copied().map(Unit::Sensor)
}

/// Every motor unit
pub fn motors() -> impl Iterator<Item = Unit> {
    MotorUnit::ALL.iter().copied().map(Unit::Motor)
}

/// The number of a coding. Has no area number in it, unlike in the IDs of the old core
pub const fn coding_number(coding: AreaCoding) -> u16 {
    match coding {
        AreaCoding::Boolean => 0,
        AreaCoding::Percentage {
            values,
            signed,
            frames,
            placement,
        } => {
            let first = if signed { SIGNED_PERCENTAGE } else { UNSIGNED_PERCENTAGE };
            let placement = match placement {
                Placement::Linear => 0,
                Placement::Fractional => PLACEMENT_BIT,
            };
            (first + values.count() as u16 - 1) | frames_bit(frames) | placement
        }
        AreaCoding::Picture { frames } => PICTURE | frames_bit(frames),
        AreaCoding::Grid { frames } => GRID | frames_bit(frames),
        AreaCoding::Pose { frames, schema } => {
            let schema = match schema {
                PoseSchema::HumanBody => 0,
                PoseSchema::HumanHand => 1,
                PoseSchema::HumanFace => 2,
                PoseSchema::Quadruped => 3,
                PoseSchema::Avian => 4,
                PoseSchema::Arthropod => 5,
                PoseSchema::Object6DoF => 6,
                PoseSchema::Custom => 7,
            };
            POSE | frames_bit(frames) | schema << POSE_SCHEMA_SHIFT
        }
    }
}

const fn frames_bit(frames: Frames) -> u16 {
    match frames {
        Frames::Absolute => 0,
        Frames::Incremental => FRAMES_BIT,
    }
}

/// What the old core called the kind of a coding
pub const fn variant_text(coding: AreaCoding) -> &'static str {
    match coding {
        AreaCoding::Boolean => "Boolean",
        AreaCoding::Percentage { values, signed: false, .. } => match values {
            ValueCount::One => "Percentage",
            ValueCount::Two => "Percentage2D",
            ValueCount::Three => "Percentage3D",
            ValueCount::Four => "Percentage4D",
        },
        AreaCoding::Percentage { values, signed: true, .. } => match values {
            ValueCount::One => "SignedPercentage",
            ValueCount::Two => "SignedPercentage2D",
            ValueCount::Three => "SignedPercentage3D",
            ValueCount::Four => "SignedPercentage4D",
        },
        AreaCoding::Picture { .. } => "CartesianPlane",
        AreaCoding::Grid { .. } => "Misc",
        AreaCoding::Pose { .. } => "PoseEstimation",
    }
}

/// The kind of a coding with its sign, as in the properties of an area
pub const fn signage_text(coding: AreaCoding) -> &'static str {
    match coding {
        AreaCoding::Boolean => "Boolean",
        AreaCoding::Percentage { signed: true, .. } => "Percentage Signed",
        AreaCoding::Percentage { signed: false, .. } => "Percentage Unsigned",
        AreaCoding::Picture { .. } => "Cartesian Plane",
        AreaCoding::Grid { .. } => "Misc",
        AreaCoding::Pose { .. } => "Pose Estimation",
    }
}

/// The frames of a coding. None if it has no choice of them
pub const fn frames_of(coding: AreaCoding) -> Option<Frames> {
    match coding {
        AreaCoding::Boolean => None,
        AreaCoding::Percentage { frames, .. } | AreaCoding::Picture { frames } | AreaCoding::Grid { frames } | AreaCoding::Pose { frames, .. } => {
            Some(frames)
        }
    }
}

/// The placement of a coding. None if it is not a percentage
pub const fn placement_of(coding: AreaCoding) -> Option<Placement> {
    match coding {
        AreaCoding::Percentage { placement, .. } => Some(placement),
        AreaCoding::Boolean | AreaCoding::Picture { .. } | AreaCoding::Grid { .. } | AreaCoding::Pose { .. } => None,
    }
}

pub const fn frames_text(frames: Frames) -> &'static str {
    match frames {
        Frames::Absolute => "Absolute",
        Frames::Incremental => "Incremental",
    }
}

pub const fn placement_text(placement: Placement) -> &'static str {
    match placement {
        Placement::Linear => "Linear",
        Placement::Fractional => "Fractional",
    }
}

/// The codings a new area of the unit can have, each once. Empty if the unit has no such area
pub fn codings_of_area(unit: Unit, area: usize) -> Vec<AreaCoding> {
    let mut codings = Vec::new();
    if let Some(area) = unit.definition().areas.get(area) {
        for (frames, placement) in choices_that_fit(unit) {
            let coding = area.coding.resolve(frames, placement);
            if !codings.contains(&coding) {
                codings.push(coding);
            }
        }
    }
    codings
}
