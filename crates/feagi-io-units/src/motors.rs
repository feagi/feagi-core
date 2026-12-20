//! The motor units. The order of the list is part of the file format: new units go last.

use crate::coding::{Frames, ValueCount};
use crate::definition::{area, percentage, unit_table, variant, variant_at, AllowedFrames, CoderRule, CodingRule, SignRule, UnitDefinition};

const ONE_UNSIGNED: CodingRule = percentage(ValueCount::One, SignRule::Never);

unit_table! {
    /// A kind of motor.
    MotorUnit {
        /// Drives a motor round, forwards or backwards
        RotaryMotor => UnitDefinition {
            name: "Rotary Motor",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Percentage,
            areas: &[area(percentage(ValueCount::One, SignRule::Always), [-20, 0, -10], [1, 1, 9], [1, 1, 1], [1, 1, 1024])],
        },
        /// Moves a servo to a position: one area for positions, one for changes and one for speed
        PositionalServo => UnitDefinition {
            name: "Positional Servo",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Servo,
            areas: &[
                area(ONE_UNSIGNED.frames_always(Frames::Absolute), [-20, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024]),
                area(ONE_UNSIGNED.frames_always(Frames::Incremental), [-40, 0, -10], [2, 1, 20], [2, 1, 1], [2, 1, 1024]),
                area(ONE_UNSIGNED.frames_always(Frames::Absolute), [-60, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024])
                    .named("Positional Servo Speed"),
            ],
        },
        /// Activation of a muscle
        Muscle => UnitDefinition {
            name: "Muscle Activation",
            frames: AllowedFrames::AbsoluteOnly,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::PercentageZeroWhenSilent,
            areas: &[area(ONE_UNSIGNED, [-80, 0, -10], [1, 1, 20], [1, 1, 1], [1, 1, 1024])],
        },
        /// Where to look: a plane of two values for the direction and one value for the size
        Gaze => UnitDefinition {
            name: "Gaze Control",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Gaze,
            areas: &[
                area(percentage(ValueCount::Two, SignRule::Never), [10, 0, -10], [8, 8, 1], [1, 1, 1], [1024, 1024, 1]),
                area(ONE_UNSIGNED, [0, 0, -10], [1, 1, 10], [1, 1, 1], [1, 1, 1024]),
            ],
        },
        /// A count
        CountOutput => UnitDefinition {
            name: "Count Output",
            frames: AllowedFrames::AbsoluteOnly,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Percentage,
            areas: &[area(ONE_UNSIGNED, [175, 0, -30], [1, 1, 10], [1, 1, 1], [1, 1, 1024])],
        },
        /// Sliders for the brightness, contrast and difference of a picture
        ImageEnhancements => UnitDefinition {
            name: "Image Enhancements",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::Sliders,
            areas: &[area(ONE_UNSIGNED, [0, 0, 0], [3, 1, 10], [3, 1, 1], [6, 1, 1024])
                .with_variants(&[variant(Frames::Absolute, 3), variant(Frames::Incremental, 6)])],
        },
        /// A pointer in space: its position, its change, or its speed
        SpatialPointer => UnitDefinition {
            name: "Spatial Pointer",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::SpatialPointer,
            areas: &[area(percentage(ValueCount::Three, SignRule::WhenIncremental), [130, 0, -10], [3, 1, 10], [1, 1, 1], [6, 1, 1024])
                .with_variants(&[
                    variant_at(Frames::Absolute, 3, 130, "Spatial Pointer Absolute"),
                    variant_at(Frames::Incremental, 6, 145, "Spatial Pointer Incremental"),
                    variant_at(Frames::Absolute, 1, 160, "Spatial Pointer Speed"),
                ])],
        },
        /// A pointer that turns: its attitude or its change
        AngularPointer => UnitDefinition {
            name: "Angular Pointer",
            frames: AllowedFrames::Any,
            firing_threshold: 1.0,
            holds_last_frame: false,
            coder: CoderRule::AngularPointer,
            areas: &[area(percentage(ValueCount::Three, SignRule::Always), [175, 0, -10], [3, 1, 10], [3, 1, 1], [6, 1, 1024])
                .with_variants(&[
                    variant_at(Frames::Absolute, 3, 175, "Angular Pointer Absolute"),
                    variant_at(Frames::Incremental, 6, 190, "Angular Pointer Incremental"),
                ])],
        },
    }
}
