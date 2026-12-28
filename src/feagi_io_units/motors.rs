//! The motor units. The order of the list is part of the file format: new units go last.

use serde::{Deserialize, Serialize};

use crate::feagi_io_units::coding::{Frames, ValueCount};
use crate::feagi_io_units::definition::{area, percentage, variant, variant_at, AllowedFrames, CoderRule, CodingRule, SignRule, UnitDefinition};

const ONE_UNSIGNED: CodingRule = percentage(ValueCount::One, SignRule::Never);

/// A kind of motor. Written by hand, also its `ALL`: a new unit goes last in both, and gets an entry in `definition`.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MotorUnit {
    /// Drives a motor round, forwards or backwards
    RotaryMotor,
    /// Moves a servo to a position: one area for positions, one for changes and one for speed
    PositionalServo,
    /// Activation of a muscle
    Muscle,
    /// Where to look: a plane of two values for the direction and one value for the size
    Gaze,
    /// A count
    CountOutput,
    /// Sliders for the brightness, contrast and difference of a picture
    ImageEnhancements,
    /// A pointer in space: its position, its change, or its speed
    SpatialPointer,
    /// A pointer that turns: its attitude or its change
    AngularPointer,
    /// A picture the brain draws
    SimpleVisionOutput,
    /// A grid of values that fit no other unit
    MiscOutput,
    /// One token of text at a time, as bits along the depth
    TextOutput,
    /// Class labels per pixel: the strength is (class + 1) / number of classes
    ObjectSegmentationOutput,
    /// The places of joints: one layer of depth per joint, and the strength is the confidence
    PoseEstimation,
    /// A sound spectrum: X is the frequency column, Y the phase step, and the strength the magnitude
    AudioOutput,
    /// One instrument: its notes in one area and its controls in another
    MidiOutput,
    /// A pin that is on while its voxel fires and off when it is silent
    DigitalGpioOutput,
    /// A pin with a level from 0 to 1 that is 0 when silent
    AnalogGpioOutput,
}

impl MotorUnit {
    /// Every unit, in the order of the file format.
    pub const ALL: &'static [Self] = &[
        Self::RotaryMotor,
        Self::PositionalServo,
        Self::Muscle,
        Self::Gaze,
        Self::CountOutput,
        Self::ImageEnhancements,
        Self::SpatialPointer,
        Self::AngularPointer,
        Self::SimpleVisionOutput,
        Self::MiscOutput,
        Self::TextOutput,
        Self::ObjectSegmentationOutput,
        Self::PoseEstimation,
        Self::AudioOutput,
        Self::MidiOutput,
        Self::DigitalGpioOutput,
        Self::AnalogGpioOutput,
    ];

    /// The table entry of this unit.
    pub const fn definition(self) -> &'static UnitDefinition {
        match self {
            Self::RotaryMotor => &ROTARY_MOTOR,
            Self::PositionalServo => &POSITIONAL_SERVO,
            Self::Muscle => &MUSCLE,
            Self::Gaze => &GAZE,
            Self::CountOutput => &COUNT_OUTPUT,
            Self::ImageEnhancements => &IMAGE_ENHANCEMENTS,
            Self::SpatialPointer => &SPATIAL_POINTER,
            Self::AngularPointer => &ANGULAR_POINTER,
            Self::SimpleVisionOutput => &SIMPLE_VISION_OUTPUT,
            Self::MiscOutput => &MISC_OUTPUT,
            Self::TextOutput => &TEXT_OUTPUT,
            Self::ObjectSegmentationOutput => &OBJECT_SEGMENTATION_OUTPUT,
            Self::PoseEstimation => &POSE_ESTIMATION,
            Self::AudioOutput => &AUDIO_OUTPUT,
            Self::MidiOutput => &MIDI_OUTPUT,
            Self::DigitalGpioOutput => &DIGITAL_GPIO_OUTPUT,
            Self::AnalogGpioOutput => &ANALOG_GPIO_OUTPUT,
        }
    }
}

const ROTARY_MOTOR: UnitDefinition = UnitDefinition {
    name: "Rotary Motor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Percentage,
    areas: &[area(
        percentage(ValueCount::One, SignRule::Always),
        [-20, 0, -10],
        [1, 1, 9],
        [1, 1, 1],
        [1, 1, 1024],
    )],
};

const POSITIONAL_SERVO: UnitDefinition = UnitDefinition {
    name: "Positional Servo",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Servo,
    areas: &[
        area(
            ONE_UNSIGNED.frames_always(Frames::Absolute),
            [-20, 0, -10],
            [1, 1, 20],
            [1, 1, 1],
            [1, 1, 1024],
        ),
        area(
            ONE_UNSIGNED.frames_always(Frames::Incremental),
            [-40, 0, -10],
            [2, 1, 20],
            [2, 1, 1],
            [2, 1, 1024],
        ),
        area(
            ONE_UNSIGNED.frames_always(Frames::Absolute),
            [-60, 0, -10],
            [1, 1, 20],
            [1, 1, 1],
            [1, 1, 1024],
        )
        .with_ending("Speed"),
    ],
};

const MUSCLE: UnitDefinition = UnitDefinition {
    name: "Muscle Activation",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::PercentageZeroWhenSilent,
    areas: &[area(ONE_UNSIGNED, [-80, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024])],
};

const GAZE: UnitDefinition = UnitDefinition {
    name: "Gaze Control",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Gaze,
    areas: &[
        area(
            percentage(ValueCount::Two, SignRule::Never),
            [10, 0, -10],
            [8, 8, 1],
            [1, 1, 1],
            [1024, 1024, 1],
        ),
        area(ONE_UNSIGNED, [0, 0, -10], [1, 1, 10], [1, 1, 1], [1, 1, 1024]),
    ],
};

const COUNT_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Count Output",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [175, 0, -30], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const IMAGE_ENHANCEMENTS: UnitDefinition = UnitDefinition {
    name: "Image Enhancements",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Sliders,
    areas: &[area(ONE_UNSIGNED, [0, 0, 0], [3, 1, 10], [3, 1, 1], [6, 1, 1024])
        .with_variants(&[variant(Frames::Absolute, 3), variant(Frames::Incremental, 6)])],
};

const SPATIAL_POINTER: UnitDefinition = UnitDefinition {
    name: "Spatial Pointer",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::SpatialPointer,
    areas: &[area(
        percentage(ValueCount::Three, SignRule::WhenIncremental),
        [130, 0, -10],
        [3, 1, 10],
        [1, 1, 1],
        [6, 1, 1024],
    )
    .with_variants(&[
        variant_at(Frames::Absolute, 3, 130, "Spatial Pointer Absolute"),
        variant_at(Frames::Incremental, 6, 145, "Spatial Pointer Incremental"),
        variant_at(Frames::Absolute, 1, 160, "Spatial Pointer Speed"),
    ])],
};

const ANGULAR_POINTER: UnitDefinition = UnitDefinition {
    name: "Angular Pointer",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::AngularPointer,
    areas: &[area(
        percentage(ValueCount::Three, SignRule::Always),
        [175, 0, -10],
        [3, 1, 10],
        [3, 1, 1],
        [6, 1, 1024],
    )
    .with_variants(&[
        variant_at(Frames::Absolute, 3, 175, "Angular Pointer Absolute"),
        variant_at(Frames::Incremental, 6, 190, "Angular Pointer Incremental"),
    ])],
};

const SIMPLE_VISION_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Simple Vision",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Picture,
    areas: &[area(CodingRule::Picture, [-240, 60, -20], [128, 128, 3], [1, 1, 1], [4096, 4096, 3])],
};

const MISC_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Miscellaneous Output",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Grid,
    areas: &[area(CodingRule::Grid, [300, 0, -30], [8, 8, 1], [1, 1, 1], [1024, 1024, 1024])],
};

const TEXT_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Text Output (English)",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Text,
    areas: &[area(CodingRule::Grid, [85, 0, -100], [1, 1, 16], [1, 1, 1], [1, 1, 32])],
};

const OBJECT_SEGMENTATION_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Object Segmentation",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Grid,
    areas: &[area(CodingRule::Grid, [-200, 0, 0], [32, 32, 1], [1, 1, 1], [4096, 4096, 1])],
};

const POSE_ESTIMATION: UnitDefinition = UnitDefinition {
    name: "Pose Estimation",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Pose,
    areas: &[area(CodingRule::Pose, [-200, 60, 0], [64, 64, 17], [1, 1, 1], [4096, 4096, 256])],
};

const AUDIO_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Audio Output",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Spectrum,
    areas: &[area(CodingRule::Grid, [-240, -60, -20], [513, 16, 1], [1, 1, 1], [4097, 256, 1])],
};

const MIDI_OUTPUT: UnitDefinition = UnitDefinition {
    name: "MIDI Output",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Midi,
    areas: &[
        area(CodingRule::Grid, [-380, -60, -20], [128, 1, 1], [1, 1, 1], [128, 1, 1]).titled("Notes"),
        area(
            ONE_UNSIGNED.frames_always(Frames::Absolute),
            [-395, -60, -20],
            [5, 1, 10],
            [5, 1, 1],
            [5, 1, 1024],
        )
        .titled("Expression"),
    ],
};

const DIGITAL_GPIO_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Digital GPIO Output",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Boolean,
    areas: &[area(CodingRule::Boolean, [30, 0, -10], [1, 1, 1], [1, 1, 1], [1, 1, 1])],
};

const ANALOG_GPIO_OUTPUT: UnitDefinition = UnitDefinition {
    name: "Analog GPIO Output",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::PercentageZeroWhenSilent,
    areas: &[area(ONE_UNSIGNED, [50, 0, -10], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};
