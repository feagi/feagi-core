//! The values of the old core, read from the fixture, and helpers to find a unit by its old code.
#![allow(dead_code)]

use crate::feagi_io_units::{MotorUnit, SensorUnit, Unit, Voxel};
use serde::Deserialize;
use serde_json::Value;

/// The letters the old core's fixture names its units by. Reading old IDs is the converter's work, so
/// this list is only for the comparison with the fixture.
const OLD_LETTERS: [(&str, &str, Unit); 35] = [
    ("sensor", "inf", Unit::Sensor(SensorUnit::Infrared)),
    ("sensor", "pro", Unit::Sensor(SensorUnit::Proximity)),
    ("sensor", "shk", Unit::Sensor(SensorUnit::Shock)),
    ("sensor", "bat", Unit::Sensor(SensorUnit::Battery)),
    ("sensor", "svm", Unit::Sensor(SensorUnit::ServoEncoder)),
    ("sensor", "frc", Unit::Sensor(SensorUnit::Force)),
    ("sensor", "agp", Unit::Sensor(SensorUnit::AnalogGpio)),
    ("sensor", "dgp", Unit::Sensor(SensorUnit::DigitalGpio)),
    ("sensor", "cnt", Unit::Sensor(SensorUnit::CountInput)),
    ("sensor", "rim", Unit::Sensor(SensorUnit::RawImu)),
    ("sensor", "sim", Unit::Sensor(SensorUnit::SmartImu)),
    ("sensor", "cpo", Unit::Sensor(SensorUnit::CartesianPosition)),
    ("sensor", "img", Unit::Sensor(SensorUnit::SimpleVision)),
    ("sensor", "svi", Unit::Sensor(SensorUnit::SegmentedVision)),
    ("sensor", "mis", Unit::Sensor(SensorUnit::MiscInput)),
    ("sensor", "ten", Unit::Sensor(SensorUnit::TextInput)),
    ("sensor", "dpt", Unit::Sensor(SensorUnit::DepthMap)),
    ("sensor", "seg", Unit::Sensor(SensorUnit::ObjectSegmentationInput)),
    ("sensor", "aud", Unit::Sensor(SensorUnit::AudioInput)),
    ("sensor", "mid", Unit::Sensor(SensorUnit::MidiInput)),
    ("motor", "mot", Unit::Motor(MotorUnit::RotaryMotor)),
    ("motor", "pse", Unit::Motor(MotorUnit::PositionalServo)),
    ("motor", "mus", Unit::Motor(MotorUnit::Muscle)),
    ("motor", "gaz", Unit::Motor(MotorUnit::Gaze)),
    ("motor", "cnt", Unit::Motor(MotorUnit::CountOutput)),
    ("motor", "ifs", Unit::Motor(MotorUnit::ImageEnhancements)),
    ("motor", "ptr", Unit::Motor(MotorUnit::SpatialPointer)),
    ("motor", "ang", Unit::Motor(MotorUnit::AngularPointer)),
    ("motor", "img", Unit::Motor(MotorUnit::SimpleVisionOutput)),
    ("motor", "mis", Unit::Motor(MotorUnit::MiscOutput)),
    ("motor", "ten", Unit::Motor(MotorUnit::TextOutput)),
    ("motor", "seg", Unit::Motor(MotorUnit::ObjectSegmentationOutput)),
    ("motor", "pos", Unit::Motor(MotorUnit::PoseEstimation)),
    ("motor", "aud", Unit::Motor(MotorUnit::AudioOutput)),
    ("motor", "mid", Unit::Motor(MotorUnit::MidiOutput)),
];

#[derive(Deserialize)]
pub struct Fixture {
    pub old_commit: String,
    pub units: Vec<OldUnit>,
}

#[derive(Deserialize)]
pub struct OldUnit {
    pub direction: String,
    pub old_variant: String,
    pub code: String,
    pub name: String,
    pub allowed_frames: Option<Vec<String>>,
    pub firing_threshold: Option<f64>,
    pub accumulates: Option<bool>,
    pub holds_last_frame: Option<bool>,
    pub fire_limit: Option<u32>,
    pub potential_drives_output: bool,
    pub areas: Vec<OldArea>,
    pub ids: Vec<OldIds>,
    pub placements: Vec<OldPlacement>,
}

#[derive(Deserialize)]
pub struct OldArea {
    pub position: [i32; 3],
    pub size_default: [u32; 3],
    pub size_smallest: [u32; 3],
    pub size_largest: [u32; 3],
}

#[derive(Deserialize)]
pub struct OldIds {
    pub frames: String,
    pub placement: String,
    pub schema: String,
    pub bytes: Vec<[u8; 8]>,
}

#[derive(Deserialize)]
pub struct OldPlaced {
    pub position: [i32; 3],
    pub name: String,
}

#[derive(Deserialize)]
pub struct OldPlacement {
    pub row: u16,
    pub channels: u16,
    pub frames: String,
    pub sizes: Vec<[u32; 3]>,
    pub areas: Vec<OldPlaced>,
}

pub fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../data/old_definitions.json")).expect("the fixture reads")
}

impl OldUnit {
    /// The unit of the new table with this old unit's code, if it is ported.
    pub fn ported(&self) -> Option<Unit> {
        OLD_LETTERS
            .iter()
            .find(|(direction, letters, _)| *direction == self.direction && *letters == self.code)
            .map(|(.., unit)| *unit)
    }
}

/// A strength: `null` is not a number, and 1e39 is infinity.
pub fn strength(value: &Value) -> f32 {
    value.as_f64().map_or(f32::NAN, |x| x as f32)
}

pub fn voxel(value: &Value) -> Voxel {
    let v = value.as_array().expect("a voxel is a list");
    let at = |i: usize| v[i].as_u64().expect("a place") as u32;
    Voxel::new(at(0), at(1), at(2), strength(&v[3]))
}

pub fn voxels(value: &Value) -> Vec<Voxel> {
    value.as_array().expect("voxels").iter().map(voxel).collect()
}

pub fn same_voxels(a: &[Voxel], b: &[Voxel]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.xyz() == y.xyz() && x.strength_value().to_bits() == y.strength_value().to_bits())
}
