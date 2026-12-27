//! The types of a table entry for a unit.

use crate::feagi_io_units::coding::{AreaCoding, Frames, Placement, PoseSchema, ValueCount};

/// Which frames a unit accepts.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AllowedFrames {
    Any,
    AbsoluteOnly,
}

/// Which coder reads or writes the areas of a unit.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CoderRule {
    /// Each area is an on and off area
    Boolean,
    /// Each area is a percentage area, written and read on its own
    Percentage,
    /// As `Percentage`, and a silent channel reads 0 in every burst
    PercentageZeroWhenSilent,
    Servo,
    Gaze,
    Sliders,
    SpatialPointer,
    AngularPointer,
    Picture,
    /// Each area is a grid of values
    Grid,
    /// Each area holds a token as bits along its depth
    Text,
    /// Each area is a set of joints
    Pose,
    /// Each area is a sound spectrum: columns of frequency, with a phase step each
    Spectrum,
    /// The notes and the controls of one instrument, in two areas
    Midi,
}

/// What one kind of sensor or motor is: its areas and the settings of a new area.
#[derive(Copy, Clone, Debug)]
pub struct UnitDefinition {
    /// As users see it
    pub name: &'static str,
    pub frames: AllowedFrames,
    pub firing_threshold: f32,
    /// Always false for motors
    pub holds_last_frame: bool,
    pub coder: CoderRule,
    pub areas: &'static [AreaDefinition],
}

/// One area of a unit. The sizes are those of one channel, like the two limits.
#[derive(Copy, Clone, Debug)]
pub struct AreaDefinition {
    pub coding: CodingRule,
    pub position: [i32; 3],
    pub size_default: [u32; 3],
    pub size_smallest: [u32; 3],
    pub size_largest: [u32; 3],
    pub name: AreaNameRule,
    /// Empty: any width within the limits
    pub variants: &'static [AreaVariant],
}

/// A form of an area that only exists with one width, such as the pointers.
#[derive(Copy, Clone, Debug)]
pub struct AreaVariant {
    pub frames: Frames,
    pub width: u32,
    pub own_place: Option<OwnPlace>,
}

/// A fixed place and name for a form of an area, whatever the row of its unit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OwnPlace {
    pub x: i32,
    pub name: &'static str,
}

/// How an area is named.
#[derive(Copy, Clone, Debug)]
pub enum AreaNameRule {
    /// The name of the unit, the group and the number of the area
    Numbered,
    Fixed(&'static str),
    /// The name of the unit, this title and the group
    Titled(&'static str),
    /// The name of the unit and this ending, without the group
    Ending(&'static str),
}

/// The coding before a request has chosen frames and placement.
#[derive(Copy, Clone, Debug)]
pub enum CodingRule {
    Boolean,
    Percentage {
        values: ValueCount,
        signed: SignRule,
        frames: FramesRule,
    },
    Picture,
    Grid,
    Pose,
}

/// When a percentage area has a sign.
#[derive(Copy, Clone, Debug)]
pub enum SignRule {
    Never,
    Always,
    WhenIncremental,
}

/// Whether the request chooses the frames of an area.
#[derive(Copy, Clone, Debug)]
pub enum FramesRule {
    AsRequested,
    Always(Frames),
}

impl CodingRule {
    /// The coding of an area once the request has chosen frames and placement. A pose area is for a human body.
    pub const fn resolve(self, frames: Frames, placement: Placement) -> AreaCoding {
        match self {
            Self::Boolean => AreaCoding::Boolean,
            Self::Picture => AreaCoding::Picture { frames },
            Self::Grid => AreaCoding::Grid { frames },
            Self::Pose => AreaCoding::Pose {
                frames,
                schema: PoseSchema::HumanBody,
            },
            Self::Percentage {
                values,
                signed,
                frames: rule,
            } => {
                let frames = match rule {
                    FramesRule::AsRequested => frames,
                    FramesRule::Always(fixed) => fixed,
                };
                let signed = match signed {
                    SignRule::Never => false,
                    SignRule::Always => true,
                    SignRule::WhenIncremental => matches!(frames, Frames::Incremental),
                };
                AreaCoding::Percentage {
                    values,
                    signed,
                    frames,
                    placement,
                }
            }
        }
    }

    /// The same coding, but with frames that no request can change.
    pub const fn frames_always(self, fixed: Frames) -> Self {
        match self {
            Self::Percentage { values, signed, .. } => Self::Percentage {
                values,
                signed,
                frames: FramesRule::Always(fixed),
            },
            other => other,
        }
    }
}

/// A percentage coding that follows the frames of the request.
pub(in crate::feagi_io_units) const fn percentage(values: ValueCount, signed: SignRule) -> CodingRule {
    CodingRule::Percentage {
        values,
        signed,
        frames: FramesRule::AsRequested,
    }
}

/// An area with any width within the limits, named by number.
pub(in crate::feagi_io_units) const fn area(
    coding: CodingRule,
    position: [i32; 3],
    size_default: [u32; 3],
    size_smallest: [u32; 3],
    size_largest: [u32; 3],
) -> AreaDefinition {
    AreaDefinition {
        coding,
        position,
        size_default,
        size_smallest,
        size_largest,
        name: AreaNameRule::Numbered,
        variants: &[],
    }
}

impl AreaDefinition {
    /// The same area with a fixed name.
    pub const fn named(self, name: &'static str) -> Self {
        Self {
            name: AreaNameRule::Fixed(name),
            ..self
        }
    }

    /// The same area with an ending after the name of its unit.
    pub const fn with_ending(self, ending: &'static str) -> Self {
        Self {
            name: AreaNameRule::Ending(ending),
            ..self
        }
    }

    /// The same area with a title that goes into its name.
    pub const fn titled(self, title: &'static str) -> Self {
        Self {
            name: AreaNameRule::Titled(title),
            ..self
        }
    }

    /// The same area, but it only exists with the widths of these variants.
    pub const fn with_variants(self, variants: &'static [AreaVariant]) -> Self {
        Self { variants, ..self }
    }
}

/// A variant without a place of its own.
pub(in crate::feagi_io_units) const fn variant(frames: Frames, width: u32) -> AreaVariant {
    AreaVariant {
        frames,
        width,
        own_place: None,
    }
}

/// A variant with a place and name of its own.
pub(in crate::feagi_io_units) const fn variant_at(frames: Frames, width: u32, x: i32, name: &'static str) -> AreaVariant {
    AreaVariant {
        frames,
        width,
        own_place: Some(OwnPlace { x, name }),
    }
}
