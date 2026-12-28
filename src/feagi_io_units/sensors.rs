//! The sensor units. The order of the list is part of the file format: new units go last.

use serde::{Deserialize, Serialize};

use crate::feagi_io_units::coding::{Frames, ValueCount};
use crate::feagi_io_units::definition::{area, percentage, AllowedFrames, AreaDefinition, CoderRule, CodingRule, SignRule, UnitDefinition};

const ONE_UNSIGNED: CodingRule = percentage(ValueCount::One, SignRule::Never);

/// The default size of one channel of a part of Segmented Vision around the centre.
const PERIPHERAL: [u32; 3] = [32, 32, 1];
/// The default size of one channel of the centre part of Segmented Vision.
const CENTRE: [u32; 3] = [128, 128, 3];

/// One of the nine pictures of Segmented Vision.
const fn part(position: [i32; 3], size_default: [u32; 3]) -> AreaDefinition {
    area(CodingRule::Picture, position, size_default, [1, 1, 1], [4096, 4096, 3])
}

/// A kind of sensor. Written by hand, also its `ALL`: a new unit goes last in both, and gets an entry in `definition`.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensorUnit {
    /// Infrared distance sensor for object detection
    Infrared,
    /// Proximity sensor
    Proximity,
    /// Shock sensor
    Shock,
    /// Battery charge
    Battery,
    /// Position of a servo, read back
    ServoEncoder,
    /// Force on a joint or a contact, positive or negative
    Force,
    /// Analog pins
    AnalogGpio,
    /// Digital pins, on or off
    DigitalGpio,
    /// A count
    CountInput,
    /// An inertial sensor with three areas in a fixed order: accelerometer, gyroscope, magnetometer. Each area has three signed values
    RawImu,
    /// An inertial sensor that reports its orientation as a quaternion, in the order w, x, y, z
    SmartImu,
    /// A position in space, as three values
    CartesianPosition,
    /// A camera picture
    SimpleVision,
    /// A camera picture cut into nine by the gaze: the eight around the centre are small, the centre is large
    SegmentedVision,
    /// A grid of values that fit no other unit
    MiscInput,
    /// One token of text at a time, as bits along the depth
    TextInput,
    /// A depth image: the strength is the normalized depth, and 0 means no return
    DepthMap,
    /// Class labels per pixel: the strength is (class + 1) / number of classes, and 0 means no label
    ObjectSegmentationInput,
    /// A sound spectrum: X is the frequency column, Y the phase step, and the strength the magnitude
    AudioInput,
    /// One instrument: its notes in one area and its controls in another
    MidiInput,
}

impl SensorUnit {
    /// Every unit, in the order of the file format.
    pub const ALL: &'static [Self] = &[
        Self::Infrared,
        Self::Proximity,
        Self::Shock,
        Self::Battery,
        Self::ServoEncoder,
        Self::Force,
        Self::AnalogGpio,
        Self::DigitalGpio,
        Self::CountInput,
        Self::RawImu,
        Self::SmartImu,
        Self::CartesianPosition,
        Self::SimpleVision,
        Self::SegmentedVision,
        Self::MiscInput,
        Self::TextInput,
        Self::DepthMap,
        Self::ObjectSegmentationInput,
        Self::AudioInput,
        Self::MidiInput,
    ];

    /// The table entry of this unit.
    pub const fn definition(self) -> &'static UnitDefinition {
        match self {
            Self::Infrared => &INFRARED,
            Self::Proximity => &PROXIMITY,
            Self::Shock => &SHOCK,
            Self::Battery => &BATTERY,
            Self::ServoEncoder => &SERVO_ENCODER,
            Self::Force => &FORCE,
            Self::AnalogGpio => &ANALOG_GPIO,
            Self::DigitalGpio => &DIGITAL_GPIO,
            Self::CountInput => &COUNT_INPUT,
            Self::RawImu => &RAW_IMU,
            Self::SmartImu => &SMART_IMU,
            Self::CartesianPosition => &CARTESIAN_POSITION,
            Self::SimpleVision => &SIMPLE_VISION,
            Self::SegmentedVision => &SEGMENTED_VISION,
            Self::MiscInput => &MISC_INPUT,
            Self::TextInput => &TEXT_INPUT,
            Self::DepthMap => &DEPTH_MAP,
            Self::ObjectSegmentationInput => &OBJECT_SEGMENTATION_INPUT,
            Self::AudioInput => &AUDIO_INPUT,
            Self::MidiInput => &MIDI_INPUT,
        }
    }
}

const INFRARED: UnitDefinition = UnitDefinition {
    name: "Infrared Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [10, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const PROXIMITY: UnitDefinition = UnitDefinition {
    name: "Proximity Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [20, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const SHOCK: UnitDefinition = UnitDefinition {
    name: "Shock sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [30, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const BATTERY: UnitDefinition = UnitDefinition {
    name: "Battery Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [40, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const SERVO_ENCODER: UnitDefinition = UnitDefinition {
    name: "Servo Encoder",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [25, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024])],
};

const FORCE: UnitDefinition = UnitDefinition {
    name: "Force Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(
        percentage(ValueCount::One, SignRule::Always),
        [50, 0, -20],
        [1, 1, 20],
        [1, 1, 1],
        [1, 1, 1024],
    )],
};

const ANALOG_GPIO: UnitDefinition = UnitDefinition {
    name: "Analog GPIO Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [60, 0, -10], [1, 1, 10], [1, 1, 1], [1024, 1024, 1024])],
};

const DIGITAL_GPIO: UnitDefinition = UnitDefinition {
    name: "Digital GPIO Sensor",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Boolean,
    areas: &[area(CodingRule::Boolean, [70, 0, -10], [1, 1, 1], [1, 1, 1], [1, 1, 1])],
};

const COUNT_INPUT: UnitDefinition = UnitDefinition {
    name: "Count Input",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(ONE_UNSIGNED, [110, 0, -30], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
};

const RAW_IMU: UnitDefinition = UnitDefinition {
    name: "Raw IMU",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[
        area(
            percentage(ValueCount::Three, SignRule::Always),
            [70, 0, -10],
            [6, 1, 10],
            [6, 1, 1],
            [6, 1, 1024],
        ),
        area(
            percentage(ValueCount::Three, SignRule::Always),
            [80, 0, -10],
            [6, 1, 10],
            [6, 1, 1],
            [6, 1, 1024],
        ),
        area(
            percentage(ValueCount::Three, SignRule::Always),
            [90, 0, -10],
            [6, 1, 10],
            [6, 1, 1],
            [6, 1, 1024],
        ),
    ],
};

const SMART_IMU: UnitDefinition = UnitDefinition {
    name: "Smart IMU",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(
        percentage(ValueCount::Four, SignRule::Always),
        [100, 0, -10],
        [8, 1, 10],
        [8, 1, 1],
        [8, 1, 1024],
    )],
};

const CARTESIAN_POSITION: UnitDefinition = UnitDefinition {
    name: "Cartesian Position Sensor",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Percentage,
    areas: &[area(
        percentage(ValueCount::Three, SignRule::Never),
        [115, 0, -10],
        [3, 1, 100],
        [3, 1, 1],
        [3, 1, 1024],
    )
    .named("Cartesian Position Sensor")],
};

const SIMPLE_VISION: UnitDefinition = UnitDefinition {
    name: "Simple Vision",
    frames: AllowedFrames::Any,
    firing_threshold: 150.0,
    holds_last_frame: false,
    coder: CoderRule::Picture,
    areas: &[area(CodingRule::Picture, [-100, 30, 0], [128, 128, 3], [1, 1, 1], [4096, 4096, 3])],
};

const SEGMENTED_VISION: UnitDefinition = UnitDefinition {
    name: "Segmented Vision",
    frames: AllowedFrames::Any,
    firing_threshold: 150.0,
    holds_last_frame: false,
    coder: CoderRule::Picture,
    areas: &[
        part([-70, -70, 0], PERIPHERAL),
        part([60, -70, 0], PERIPHERAL),
        part([150, -70, 0], PERIPHERAL),
        part([-70, 60, 0], PERIPHERAL),
        part([0, 0, 0], CENTRE),
        part([150, 60, 0], PERIPHERAL),
        part([-70, 150, 0], PERIPHERAL),
        part([60, 150, 0], PERIPHERAL),
        part([150, 150, 0], PERIPHERAL),
    ],
};

const MISC_INPUT: UnitDefinition = UnitDefinition {
    name: "Miscellaneous Input",
    frames: AllowedFrames::Any,
    firing_threshold: 1.0,
    holds_last_frame: true,
    coder: CoderRule::Grid,
    areas: &[area(CodingRule::Grid, [220, 0, -30], [8, 8, 1], [1, 1, 1], [1024, 1024, 1024])],
};

const TEXT_INPUT: UnitDefinition = UnitDefinition {
    name: "Text Input (English)",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 1.0,
    holds_last_frame: false,
    coder: CoderRule::Text,
    areas: &[area(CodingRule::Grid, [70, 0, -100], [1, 1, 16], [1, 1, 1], [1, 1, 32])],
};

const DEPTH_MAP: UnitDefinition = UnitDefinition {
    name: "Depth Map",
    frames: AllowedFrames::Any,
    firing_threshold: 0.0001,
    holds_last_frame: false,
    coder: CoderRule::Grid,
    areas: &[area(CodingRule::Grid, [-140, 30, 0], [64, 64, 1], [1, 1, 1], [4096, 4096, 1])],
};

const OBJECT_SEGMENTATION_INPUT: UnitDefinition = UnitDefinition {
    name: "Object Segmentation",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 0.0001,
    holds_last_frame: false,
    coder: CoderRule::Grid,
    areas: &[area(CodingRule::Grid, [-170, 0, 0], [32, 32, 1], [1, 1, 1], [4096, 4096, 1])],
};

const AUDIO_INPUT: UnitDefinition = UnitDefinition {
    name: "Audio Input",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 0.01,
    holds_last_frame: false,
    coder: CoderRule::Spectrum,
    areas: &[area(CodingRule::Grid, [-100, -60, 0], [513, 16, 1], [1, 1, 1], [4097, 256, 1])],
};

const MIDI_INPUT: UnitDefinition = UnitDefinition {
    name: "MIDI Input",
    frames: AllowedFrames::AbsoluteOnly,
    firing_threshold: 0.01,
    holds_last_frame: false,
    coder: CoderRule::Midi,
    areas: &[
        area(CodingRule::Grid, [-340, -60, 0], [128, 1, 1], [1, 1, 1], [128, 1, 1]).titled("Notes"),
        area(
            ONE_UNSIGNED.frames_always(Frames::Absolute),
            [-355, -60, 0],
            [5, 1, 10],
            [5, 1, 1],
            [5, 1, 1024],
        )
        .titled("Expression"),
    ],
};
