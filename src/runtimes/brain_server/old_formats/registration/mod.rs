//! Bridge between the old core's `device_registrations` JSON and the units of an agent. Keys that FEAGI doesn't use are left out

mod export;
mod format;
mod import;
mod known_sizes;

pub use format::LegacyRegistration;
pub use import::{LegacyImport, LegacyLeftOut, LegacyRefusal, LegacyRefusedUnit, LegacyUnitAreas};

use crate::feagi_genome::basis::cortical_unit::{MotorUnit, SensorUnit};

/// What the old JSON calls each sensor
fn sensor_key(sensor: SensorUnit) -> &'static str {
    match sensor {
        SensorUnit::Infrared => "Infrared",
        SensorUnit::Proximity => "Proximity",
        SensorUnit::Shock => "Shock",
        SensorUnit::Battery => "Battery",
        SensorUnit::ServoEncoder => "Servo",
        SensorUnit::Force => "Force",
        SensorUnit::AnalogGpio => "AnalogGPIO",
        SensorUnit::DigitalGpio => "DigitalGPIO",
        SensorUnit::CountInput => "CountInput",
        SensorUnit::RawImu => "RawIMU",
        SensorUnit::SmartImu => "SmartIMU",
        SensorUnit::CartesianPosition => "CartesianPosition",
        SensorUnit::SimpleVision => "Vision",
        SensorUnit::SegmentedVision => "SegmentedVision",
        SensorUnit::MiscInput => "MiscData",
        SensorUnit::TextInput => "TextEnglishInput",
        SensorUnit::DepthMap => "DepthMap",
        SensorUnit::ObjectSegmentationInput => "ObjectSegmentationInput",
        SensorUnit::AudioInput => "AudioInput",
        SensorUnit::MidiInput => "MidiInput",
    }
}

/// What the old JSON calls each motor. The old core had no GPIO outputs, so they are called as the inputs are
fn motor_key(motor: MotorUnit) -> &'static str {
    match motor {
        MotorUnit::RotaryMotor => "RotaryMotor",
        MotorUnit::PositionalServo => "PositionalServo",
        MotorUnit::Muscle => "Muscle",
        MotorUnit::Gaze => "Gaze",
        MotorUnit::CountOutput => "CountOutput",
        MotorUnit::ImageEnhancements => "DynamicImageProcessing",
        MotorUnit::SpatialPointer => "SpatialPointer",
        MotorUnit::AngularPointer => "AngularPointer",
        MotorUnit::SimpleVisionOutput => "SimpleVisionOutput",
        MotorUnit::MiscOutput => "MiscData",
        MotorUnit::TextOutput => "TextEnglishOutput",
        MotorUnit::ObjectSegmentationOutput => "ObjectSegmentation",
        MotorUnit::PoseEstimation => "PoseEstimation",
        MotorUnit::AudioOutput => "AudioOutput",
        MotorUnit::MidiOutput => "MidiOutput",
        MotorUnit::DigitalGpioOutput => "DigitalGPIO",
        MotorUnit::AnalogGpioOutput => "AnalogGPIO",
    }
}

/// The names of the nine pictures of Segmented Vision, in the order of the areas
const SEGMENTS: [&str; 9] = [
    "lower_left",
    "lower_middle",
    "lower_right",
    "middle_left",
    "center",
    "middle_right",
    "upper_left",
    "upper_middle",
    "upper_right",
];

/// The place of the center in `SEGMENTS`, which has colors of its own
const CENTER_SEGMENT: usize = 4;
