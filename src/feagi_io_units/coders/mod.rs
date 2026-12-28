//! Turns values into voxels and voxels back into values, one coder per kind of area. Plain
//! functions on borrowed data: the caller owns every buffer and every piece of kept state.

use core::fmt;
use core::num::NonZeroU32;

use crate::basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex, CorticalAreaVoxelPotential};

mod blocks;
pub mod boolean;
pub mod gaze;
pub mod grid;
pub mod midi;
pub mod percentage;
pub mod picture;
pub mod picture_changes;
pub mod pointer;
pub mod pose;
pub mod segmentation;
pub mod servo;
pub mod sliders;
pub mod spectrum;
pub mod text;
pub mod unit;

pub use percentage::{Column, PercentageLayout};

/// The deepest area any coder reads along its depth: the largest depth in the table.
pub const MAX_DEPTH: u32 = 1024;

/// A voxel of an area and the strength it fires with.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Voxel {
    coordinates: CorticalAreaVoxelCoordinates<u32>,
    strength: CorticalAreaVoxelPotential<f32>,
}

impl Voxel {
    /// A voxel from plain numbers.
    pub fn new(x: u32, y: u32, z: u32, strength: f32) -> Self {
        let index = CorticalAreaVoxelLinearIndex::<u32>::new;
        Self {
            coordinates: CorticalAreaVoxelCoordinates::new([index(x), index(y), index(z)]),
            strength: CorticalAreaVoxelPotential::new(strength),
        }
    }

    /// The place of the voxel as plain numbers.
    pub fn xyz(&self) -> [u32; 3] {
        let [x, y, z] = *self.coordinates.as_slice();
        [x.deref(), y.deref(), z.deref()]
    }

    /// The strength as a plain number.
    pub fn strength_value(&self) -> f32 {
        self.strength.dewrap()
    }

    /// The column and depth of a voxel a decoder reads: in the single row (Y 0) and firing.
    pub(in crate::feagi_io_units) fn live_xz(&self) -> Option<(u32, u32)> {
        let [x, y, z] = self.xyz();
        (y == 0 && self.strength_value() != 0.0).then_some((x, z))
    }
}

/// The place the voxels go to has no room left.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SinkFull;

impl fmt::Display for SinkFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no room left for the voxels")
    }
}

/// Why a coder refused its input. Small and `Copy`, so it fits on a chip.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CoderError {
    /// The place the voxels go to has no room left
    SinkFull,
    /// A value is not a number or outside its range. `value` is its place in the call
    ValueOutOfRange { value: u8 },
    /// The call carries another number of values than one channel has
    WrongValueCount { expected: u8, got: u32 },
    /// The channel is not one of the layout
    UnknownChannel { channel: u32 },
    /// The depth of an area must be at least 1
    NoDepth,
    /// The depth of an area is more than any coder reads
    TooDeep { depth: u32, largest: u32 },
    /// A picture or buffer of the camera has another length than its shape
    WrongPictureLength { expected: u32, got: u32 },
    /// A picture needs more bytes than a number of 32 bits counts
    PictureTooLarge,
    /// The picture of a segmentation has no such part: there are nine
    NoSuchPart { part: u8 },
    /// The camera of a segmentation is below 3 x 3
    CameraTooSmall,
    /// The camera of a segmentation has two colours, which cannot be cut
    CameraColours,
    /// A part of a segmentation has more colours than the camera
    MoreColoursOut { part: u8 },
    /// A gaze value is not a number or outside 0 to 1
    GazeOutOfRange,
    /// The centre of the gaze covers no pixel of the camera
    NoCentrePixel,
    /// The settings do not describe an area of this kind
    BadLayout,
    /// The step of a servo must be above 0 and at most 1
    BadStep,
    /// A buffer of the caller is shorter than the layout needs
    BufferTooSmall { needed: u32 },
    /// A voxel to look at is deeper than the area
    DepthOutOfRange { z: u32, depth: u32 },
    /// The value to look for is not a number or outside its range
    TargetOutOfRange,
    /// Signed values written in two columns have no single bin
    NoSingleBin,
    /// A grid or a pose area needs more voxels than a number of 32 bits counts
    AreaTooLarge,
    /// A grid, a spectrum or the notes of an instrument have another number of values than their layout
    WrongGridLength { expected: u32, got: u32 },
    /// A text token is `u32::MAX`, or needs more bits than the depth has
    TokenOutOfRange,
    /// A column of a spectrum has a phase step the layout does not have
    PhaseStepOutOfRange { phase_step: u32, steps: u32 },
    /// A range of changes is empty, or a share of changed bytes is not a number or outside 0 to 1
    BadChangeRange,
    /// Rows of a picture are reversed or reach past its height
    RowsOutsidePicture { start: u32, end: u32, height: u32 },
}

impl From<SinkFull> for CoderError {
    fn from(_: SinkFull) -> Self {
        Self::SinkFull
    }
}

impl fmt::Display for CoderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SinkFull => f.write_str("no room left for the voxels"),
            Self::ValueOutOfRange { value } => write!(f, "value {value} is not a number or outside its range"),
            Self::WrongValueCount { expected, got } => write!(f, "expected {expected} values, got {got}"),
            Self::UnknownChannel { channel } => write!(f, "there is no channel {channel} (counting from 0)"),
            Self::NoDepth => f.write_str("the depth must be at least 1"),
            Self::TooDeep { depth, largest } => write!(f, "the depth {depth} is more than the largest, {largest}"),
            Self::WrongPictureLength { expected, got } => write!(f, "a picture has {got} bytes, its shape has {expected}"),
            Self::PictureTooLarge => f.write_str("a picture needs more bytes than fit in 32 bits"),
            Self::NoSuchPart { part } => write!(f, "part {part} does not exist, there are nine"),
            Self::CameraTooSmall => f.write_str("the camera must be at least 3 x 3"),
            Self::CameraColours => f.write_str("a camera of two colours cannot be cut"),
            Self::MoreColoursOut { part } => write!(f, "part {part} has more colours than the camera"),
            Self::GazeOutOfRange => f.write_str("a gaze value is not a number or outside 0 to 1"),
            Self::NoCentrePixel => f.write_str("the centre of the gaze covers no pixel"),
            Self::BadLayout => f.write_str("the settings do not describe an area of this kind"),
            Self::BadStep => f.write_str("the step must be above 0 and at most 1"),
            Self::BufferTooSmall { needed } => write!(f, "a buffer is too short, it needs {needed} entries"),
            Self::DepthOutOfRange { z, depth } => write!(f, "depth {z} is not inside an area of depth {depth}"),
            Self::TargetOutOfRange => f.write_str("the value is not a number or outside its range"),
            Self::NoSingleBin => f.write_str("a signed value in two columns has no single bin"),
            Self::AreaTooLarge => f.write_str("the area needs more voxels than fit in 32 bits"),
            Self::WrongGridLength { expected, got } => write!(f, "expected {expected} values, got {got}"),
            Self::TokenOutOfRange => f.write_str("the token does not fit the depth"),
            Self::PhaseStepOutOfRange { phase_step, steps } => write!(f, "phase step {phase_step} is not one of the {steps} steps"),
            Self::BadChangeRange => f.write_str("a range of changes is empty or a share is outside 0 to 1"),
            Self::RowsOutsidePicture { start, end, height } => write!(f, "rows {start} to {end} are not inside a picture of height {height}"),
        }
    }
}

/// Checks a buffer is long enough for `needed` entries.
pub(in crate::feagi_io_units) fn require_len(len: usize, needed: usize) -> Result<(), CoderError> {
    if len >= needed {
        Ok(())
    } else {
        Err(CoderError::BufferTooSmall {
            needed: u32::try_from(needed).unwrap_or(u32::MAX),
        })
    }
}

/// A depth of at least 1 and at most `MAX_DEPTH`.
pub(in crate::feagi_io_units) fn check_depth(depth: u32) -> Result<NonZeroU32, CoderError> {
    let checked = NonZeroU32::new(depth).ok_or(CoderError::NoDepth)?;
    if depth > MAX_DEPTH {
        return Err(CoderError::TooDeep { depth, largest: MAX_DEPTH });
    }
    Ok(checked)
}
