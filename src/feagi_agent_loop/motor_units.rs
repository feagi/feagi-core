//! What the brain and an agent have to agree on about motors

use crate::feagi_io_units::{AreaCoding, Frames, MotorUnit};

/// If what this motor gives can move something. Said for each, so that a new kind has to be decided
pub fn moves(motor: MotorUnit) -> bool {
    match motor {
        MotorUnit::RotaryMotor
        | MotorUnit::PositionalServo
        | MotorUnit::Muscle
        | MotorUnit::Gaze
        | MotorUnit::SpatialPointer
        | MotorUnit::AngularPointer
        // A body can take the joints as places to move to
        | MotorUnit::PoseEstimation
        // Nothing says what hangs on these
        | MotorUnit::MiscOutput
        | MotorUnit::DigitalGpioOutput
        | MotorUnit::AnalogGpioOutput => true,
        // A count is a number for the program to read, which no body takes as a command
        MotorUnit::CountOutput
        | MotorUnit::ImageEnhancements
        | MotorUnit::SimpleVisionOutput
        | MotorUnit::TextOutput
        | MotorUnit::ObjectSegmentationOutput
        | MotorUnit::AudioOutput
        | MotorUnit::MidiOutput => false,
    }
}

/// If the values of an area are moves from where the motor is, so that one that is given twice moves twice
pub fn is_in_steps(coding: AreaCoding) -> bool {
    match coding {
        AreaCoding::Percentage { frames, .. }
        | AreaCoding::Picture { frames }
        | AreaCoding::Grid { frames }
        | AreaCoding::Pose { frames, .. } => frames == Frames::Incremental,
        AreaCoding::Boolean => false,
    }
}
