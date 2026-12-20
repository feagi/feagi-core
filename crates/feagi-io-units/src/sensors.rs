//! The sensor units. The order of the list is part of the file format: new units go last.

use crate::coding::ValueCount;
use crate::definition::{area, percentage, unit_table, AllowedFrames, CoderRule, CodingRule, SignRule, UnitDefinition};

const ONE_UNSIGNED: CodingRule = percentage(ValueCount::One, SignRule::Never);

unit_table! {
    /// A kind of sensor.
    SensorUnit {
        /// Infrared distance sensor for object detection
        Infrared => UnitDefinition {
            name: "Infrared Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [10, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// Proximity sensor
        Proximity => UnitDefinition {
            name: "Proximity Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [20, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// Shock sensor
        Shock => UnitDefinition {
            name: "Shock sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [30, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// Battery charge
        Battery => UnitDefinition {
            name: "Battery Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [40, 0, -20], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// Position of a servo, read back
        ServoEncoder => UnitDefinition {
            name: "Servo Encoder",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [25, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024])],
        },
        /// Force on a joint or a contact, positive or negative
        Force => UnitDefinition {
            name: "Force Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(percentage(ValueCount::One, SignRule::Always), [50, 0, -20], [1, 1, 20], [1, 1, 1], [1, 1, 1024])],
        },
        /// Analog pins
        AnalogGpio => UnitDefinition {
            name: "Analog GPIO Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            // The size does not match the coding of one column, as in the old core
            areas: &[area(ONE_UNSIGNED, [60, 0, -10], [8, 8, 1], [1, 1, 1], [1024, 1024, 1])],
        },
        /// Digital pins, on or off
        DigitalGpio => UnitDefinition {
            name: "Digital GPIO Sensor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Boolean,
            areas: &[area(CodingRule::Boolean, [70, 0, -10], [1, 1, 1], [1, 1, 1], [1, 1, 1])],
        },
        /// A count
        CountInput => UnitDefinition {
            name: "Count Input",
            frames: AllowedFrames::AbsoluteOnly,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [110, 0, -30], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// An inertial sensor with three areas in a fixed order: accelerometer, gyroscope, magnetometer. Each area has three signed values
        RawImu => UnitDefinition {
            name: "Raw IMU",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[
                area(percentage(ValueCount::Three, SignRule::Always), [70, 0, -10], [6, 1, 10], [6, 1, 1], [6, 1, 1024]),
                area(percentage(ValueCount::Three, SignRule::Always), [80, 0, -10], [6, 1, 10], [6, 1, 1], [6, 1, 1024]),
                area(percentage(ValueCount::Three, SignRule::Always), [90, 0, -10], [6, 1, 10], [6, 1, 1], [6, 1, 1024]),
            ],
        },
        /// An inertial sensor that reports its orientation as a quaternion, in the order w, x, y, z
        SmartImu => UnitDefinition {
            name: "Smart IMU",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(percentage(ValueCount::Four, SignRule::Always), [100, 0, -10], [8, 1, 10], [8, 1, 1], [8, 1, 1024])],
        },
        /// A position in space, as three values
        CartesianPosition => UnitDefinition {
            name: "Cartesian Position Sensor",
            frames: AllowedFrames::AbsoluteOnly,
            firing_threshold: 1.0,
            holds_last_frame: true,
            coder: CoderRule::Percentage,
            areas: &[area(percentage(ValueCount::Three, SignRule::Never), [115, 0, -10], [3, 1, 100], [3, 1, 1], [3, 1, 1024])
                .named("Cartesian Position Sensor")],
        },
        /// A camera picture
        SimpleVision => UnitDefinition {
            name: "Simple Vision",
            frames: AllowedFrames::Any,
            firing_threshold: 150.0,
            holds_last_frame: false,
            coder: CoderRule::Picture,
            areas: &[area(CodingRule::Picture, [-100, 30, 0], [128, 128, 3], [1, 1, 1], [4096, 4096, 3])],
        },
    }
}
