//! The sensor units. The order of the list is part of the file format: new units go last.

use serde::{Deserialize, Serialize};

use crate::coding::ValueCount;
use crate::definition::{area, percentage, AllowedFrames, CoderRule, CodingRule, SignRule, UnitDefinition};

const ONE_UNSIGNED: CodingRule = percentage(ValueCount::One, SignRule::Never);

/// A kind of sensor. Written by hand, also its `ALL`: a new unit goes last in both, and gets an entry in `definition`.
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
    // The size does not match the coding of one column, as in the old core
    areas: &[area(ONE_UNSIGNED, [60, 0, -10], [8, 8, 1], [1, 1, 1], [1024, 1024, 1])],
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
