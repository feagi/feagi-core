//! The `device_registrations` JSON of the old core, as a bridge to and from requests for units. Nothing else knows this
//! JSON, so that it can be dropped when the tools that speak it were updated.
//!
//! [`LegacyRegistration`] is the JSON itself. Writing out what was read gives the same JSON, also for keys that are not
//! used here.

mod export;
mod format;
mod import;

pub use export::{LegacyExport, UnwrittenReason, UnwrittenUnit};
pub use format::LegacyRegistration;
pub use import::{LegacyImport, LegacyRefusal, LegacyRefusedUnit, LegacyUnitAreas};

use feagi_genome::basis::cortical_unit::{MotorUnit, SensorUnit};

/// What the old JSON calls each sensor
const SENSOR_KEYS: [(&str, SensorUnit); 20] = [
    ("Infrared", SensorUnit::Infrared),
    ("Proximity", SensorUnit::Proximity),
    ("Shock", SensorUnit::Shock),
    ("Battery", SensorUnit::Battery),
    ("Servo", SensorUnit::ServoEncoder),
    ("Force", SensorUnit::Force),
    ("AnalogGPIO", SensorUnit::AnalogGpio),
    ("DigitalGPIO", SensorUnit::DigitalGpio),
    ("CountInput", SensorUnit::CountInput),
    ("RawIMU", SensorUnit::RawImu),
    ("SmartIMU", SensorUnit::SmartImu),
    ("CartesianPosition", SensorUnit::CartesianPosition),
    ("Vision", SensorUnit::SimpleVision),
    ("SegmentedVision", SensorUnit::SegmentedVision),
    ("MiscData", SensorUnit::MiscInput),
    ("TextEnglishInput", SensorUnit::TextInput),
    ("DepthMap", SensorUnit::DepthMap),
    ("ObjectSegmentationInput", SensorUnit::ObjectSegmentationInput),
    ("AudioInput", SensorUnit::AudioInput),
    ("MidiInput", SensorUnit::MidiInput),
];

/// What the old JSON calls each motor. The old core had no GPIO outputs
const MOTOR_KEYS: [(&str, MotorUnit); 15] = [
    ("RotaryMotor", MotorUnit::RotaryMotor),
    ("PositionalServo", MotorUnit::PositionalServo),
    ("Muscle", MotorUnit::Muscle),
    ("Gaze", MotorUnit::Gaze),
    ("CountOutput", MotorUnit::CountOutput),
    ("DynamicImageProcessing", MotorUnit::ImageEnhancements),
    ("SpatialPointer", MotorUnit::SpatialPointer),
    ("AngularPointer", MotorUnit::AngularPointer),
    ("SimpleVisionOutput", MotorUnit::SimpleVisionOutput),
    ("MiscData", MotorUnit::MiscOutput),
    ("TextEnglishOutput", MotorUnit::TextOutput),
    ("ObjectSegmentation", MotorUnit::ObjectSegmentationOutput),
    ("PoseEstimation", MotorUnit::PoseEstimation),
    ("AudioOutput", MotorUnit::AudioOutput),
    ("MidiOutput", MotorUnit::MidiOutput),
];
